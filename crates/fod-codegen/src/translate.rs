//! One function of the console's code in Cranelift's form.
//!
//! The function's registers are local values. They live in the shared [`Cpu`] block only where someone else can see
//! them: before a call, a jump to another function, a return, or an instruction left to the interpreter, those that
//! changed are written back; after it, they are read again.
//!
//! Each function is gone through twice. The first time only notes which registers it reads and writes in each block, from
//! which follows what must be written back where; the second makes the code.

use crate::Host;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    self, AbiParam, Block, ExtFuncData, ExternalName, FuncRef, InstBuilder, MemFlagsData, SigRef, Signature, TrapCode,
    Type, UserExternalName, Value, types::*,
};
use cranelift_codegen::isa::{CallConv, TargetFrontendConfig};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Switch, Variable};
use fod_container::image::Image;
use fod_ppu::analyze::Function;
use fod_ppu::cpu::{Cpu, EQ, GT, LT, SO};
use fod_ppu::insn::{Insn, Op, decode};
use std::collections::{BTreeMap, HashMap};
use std::mem::offset_of;

/// Registers in one numbering: general, floating, vector, condition bits, then these.
const F: usize = 32;
const V: usize = 64;
const C: usize = 96;
const LR: usize = 128;
const CTR: usize = 129;
const CA: usize = 130;
const COUNT: usize = 131;

/// A set of registers.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Set([u64; 3]);

impl Set {
    fn add(&mut self, r: usize) {
        self.0[r / 64] |= 1 << (r % 64);
    }
    fn has(self, r: usize) -> bool {
        self.0[r / 64] >> (r % 64) & 1 != 0
    }
    fn join(self, o: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] | o.0[i]))
    }
    fn iter(self) -> impl Iterator<Item = usize> {
        (0..COUNT).filter(move |&r| self.has(r))
    }
}

/// Condition bits and the carry a called function may leave changed, and that no caller passes on: all but CR2 to CR4.
fn lost_in_calls(r: usize) -> bool {
    r == CA || ((C..LR).contains(&r) && !(C + 8..C + 20).contains(&r))
}

fn kind(r: usize) -> Type {
    match r {
        0..F | LR | CTR => I64,
        F..V => F64,
        V..C => I8X16,
        _ => I8,
    }
}

fn place(r: usize) -> i32 {
    let at = match r {
        0..F => offset_of!(Cpu, gpr) + r * 8,
        F..V => offset_of!(Cpu, fpr) + (r - F) * 8,
        V..C => offset_of!(Cpu, vr) + (r - V) * 16,
        C..LR => offset_of!(Cpu, cr) + (r - C),
        LR => offset_of!(Cpu, lr),
        CTR => offset_of!(Cpu, ctr),
        _ => offset_of!(Cpu, ca),
    };
    at as i32
}

/// A way from one block to another in the function, from the first pass.
#[derive(Clone, Copy)]
struct Edge {
    from: u32,
    to: u32,
    /// Changed on the way through `from` and not written back.
    changed: Set,
    /// Something was written back on that way, so what came in changed is settled.
    settled: bool,
}

/// What the function being translated belongs to.
pub struct Context<'a> {
    pub image: &'a Image,
    /// Number of the image's first import in the whole program.
    pub first_import: u32,
    /// Code and TOC of the imports another image of the program answers, by number.
    pub links: &'a HashMap<u32, (u32, u32)>,
    /// Every function of the program, by address, with its number.
    pub functions: &'a HashMap<u32, u32>,
    /// The range of addresses [`Host::functions`] covers.
    pub base: u32,
    pub size: u32,
    /// How this system's own functions are called.
    pub host_call: CallConv,
    /// Leaves nothing out when registers are written back, for tests that look at all of them.
    pub exact: bool,
    pub config: TargetFrontendConfig,
}

/// The signature of every translated function: the register block, and guest address 0.
pub fn guest_signature() -> Signature {
    let mut s = Signature::new(CallConv::Tail);
    s.params.extend([AbiParam::new(I64); 2]);
    s
}

/// Memory of our own that is always there.
fn own() -> MemFlagsData {
    MemFlagsData::trusted()
}

/// The game's memory: any alignment, and it may fault.
fn guest() -> MemFlagsData {
    MemFlagsData::new()
}

/// Translates one function, and gives the addresses it goes to that are nobody's.
pub fn translate(x: &Context, f: &Function, out: &mut ir::Function, scratch: &mut FunctionBuilderContext) -> Vec<u32> {
    let (edges, used) = {
        let mut trial = ir::Function::with_name_signature(out.name.clone(), guest_signature());
        let mut t = Translator::new(x, f, FunctionBuilder::new(&mut trial, scratch), true);
        t.function(&BTreeMap::new());
        // The trial is thrown away; finishing it clears the scratch space.
        t.b.seal_all_blocks();
        t.b.finalize(x.config);
        (t.edges, t.used)
    };
    // What may be changed and not yet written back when each block begins.
    let mut before: BTreeMap<u32, Set> = f.blocks.iter().map(|b| (b.0, Set::default())).collect();
    loop {
        let mut again = false;
        for e in &edges {
            let after = if e.settled { e.changed } else { e.changed.join(before[&e.from]) };
            if let Some(b) = before.get_mut(&e.to) {
                let joined = b.join(after);
                again |= joined != *b;
                *b = joined;
            }
        }
        if !again {
            break;
        }
    }
    out.signature = guest_signature();
    let mut t = Translator::new(x, f, FunctionBuilder::new(out, scratch), false);
    t.used = used;
    t.function(&before);
    t.b.seal_all_blocks();
    t.b.finalize(x.config);
    t.lost
}

struct Translator<'a, 'b> {
    x: &'a Context<'a>,
    f: &'a Function,
    b: FunctionBuilder<'b>,
    trial: bool,
    vars: Vec<Variable>,
    cpu: Value,
    memory: Value,
    used: Set,
    /// Changed and not written back, here.
    changed: Set,
    edges: Vec<Edge>,
    blocks: BTreeMap<u32, Block>,
    /// Which block is being translated.
    here: u32,
    settled: bool,
    /// Floating registers whose value is known to be a single, as one, in this block.
    singles: HashMap<usize, Value>,
    guest: Option<SigRef>,
    callees: HashMap<u32, FuncRef>,
    /// Where it goes and no function is.
    lost: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sync {
    /// Another function runs: what no function may count on is left out.
    Call,
    /// The interpreter runs one instruction: everything.
    All,
}

impl<'a, 'b> Translator<'a, 'b> {
    fn new(x: &'a Context<'a>, f: &'a Function, mut b: FunctionBuilder<'b>, trial: bool) -> Self {
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let (cpu, memory) = (b.block_params(entry)[0], b.block_params(entry)[1]);
        let vars = (0..COUNT).map(|r| b.declare_var(kind(r))).collect();
        Self {
            x,
            f,
            b,
            trial,
            vars,
            cpu,
            memory,
            used: Set::default(),
            changed: Set::default(),
            edges: Vec::new(),
            blocks: BTreeMap::new(),
            here: 0,
            settled: false,
            singles: HashMap::new(),
            guest: None,
            callees: HashMap::new(),
            lost: Vec::new(),
        }
    }

    fn function(&mut self, before: &BTreeMap<u32, Set>) {
        self.read_back(Sync::All);
        if let Some(import) = self.f.import {
            // The stub saves the caller's TOC in its frame, where the caller picks it up again.
            let (sp, toc) = (self.gpr(1), self.gpr(2));
            self.store(I64, sp, 40, toc);
            let number = self.x.first_import + import as u32;
            if let Some(&(code, toc)) = self.x.links.get(&number)
                && let Some(f) = self.callee(code)
            {
                let toc = self.b.ins().iconst(I64, i64::from(toc));
                self.b.ins().store(own(), toc, self.cpu, place(2));
                self.b.ins().return_call(f, &[self.cpu, self.memory]);
                return;
            }
            let index = self.b.ins().iconst(I32, i64::from(number));
            self.host(offset_of!(Host, import), &[index]);
            self.b.ins().return_(&[]);
            return;
        }
        for &(start, _) in &self.f.blocks {
            let block = self.b.create_block();
            self.blocks.insert(start, block);
        }
        let first = self.blocks[&self.f.start];
        self.b.ins().jump(first, &[]);
        for &(start, end) in &self.f.blocks {
            self.b.switch_to_block(self.blocks[&start]);
            self.here = start;
            self.changed = before.get(&start).copied().unwrap_or_default();
            self.settled = false;
            self.singles.clear();
            let mut at = start;
            let mut open = true;
            while at < end && open {
                open = self.instruction(at, self.x.image.u32(at).unwrap_or(0));
                at += 4;
            }
            if open {
                self.leave_for(end);
            }
        }
    }

    // Registers

    fn get(&mut self, r: usize) -> Value {
        self.used.add(r);
        if self.trial {
            return self.nothing(kind(r));
        }
        self.b.use_var(self.vars[r])
    }

    fn set(&mut self, r: usize, v: Value) {
        self.used.add(r);
        self.changed.add(r);
        if (F..V).contains(&r) {
            self.singles.remove(&(r - F));
        }
        if !self.trial {
            self.b.def_var(self.vars[r], v);
        }
    }

    fn nothing(&mut self, t: Type) -> Value {
        if t == F64 {
            self.b.ins().f64const(0.0)
        } else if t == I8X16 {
            let zero = self.b.ins().iconst(I8, 0);
            self.b.ins().splat(I8X16, zero)
        } else {
            self.b.ins().iconst(t, 0)
        }
    }

    fn gpr(&mut self, r: usize) -> Value {
        self.get(r)
    }
    fn gpr32(&mut self, r: usize) -> Value {
        let v = self.get(r);
        self.b.ins().ireduce(I32, v)
    }
    fn fpr(&mut self, r: usize) -> Value {
        self.get(F + r)
    }
    fn vr(&mut self, r: usize) -> Value {
        self.get(V + r)
    }
    /// A vector register as other lanes.
    fn vr_as(&mut self, r: usize, t: Type) -> Value {
        let v = self.vr(r);
        self.b.ins().bitcast(t, little(), v)
    }
    fn set_vr(&mut self, r: usize, v: Value) {
        let v = if self.b.func.dfg.value_type(v) == I8X16 { v } else { self.b.ins().bitcast(I8X16, little(), v) };
        self.set(V + r, v);
    }

    /// Writes back what changed.
    fn write_back(&mut self, how: Sync) {
        for r in self.changed.iter().collect::<Vec<_>>() {
            if (how == Sync::All || self.x.exact || !lost_in_calls(r)) && !self.trial {
                let v = self.b.use_var(self.vars[r]);
                self.b.ins().store(own(), v, self.cpu, place(r));
            }
        }
        self.changed = Set::default();
        self.settled = true;
    }

    /// Reads all registers this function uses. What turns out not to be needed is dropped by Cranelift.
    fn read_back(&mut self, how: Sync) {
        self.singles.clear();
        if self.trial {
            return;
        }
        for r in self.used.iter() {
            if how == Sync::All || self.x.exact || !lost_in_calls(r) {
                let v = self.b.ins().load(kind(r), own(), self.cpu, place(r));
                self.b.def_var(self.vars[r], v);
            }
        }
    }

    // Calls and jumps

    /// Calls the host function in the field at `field`, with the register block first.
    fn host(&mut self, field: usize, args: &[Value]) {
        let mut s = Signature::new(self.x.host_call);
        s.params.push(AbiParam::new(I64));
        s.params.extend(args.iter().map(|_| AbiParam::new(I32)));
        let s = self.b.import_signature(s);
        let host = self.b.ins().load(I64, own(), self.cpu, offset_of!(Cpu, host) as i32);
        let to = self.b.ins().load(I64, own(), host, field as i32);
        let args: Vec<_> = std::iter::once(self.cpu).chain(args.iter().copied()).collect();
        self.b.ins().call_indirect(s, to, &args);
    }

    fn interpret(&mut self, raw: u32, at: u32) {
        self.write_back(Sync::All);
        let args = [raw, at].map(|v| self.b.ins().iconst(I32, i64::from(v)));
        self.host(offset_of!(Host, interpret), &args);
        self.read_back(Sync::All);
    }

    fn callee(&mut self, address: u32) -> Option<FuncRef> {
        let &number = self.x.functions.get(&address)?;
        if let Some(&f) = self.callees.get(&number) {
            return Some(f);
        }
        let name = self.b.func.declare_imported_user_function(UserExternalName { namespace: 0, index: number });
        let signature = self.b.import_signature(guest_signature());
        let data = ExtFuncData { name: ExternalName::user(name), signature, colocated: true, patchable: false };
        let f = self.b.import_function(data);
        self.callees.insert(number, f);
        Some(f)
    }

    fn guest_signature(&mut self) -> SigRef {
        match self.guest {
            Some(s) => s,
            None => *self.guest.insert(self.b.import_signature(guest_signature())),
        }
    }

    /// The native code for the guest address `to`.
    fn lookup(&mut self, to: Value) -> Value {
        let to = self.b.ins().ireduce(I32, to);
        let offset = self.b.ins().iadd_imm_s(to, -i64::from(self.x.base));
        let offset = self.b.ins().band_imm_s(offset, i64::from(!3u32));
        let inside = self.b.ins().icmp_imm_s(IntCC::UnsignedLessThan, offset, i64::from(self.x.size));
        // The first entry is never a function, so it stands for "unknown".
        let zero = self.b.ins().iconst(I32, 0);
        let offset = self.b.ins().select(inside, offset, zero);
        let offset = self.b.ins().uextend(I64, offset);
        let offset = self.b.ins().ishl_imm_s(offset, 1);
        let host = self.b.ins().load(I64, own(), self.cpu, offset_of!(Cpu, host) as i32);
        let table = self.b.ins().load(I64, own(), host, offset_of!(Host, functions) as i32);
        let slot = self.b.ins().iadd(table, offset);
        self.b.ins().load(I64, own(), slot, 0)
    }

    fn call(&mut self, to: u32, at: u32) {
        let back = self.b.ins().iconst(I64, i64::from(at) + 4);
        self.set(LR, back);
        self.write_back(Sync::Call);
        match self.callee(to) {
            Some(f) => {
                self.b.ins().call(f, &[self.cpu, self.memory]);
            }
            None => {
                self.lost.push(to);
                self.b.ins().trap(TrapCode::unwrap_user(1));
                let after = self.b.create_block();
                self.b.switch_to_block(after);
            }
        }
        self.read_back(Sync::Call);
    }

    /// Calls the address in `to`, a register.
    fn call_register(&mut self, to: usize, at: u32) {
        let target = self.get(to);
        if to != CTR {
            self.set(CTR, target); // where `Host::unknown` looks
        }
        let back = self.b.ins().iconst(I64, i64::from(at) + 4);
        self.set(LR, back);
        self.write_back(Sync::Call);
        let native = self.lookup(target);
        let s = self.guest_signature();
        self.b.ins().call_indirect(s, native, &[self.cpu, self.memory]);
        self.read_back(Sync::Call);
    }

    /// Jumps to the address in CTR for good.
    fn jump_register(&mut self) {
        let target = self.get(CTR);
        self.write_back(Sync::Call);
        let native = self.lookup(target);
        let s = self.guest_signature();
        self.b.ins().return_call_indirect(s, native, &[self.cpu, self.memory]);
    }

    fn edge(&mut self, to: u32) {
        self.edges.push(Edge { from: self.here, to, changed: self.changed, settled: self.settled });
    }

    /// Ends the block with a jump to `to`, in this function or another.
    fn leave_for(&mut self, to: u32) {
        if let Some(&block) = self.blocks.get(&to) {
            self.edge(to);
            self.b.ins().jump(block, &[]);
            return;
        }
        self.write_back(Sync::Call);
        match self.callee(to) {
            Some(f) => {
                self.b.ins().return_call(f, &[self.cpu, self.memory]);
            }
            None => {
                self.lost.push(to);
                self.b.ins().trap(TrapCode::unwrap_user(1));
            }
        }
    }

    fn leave(&mut self) {
        self.write_back(Sync::Call);
        self.b.ins().return_(&[]);
    }

    /// Runs `yes` where `condition` holds, `no` where not; both end their block.
    fn either(&mut self, condition: Value, yes: impl FnOnce(&mut Self), no: impl FnOnce(&mut Self)) {
        let (a, b) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(condition, a, &[], b, &[]);
        let (changed, settled, singles) = (self.changed, self.settled, self.singles.clone());
        self.b.switch_to_block(a);
        yes(self);
        // What the first side wrote back is still to be written back on the other.
        (self.changed, self.settled, self.singles) = (changed, settled, singles);
        self.b.switch_to_block(b);
        no(self);
    }

    /// Whether a conditional branch is taken. Counts CTR down if it says so.
    fn condition(&mut self, i: Insn) -> Option<Value> {
        let (bo, bi) = (i.rd(), i.ra());
        let mut all = None;
        if bo & 4 == 0 {
            let ctr = self.get(CTR);
            let ctr = self.b.ins().iadd_imm_s(ctr, -1);
            self.set(CTR, ctr);
            let low = self.b.ins().ireduce(I32, ctr);
            let cc = if bo & 2 != 0 { IntCC::Equal } else { IntCC::NotEqual };
            all = Some(self.b.ins().icmp_imm_s(cc, low, 0));
        }
        if bo & 16 == 0 {
            let mut bit = self.get(C + bi);
            if bo & 8 == 0 {
                bit = self.b.ins().bxor_imm_s(bit, 1);
            }
            all = Some(match all {
                Some(a) => self.b.ins().band(a, bit),
                None => bit,
            });
        }
        all
    }

    /// A branch: `taken` ends the block where it is taken; otherwise the function goes on at `next`.
    fn branch(&mut self, i: Insn, next: u32, taken: impl FnOnce(&mut Self)) {
        match self.condition(i) {
            None => taken(self),
            Some(c) => self.either(c, taken, |t| t.leave_for(next)),
        }
    }

    // Memory

    /// `rA|0 + offset` as an address in this process, and what is left to add.
    fn address(&mut self, base: Value, offset: i64) -> (Value, i32) {
        let low = self.b.ins().ireduce(I32, base);
        let low = self.b.ins().uextend(I64, low);
        (self.b.ins().iadd(self.memory, low), offset as i32)
    }

    /// Address of a load or store: base register, or 0, and offset. Offsets from a register do not wrap at 4 GB, which
    /// the room around the guest's memory allows for.
    fn place_d(&mut self, a: usize, offset: i64) -> (Value, i32) {
        if a == 0 {
            let at = self.b.ins().iconst(I64, i64::from(offset as u32));
            return (self.b.ins().iadd(self.memory, at), 0);
        }
        let base = self.gpr(a);
        self.address(base, offset)
    }

    fn sum_x(&mut self, a: usize, b: usize) -> Value {
        let rb = self.gpr(b);
        if a == 0 {
            return rb;
        }
        let ra = self.gpr(a);
        self.b.ins().iadd(ra, rb)
    }

    fn load_at(&mut self, t: Type, (at, offset): (Value, i32), swap: bool) -> Value {
        let v = self.b.ins().load(t, guest(), at, offset);
        if swap && t != I8 { self.b.ins().bswap(v) } else { v }
    }

    fn store_at(&mut self, (at, offset): (Value, i32), v: Value, swap: bool) {
        let v = if swap && self.b.func.dfg.value_type(v) != I8 { self.b.ins().bswap(v) } else { v };
        self.b.ins().store(guest(), v, at, offset);
    }

    fn store(&mut self, t: Type, base: Value, offset: i64, v: Value) {
        let at = self.address(base, offset);
        let v = if t == I64 { v } else { self.b.ins().ireduce(t, v) };
        self.store_at(at, v, true);
    }

    /// The bytes of a vector the other way round.
    fn reversed(&mut self, v: Value) -> Value {
        let order: Vec<u8> = (0..16).rev().collect();
        let mask = self.b.func.dfg.immediates.push(order.into());
        self.b.ins().shuffle(v, v, mask)
    }

    // Results

    fn record(&mut self, v: Value) {
        for (bit, cc) in [(LT, IntCC::SignedLessThan), (GT, IntCC::SignedGreaterThan), (EQ, IntCC::Equal)] {
            let r = self.b.ins().icmp_imm_s(cc, v, 0);
            self.set(C + bit, r);
        }
        self.summary(0);
    }

    /// Copies the summary overflow bit into a condition field.
    fn summary(&mut self, field: usize) {
        let so = self.b.ins().load(I8, own(), self.cpu, offset_of!(Cpu, so) as i32);
        self.set(C + field * 4 + SO, so);
    }

    fn result(&mut self, r: usize, v: Value, record: bool) {
        self.set(r, v);
        if record {
            self.record(v);
        }
    }

    fn compare(&mut self, field: usize, a: Value, b: Value, signed: bool) {
        use IntCC::*;
        let cc = if signed { [SignedLessThan, SignedGreaterThan] } else { [UnsignedLessThan, UnsignedGreaterThan] };
        for (bit, cc) in [(LT, cc[0]), (GT, cc[1]), (EQ, Equal)] {
            let r = self.b.ins().icmp(cc, a, b);
            self.set(C + field * 4 + bit, r);
        }
        self.summary(field);
    }

    /// `a + b + carry`, and the carry out.
    fn add_carry(&mut self, a: Value, b: Value) -> Value {
        let ca = self.get(CA);
        let ca = self.b.ins().uextend(I64, ca);
        let sum = self.b.ins().iadd(a, b);
        let first = self.b.ins().icmp(IntCC::UnsignedLessThan, sum, a);
        let all = self.b.ins().iadd(sum, ca);
        let second = self.b.ins().icmp(IntCC::UnsignedLessThan, all, sum);
        let out = self.b.ins().bor(first, second);
        self.set(CA, out);
        all
    }

    fn set_single(&mut self, r: usize, v: Value) {
        let wide = self.b.ins().fpromote(F64, v);
        self.set(F + r, wide);
        self.singles.insert(r, v);
    }

    fn divide(&mut self, a: Value, b: Value, signed: bool) -> Value {
        let t = self.b.func.dfg.value_type(a);
        let mut bad = self.b.ins().icmp_imm_s(IntCC::Equal, b, 0);
        if signed {
            let lowest = if t == I32 { i64::from(i32::MIN) } else { i64::MIN };
            let lowest = self.b.ins().iconst(t, if t == I32 { lowest & 0xFFFF_FFFF } else { lowest });
            let low = self.b.ins().icmp(IntCC::Equal, a, lowest);
            let minus = self.b.ins().icmp_imm_s(IntCC::Equal, b, -1);
            let over = self.b.ins().band(low, minus);
            bad = self.b.ins().bor(bad, over);
        }
        let (zero, one) = (self.b.ins().iconst(t, 0), self.b.ins().iconst(t, 1));
        let b = self.b.ins().select(bad, one, b);
        let q = if signed { self.b.ins().sdiv(a, b) } else { self.b.ins().udiv(a, b) };
        self.b.ins().select(bad, zero, q)
    }

    /// Translates one instruction. False: it ended the block.
    fn instruction(&mut self, at: u32, raw: u32) -> bool {
        use Op::*;
        let i = Insn(raw);
        let Some(op) = decode(raw) else {
            self.b.ins().trap(TrapCode::unwrap_user(2));
            return false;
        };
        let (d, a, b) = (i.rd(), i.ra(), i.rb());
        let rc = i.rcbit();
        match op {
            b_ if i.lk() => self.call(i.target(at), at),
            b_ => {
                self.leave_for(i.target(at));
                return false;
            }
            bc if i.lk() => {
                self.branch(i, at + 4, |t| {
                    t.call(i.target(at), at);
                    t.leave_for(at + 4);
                });
                return false;
            }
            bc => {
                self.branch(i, at + 4, |t| t.leave_for(i.target(at)));
                return false;
            }
            bclr if i.lk() => {
                if !i.always() {
                    self.interpret(0, at); // never seen: stop with a report
                }
                self.call_register(LR, at);
            }
            bclr => {
                self.branch(i, at + 4, Self::leave);
                return false;
            }
            bcctr if i.lk() => {
                if i.always() {
                    self.call_register(CTR, at);
                } else {
                    self.branch(i, at + 4, |t| {
                        t.call_register(CTR, at);
                        t.leave_for(at + 4);
                    });
                    return false;
                }
            }
            bcctr => {
                let table = self.f.tables.get(&at).cloned();
                self.branch(i, at + 4, |t| match table {
                    None => t.jump_register(),
                    Some(table) => t.jump_table(&table.targets),
                });
                return false;
            }
            sc => {
                self.write_back(Sync::All);
                self.host(offset_of!(Host, system_call), &[]);
                self.read_back(Sync::All);
            }

            mcrf => {
                let bits: [Value; 4] = std::array::from_fn(|n| self.get(C + i.crfs() * 4 + n));
                bits.into_iter().enumerate().for_each(|(n, v)| self.set(C + i.crfd() * 4 + n, v));
            }
            crnor | crandc | crxor | crnand | crand | creqv | crorc | cror => {
                let (x, y) = (self.get(C + a), self.get(C + b));
                let y = if matches!(op, crandc | crorc) { self.b.ins().bxor_imm_s(y, 1) } else { y };
                let v = match op {
                    crand | crnand | crandc => self.b.ins().band(x, y),
                    crxor | creqv => self.b.ins().bxor(x, y),
                    _ => self.b.ins().bor(x, y),
                };
                let v = if matches!(op, crnor | crnand | creqv) { self.b.ins().bxor_imm_s(v, 1) } else { v };
                self.set(C + d, v);
            }
            mfcr => {
                let mut all = self.b.ins().iconst(I64, 0);
                for n in 0..32 {
                    let bit = self.get(C + n);
                    let bit = self.b.ins().uextend(I64, bit);
                    let bit = self.b.ins().ishl_imm_s(bit, 31 - n as i64);
                    all = self.b.ins().bor(all, bit);
                }
                self.set(d, all);
            }
            mtcrf => {
                let v = self.gpr32(d);
                for n in (0..32).filter(|n| i.crm() & 0x80 >> (n / 4) != 0) {
                    let bit = self.b.ins().ushr_imm_s(v, 31 - n as i64);
                    let bit = self.b.ins().ireduce(I8, bit);
                    let bit = self.b.ins().band_imm_s(bit, 1);
                    self.set(C + n, bit);
                }
            }
            cmp | cmpl if i.l() => {
                let (x, y) = (self.gpr(a), self.gpr(b));
                self.compare(i.crfd(), x, y, op == cmp);
            }
            cmp | cmpl => {
                let (x, y) = (self.gpr32(a), self.gpr32(b));
                self.compare(i.crfd(), x, y, op == cmp);
            }
            cmpi | cmpli => {
                let imm = if op == cmpi { i.simm() } else { i.uimm() as i64 };
                let (x, y) = if i.l() {
                    (self.gpr(a), self.b.ins().iconst(I64, imm))
                } else {
                    (self.gpr32(a), self.b.ins().iconst(I32, imm & 0xFFFF_FFFF))
                };
                self.compare(i.crfd(), x, y, op == cmpi);
            }

            mfspr if i.spr() == 8 || i.spr() == 9 => {
                let v = self.get(if i.spr() == 8 { LR } else { CTR });
                self.set(d, v);
            }
            mtspr if i.spr() == 8 || i.spr() == 9 => {
                let v = self.gpr(d);
                self.set(if i.spr() == 8 { LR } else { CTR }, v);
            }

            addi | addis => {
                let imm = if op == addi { i.simm() } else { i.simm() << 16 };
                let v = if a == 0 {
                    self.b.ins().iconst(I64, imm)
                } else {
                    let ra = self.gpr(a);
                    self.b.ins().iadd_imm_s(ra, imm)
                };
                self.set(d, v);
            }
            addic | addic_rc => {
                let ra = self.gpr(a);
                let v = self.b.ins().iadd_imm_s(ra, i.simm());
                let ca = self.b.ins().icmp(IntCC::UnsignedLessThan, v, ra);
                // Adding 0 never carries, and the comparison says so too.
                self.set(CA, ca);
                self.result(d, v, op == addic_rc);
            }
            subfic => {
                let (ra, imm) = (self.gpr(a), self.b.ins().iconst(I64, i.simm()));
                let ca = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, imm, ra);
                let v = self.b.ins().isub(imm, ra);
                self.set(CA, ca);
                self.set(d, v);
            }
            mulli => {
                let ra = self.gpr(a);
                let v = self.b.ins().imul_imm_s(ra, i.simm());
                self.set(d, v);
            }
            _ if arithmetic(op) && i.oe() => self.interpret(raw, at),
            add | subf | neg | mulld => {
                let ra = self.gpr(a);
                let v = match op {
                    neg => self.b.ins().ineg(ra),
                    _ => {
                        let rb = self.gpr(b);
                        match op {
                            add => self.b.ins().iadd(ra, rb),
                            subf => self.b.ins().isub(rb, ra),
                            _ => self.b.ins().imul(ra, rb),
                        }
                    }
                };
                self.result(d, v, rc);
            }
            addc => {
                let (ra, rb) = (self.gpr(a), self.gpr(b));
                let v = self.b.ins().iadd(ra, rb);
                let ca = self.b.ins().icmp(IntCC::UnsignedLessThan, v, ra);
                self.set(CA, ca);
                self.result(d, v, rc);
            }
            subfc => {
                let (ra, rb) = (self.gpr(a), self.gpr(b));
                let v = self.b.ins().isub(rb, ra);
                let ca = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, rb, ra);
                self.set(CA, ca);
                self.result(d, v, rc);
            }
            adde | addze | addme | subfe | subfze | subfme => {
                let mut ra = self.gpr(a);
                if matches!(op, subfe | subfze | subfme) {
                    ra = self.b.ins().bnot(ra);
                }
                let other = match op {
                    adde | subfe => self.gpr(b),
                    addze | subfze => self.b.ins().iconst(I64, 0),
                    _ => self.b.ins().iconst(I64, -1),
                };
                let v = self.add_carry(ra, other);
                self.result(d, v, rc);
            }
            mullw | mulhw | mulhwu => {
                let (x, y) = (self.gpr32(a), self.gpr32(b));
                let wide = |t: &mut Self, v| {
                    if op == mulhwu { t.b.ins().uextend(I64, v) } else { t.b.ins().sextend(I64, v) }
                };
                let (x, y) = (wide(self, x), wide(self, y));
                let v = self.b.ins().imul(x, y);
                let v = match op {
                    mullw => v,
                    mulhw => self.b.ins().sshr_imm_s(v, 32),
                    _ => self.b.ins().ushr_imm_s(v, 32),
                };
                self.result(d, v, rc);
            }
            mulhd | mulhdu => {
                let (x, y) = (self.gpr(a), self.gpr(b));
                let v = if op == mulhd { self.b.ins().smulhi(x, y) } else { self.b.ins().umulhi(x, y) };
                self.result(d, v, rc);
            }
            divw | divwu => {
                let (x, y) = (self.gpr32(a), self.gpr32(b));
                let v = self.divide(x, y, op == divw);
                let v = self.b.ins().uextend(I64, v);
                self.result(d, v, rc);
            }
            divd | divdu => {
                let (x, y) = (self.gpr(a), self.gpr(b));
                let v = self.divide(x, y, op == divd);
                self.result(d, v, rc);
            }

            ori | oris | xori | xoris | andi_rc | andis_rc => {
                let rs = self.gpr(d);
                let imm = if matches!(op, oris | xoris | andis_rc) { i.uimm() << 16 } else { i.uimm() } as i64;
                let v = match op {
                    ori | oris if imm == 0 => rs,
                    ori | oris => self.b.ins().bor_imm_s(rs, imm),
                    xori | xoris => self.b.ins().bxor_imm_s(rs, imm),
                    _ => self.b.ins().band_imm_s(rs, imm),
                };
                self.result(a, v, matches!(op, andi_rc | andis_rc));
            }
            and | andc | or | orc | xor | nor | nand | eqv => {
                let (x, y) = (self.gpr(d), self.gpr(b));
                let y = if matches!(op, andc | orc) { self.b.ins().bnot(y) } else { y };
                let v = match op {
                    and | andc | nand => self.b.ins().band(x, y),
                    xor | eqv => self.b.ins().bxor(x, y),
                    _ if d == b && op == or => x,
                    _ => self.b.ins().bor(x, y),
                };
                let v = if matches!(op, nor | nand | eqv) { self.b.ins().bnot(v) } else { v };
                self.result(a, v, rc);
            }
            extsb | extsh | extsw => {
                let rs = self.gpr(d);
                let t = [I8, I16, I32][usize::from(op != extsb) + usize::from(op == extsw)];
                let v = self.b.ins().ireduce(t, rs);
                let v = self.b.ins().sextend(I64, v);
                self.result(a, v, rc);
            }
            cntlzw => {
                let v = self.gpr32(d);
                let v = self.b.ins().clz(v);
                let v = self.b.ins().uextend(I64, v);
                self.result(a, v, rc);
            }
            cntlzd => {
                let v = self.gpr(d);
                let v = self.b.ins().clz(v);
                self.result(a, v, rc);
            }
            rlwinm | rlwnm | rlwimi => {
                let v = self.gpr32(d);
                let v = if op == rlwnm {
                    let by = self.gpr32(b);
                    self.b.ins().rotl(v, by)
                } else {
                    self.b.ins().rotl_imm_s(v, i.sh() as i64)
                };
                let mut v = self.b.ins().uextend(I64, v);
                let (from, to) = (i.mb() as u32 + 32, i.me() as u32 + 32);
                if from > to {
                    // The mask goes around through the high half, which has a copy.
                    let high = self.b.ins().ishl_imm_s(v, 32);
                    v = self.b.ins().bor(v, high);
                }
                let mask = ones(from, to);
                v = self.b.ins().band_imm_s(v, mask);
                if op == rlwimi {
                    let ra = self.gpr(a);
                    let rest = self.b.ins().band_imm_s(ra, !mask);
                    v = self.b.ins().bor(v, rest);
                }
                self.result(a, v, rc);
            }
            rldicl | rldicr | rldic | rldimi | rldcl | rldcr => {
                let v = self.gpr(d);
                let v = if matches!(op, rldcl | rldcr) {
                    let by = self.gpr(b);
                    self.b.ins().rotl(v, by)
                } else {
                    self.b.ins().rotl_imm_s(v, i64::from(i.sh64()))
                };
                let mask = match op {
                    rldicl | rldcl => ones(i.mb64(), 63),
                    rldicr | rldcr => ones(0, i.mb64()),
                    _ => ones(i.mb64(), 63 - i.sh64()),
                };
                let mut v = self.b.ins().band_imm_s(v, mask);
                if op == rldimi {
                    let ra = self.gpr(a);
                    let rest = self.b.ins().band_imm_s(ra, !mask);
                    v = self.b.ins().bor(v, rest);
                }
                self.result(a, v, rc);
            }
            slw | srw => {
                // Done in 64 bits, where shifts of 32 to 63 push everything out by themselves.
                let (v, by) = (self.gpr32(d), self.gpr(b));
                let v = self.b.ins().uextend(I64, v);
                let v = if op == slw { self.b.ins().ishl(v, by) } else { self.b.ins().ushr(v, by) };
                let v = self.b.ins().band_imm_s(v, 0xFFFF_FFFF);
                self.result(a, v, rc);
            }
            sld | srd => {
                let (v, by) = (self.gpr(d), self.gpr(b));
                let v = if op == sld { self.b.ins().ishl(v, by) } else { self.b.ins().ushr(v, by) };
                let all = self.b.ins().band_imm_s(by, 64);
                let zero = self.b.ins().iconst(I64, 0);
                let v = self.b.ins().select(all, zero, v);
                self.result(a, v, rc);
            }
            srawi | sradi => {
                let by = if op == srawi { i.sh() as i64 } else { i64::from(i.sh64()) };
                let v = if op == srawi {
                    let v = self.gpr32(d);
                    self.b.ins().sextend(I64, v)
                } else {
                    self.gpr(d)
                };
                let r = self.b.ins().sshr_imm_s(v, by);
                let negative = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, v, 0);
                let lost = self.b.ins().band_imm_s(v, ((1u64 << by) - 1) as i64);
                let lost = self.b.ins().icmp_imm_s(IntCC::NotEqual, lost, 0);
                let ca = self.b.ins().band(negative, lost);
                self.set(CA, ca);
                self.result(a, r, rc);
            }
            sraw | srad => {
                let (v, by) = if op == sraw {
                    let v = self.gpr32(d);
                    let by = self.gpr(b);
                    (self.b.ins().sextend(I64, v), self.b.ins().band_imm_s(by, 63))
                } else {
                    (self.gpr(d), self.gpr(b))
                };
                let mut r = self.b.ins().sshr(v, by);
                let back = self.b.ins().ishl(r, by);
                let mut lost = self.b.ins().icmp(IntCC::NotEqual, back, v);
                let negative = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, v, 0);
                if op == srad {
                    let far = self.b.ins().band_imm_s(by, 64);
                    let far = self.b.ins().icmp_imm_s(IntCC::NotEqual, far, 0);
                    let sign = self.b.ins().sshr_imm_s(v, 63);
                    r = self.b.ins().select(far, sign, r);
                    lost = self.b.ins().bor(lost, far);
                }
                let ca = self.b.ins().band(negative, lost);
                self.set(CA, ca);
                self.result(a, r, rc);
            }

            _ if let Some(m) = Access::of(op) => self.access(m, i),
            dcbz => {
                let at = self.sum_x(a, b);
                let at = self.b.ins().band_imm_s(at, 0xFFFF_FF80);
                let at = self.b.ins().iadd(self.memory, at);
                let zero = self.b.ins().iconst(I64, 0);
                for n in 0..16 {
                    self.b.ins().store(guest(), zero, at, n * 8);
                }
            }
            dcbt | dcbtst | dcbst | dcbf | icbi | isync | eieio | dss => {}
            // `lwsync` orders what this processor orders by itself.
            sync if d & 3 == 1 => {}
            sync => {
                self.b.ins().fence();
            }
            lvx => {
                let at = self.sum_x(a, b);
                let at = self.b.ins().band_imm_s(at, 0xFFFF_FFF0);
                let at = self.b.ins().iadd(self.memory, at);
                let v = self.b.ins().load(I8X16, guest(), at, 0);
                let v = self.reversed(v);
                self.set_vr(d, v);
            }
            stvx => {
                let at = self.sum_x(a, b);
                let at = self.b.ins().band_imm_s(at, 0xFFFF_FFF0);
                let at = self.b.ins().iadd(self.memory, at);
                let v = self.vr(d);
                let v = self.reversed(v);
                self.b.ins().store(guest(), v, at, 0);
            }

            // Floating point. The forms that also set CR1 are not used by compiled code.
            _ if raw >> 26 == 63 && rc && !matches!(op, fcmpu | fcmpo) => self.interpret(raw, at),
            _ if raw >> 26 == 59 && rc => self.interpret(raw, at),
            fadds | fsubs | fmuls | fdivs | fsqrts => {
                let other = if op == fmuls { i.rc() } else { b };
                let first = if op == fsqrts { b } else { a };
                // With singles in, single arithmetic gives the same as double arithmetic rounded.
                let known = (self.singles.get(&first).copied(), self.singles.get(&other).copied());
                let v = if let (Some(x), Some(y)) = known {
                    self.float(op, x, y)
                } else {
                    let (x, y) = (self.fpr(first), self.fpr(other));
                    let v = self.float(op, x, y);
                    self.b.ins().fdemote(F32, v)
                };
                self.set_single(d, v);
            }
            fadd | fsub | fmul | fdiv | fsqrt => {
                let (x, y) = (self.fpr(if op == fsqrt { b } else { a }), self.fpr(if op == fmul { i.rc() } else { b }));
                let v = self.float(op, x, y);
                self.set(F + d, v);
            }
            fmadd | fmsub | fnmadd | fnmsub | fmadds | fmsubs | fnmadds | fnmsubs => {
                let (x, y, z) = (self.fpr(a), self.fpr(i.rc()), self.fpr(b));
                let z = if matches!(op, fmsub | fnmsub | fmsubs | fnmsubs) { self.b.ins().fneg(z) } else { z };
                let v = self.b.ins().fma(x, y, z);
                let v = if matches!(op, fnmadd | fnmsub | fnmadds | fnmsubs) { self.b.ins().fneg(v) } else { v };
                if raw >> 26 == 59 {
                    let v = self.b.ins().fdemote(F32, v);
                    self.set_single(d, v);
                } else {
                    self.set(F + d, v);
                }
            }
            fres | frsqrte => {
                let v = self.fpr(b);
                let v = if op == frsqrte { self.b.ins().sqrt(v) } else { v };
                let one = self.b.ins().f64const(1.0);
                let v = self.b.ins().fdiv(one, v);
                if op == fres {
                    let v = self.b.ins().fdemote(F32, v);
                    self.set_single(d, v);
                } else {
                    self.set(F + d, v);
                }
            }
            frsp => {
                let v = match self.singles.get(&b) {
                    Some(&v) => v,
                    None => {
                        let v = self.fpr(b);
                        self.b.ins().fdemote(F32, v)
                    }
                };
                self.set_single(d, v);
            }
            fmr => {
                let (v, single) = (self.fpr(b), self.singles.get(&b).copied());
                self.set(F + d, v);
                if let Some(s) = single {
                    self.singles.insert(d, s);
                }
            }
            fneg | fabs | fnabs => {
                if let Some(&v) = self.singles.get(&b) {
                    let v = self.sign(op, v);
                    self.set_single(d, v);
                } else {
                    let v = self.fpr(b);
                    let v = self.sign(op, v);
                    self.set(F + d, v);
                }
            }
            fsel => {
                let (x, y, z) = (self.fpr(a), self.fpr(i.rc()), self.fpr(b));
                let zero = self.b.ins().f64const(0.0);
                let c = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, x, zero);
                let v = self.b.ins().select(c, y, z);
                self.set(F + d, v);
            }
            fcmpu | fcmpo => {
                let (x, y) = match (self.singles.get(&a).copied(), self.singles.get(&b).copied()) {
                    (Some(x), Some(y)) => (x, y),
                    _ => (self.fpr(a), self.fpr(b)),
                };
                use FloatCC::*;
                for (bit, cc) in [(LT, LessThan), (GT, GreaterThan), (EQ, Equal), (SO, Unordered)] {
                    let r = self.b.ins().fcmp(cc, x, y);
                    self.set(C + i.crfd() * 4 + bit, r);
                }
            }
            fctiw | fctiwz | fctid | fctidz => {
                let v = self.fpr(b);
                let v = if matches!(op, fctiw | fctid) { self.b.ins().nearest(v) } else { v };
                let nan = self.b.ins().fcmp(FloatCC::Unordered, v, v);
                let (t, lowest) =
                    if matches!(op, fctiw | fctiwz) { (I32, i64::from(1u32 << 31)) } else { (I64, i64::MIN) };
                let r = self.b.ins().fcvt_to_sint_sat(t, v);
                let lowest = self.b.ins().iconst(t, lowest);
                let mut r = self.b.ins().select(nan, lowest, r);
                if t == I32 {
                    r = self.b.ins().uextend(I64, r);
                    r = self.b.ins().bor_imm_s(r, 0xFFF8_0000_0000_0000u64 as i64);
                }
                let v = self.b.ins().bitcast(F64, MemFlagsData::new(), r);
                self.set(F + d, v);
            }
            fcfid => {
                let v = self.fpr(b);
                let v = self.b.ins().bitcast(I64, MemFlagsData::new(), v);
                let v = self.b.ins().fcvt_from_sint(F64, v);
                self.set(F + d, v);
            }

            // The vector instructions the game uses most; the interpreter has the rest.
            vand | vandc | vor | vxor | vnor => {
                let (x, y) = (self.vr(a), self.vr(b));
                let v = match op {
                    vand => self.b.ins().band(x, y),
                    vandc => self.b.ins().band_not(x, y),
                    vxor => self.b.ins().bxor(x, y),
                    vor => self.b.ins().bor(x, y),
                    _ => {
                        let v = self.b.ins().bor(x, y);
                        self.b.ins().bnot(v)
                    }
                };
                self.set_vr(d, v);
            }
            vsel => {
                let (x, y, by) = (self.vr(a), self.vr(b), self.vr(i.rc()));
                let v = self.b.ins().bitselect(by, y, x);
                self.set_vr(d, v);
            }
            vaddfp | vsubfp => {
                let (x, y) = (self.vr_as(a, F32X4), self.vr_as(b, F32X4));
                let v = if op == vaddfp { self.b.ins().fadd(x, y) } else { self.b.ins().fsub(x, y) };
                self.set_vr(d, v);
            }
            vmaddfp | vnmsubfp => {
                let (x, y, z) = (self.vr_as(a, F32X4), self.vr_as(i.rc(), F32X4), self.vr_as(b, F32X4));
                let v = if op == vmaddfp {
                    self.b.ins().fma(x, y, z)
                } else {
                    let z = self.b.ins().fneg(z);
                    let v = self.b.ins().fma(x, y, z);
                    self.b.ins().fneg(v)
                };
                self.set_vr(d, v);
            }
            vadduwm | vsubuwm => {
                let (x, y) = (self.vr_as(a, I32X4), self.vr_as(b, I32X4));
                let v = if op == vadduwm { self.b.ins().iadd(x, y) } else { self.b.ins().isub(x, y) };
                self.set_vr(d, v);
            }
            vspltw => {
                // Lanes count from the other end here.
                let v = self.vr_as(b, I32X4);
                let v = self.b.ins().extractlane(v, 3 - (a as u8 & 3));
                let v = self.b.ins().splat(I32X4, v);
                self.set_vr(d, v);
            }
            vspltisw => {
                let v = (a as i32) << 27 >> 27;
                let v = self.b.ins().iconst(I32, i64::from(v as u32));
                let v = self.b.ins().splat(I32X4, v);
                self.set_vr(d, v);
            }
            _ => self.interpret(raw, at),
        }
        true
    }

    fn sign(&mut self, op: Op, v: Value) -> Value {
        match op {
            Op::fneg => self.b.ins().fneg(v),
            Op::fabs => self.b.ins().fabs(v),
            _ => {
                let v = self.b.ins().fabs(v);
                self.b.ins().fneg(v)
            }
        }
    }

    fn float(&mut self, op: Op, x: Value, y: Value) -> Value {
        use Op::*;
        match op {
            fadd | fadds => self.b.ins().fadd(x, y),
            fsub | fsubs => self.b.ins().fsub(x, y),
            fmul | fmuls => self.b.ins().fmul(x, y),
            fdiv | fdivs => self.b.ins().fdiv(x, y),
            _ => self.b.ins().sqrt(x),
        }
    }

    fn jump_table(&mut self, targets: &[u32]) {
        let to = self.get(CTR);
        let to = self.b.ins().ireduce(I32, to);
        let mut switch = Switch::new();
        let mut elsewhere = Vec::new();
        for &t in targets {
            if switch.entries().contains_key(&u128::from(t)) {
                continue;
            }
            let block = match self.blocks.get(&t) {
                Some(&b) => {
                    self.edge(t);
                    b
                }
                None => {
                    let b = self.b.create_block();
                    elsewhere.push((b, t));
                    b
                }
            };
            switch.set_entry(u128::from(t), block);
        }
        let otherwise = self.b.create_block();
        self.b.set_cold_block(otherwise);
        switch.emit(&mut self.b, to, otherwise);
        let changed = self.changed;
        for (block, t) in elsewhere {
            self.changed = changed;
            self.b.switch_to_block(block);
            self.leave_for(t);
        }
        self.changed = changed;
        self.b.switch_to_block(otherwise);
        self.jump_register();
        self.changed = changed;
    }

    fn access(&mut self, m: Access, i: Insn) {
        let (d, a, b) = (i.rd(), i.ra(), i.rb());
        // The updated register gets the whole sum; the address is its low half.
        let (at, sum) = if m.indexed {
            let sum = self.sum_x(a, b);
            (self.address(sum, 0), Some(sum))
        } else {
            (self.place_d(a, if m.ds { i.ds() } else { i.simm() }), None)
        };
        let update = m.update.then(|| {
            sum.unwrap_or_else(|| {
                let ra = self.gpr(a);
                self.b.ins().iadd_imm_s(ra, if m.ds { i.ds() } else { i.simm() })
            })
        });
        match m.what {
            What::Load { signed } => {
                let v = self.load_at(m.size, at, !m.little);
                let v = match (m.size, signed) {
                    (I64, _) => v,
                    (_, true) => self.b.ins().sextend(I64, v),
                    _ => self.b.ins().uextend(I64, v),
                };
                self.set(d, v);
            }
            What::Store => {
                let v = self.gpr(d);
                let v = if m.size == I64 { v } else { self.b.ins().ireduce(m.size, v) };
                self.store_at(at, v, !m.little);
            }
            What::LoadFloat => {
                let v = self.load_at(m.size, at, true);
                if m.size == I32 {
                    let v = self.b.ins().bitcast(F32, MemFlagsData::new(), v);
                    self.set_single(d, v);
                } else {
                    let v = self.b.ins().bitcast(F64, MemFlagsData::new(), v);
                    self.set(F + d, v);
                }
            }
            What::StoreFloat => {
                let v = match (m.size, self.singles.get(&d).copied()) {
                    (I32, Some(v)) => v,
                    (I32, None) => {
                        let v = self.fpr(d);
                        self.b.ins().fdemote(F32, v)
                    }
                    _ => self.fpr(d),
                };
                let v = self.b.ins().bitcast(m.size, MemFlagsData::new(), v);
                self.store_at(at, v, true);
            }
            What::StoreLowWord => {
                let v = self.fpr(d);
                let v = self.b.ins().bitcast(I64, MemFlagsData::new(), v);
                let v = self.b.ins().ireduce(I32, v);
                self.store_at(at, v, true);
            }
        }
        if let Some(v) = update {
            self.set(a, v);
        }
    }
}

/// Which way the lanes of a bitcast vector count.
fn little() -> MemFlagsData {
    MemFlagsData::new().with_endianness(ir::Endianness::Little)
}

/// Ones from bit `from` to bit `to`, counted from the highest; around the end when `from` is greater.
fn ones(from: u32, to: u32) -> i64 {
    let (head, tail) = (u64::MAX >> from, u64::MAX << (63 - to));
    (if from <= to { head & tail } else { head | tail }) as i64
}

/// Has the overflow bit in its encoding.
fn arithmetic(op: Op) -> bool {
    use Op::*;
    matches!(
        op,
        add | addc
            | adde
            | addze
            | addme
            | subf
            | subfc
            | subfe
            | subfze
            | subfme
            | neg
            | mullw
            | mulld
            | divw
            | divwu
            | divd
            | divdu
    )
}

#[derive(Clone, Copy)]
enum What {
    Load { signed: bool },
    Store,
    LoadFloat,
    StoreFloat,
    StoreLowWord,
}

/// The plain loads and stores, by their properties.
#[derive(Clone, Copy)]
struct Access {
    what: What,
    size: Type,
    indexed: bool,
    update: bool,
    /// The displacement is a multiple of 4 that shares its low bits with the opcode.
    ds: bool,
    /// Bytes in the other order.
    little: bool,
}

impl Access {
    fn of(op: Op) -> Option<Self> {
        use Op::*;
        let load = What::Load { signed: false };
        let signed = What::Load { signed: true };
        let (what, size, indexed, update) = match op {
            lbz => (load, I8, false, false),
            lbzu => (load, I8, false, true),
            lbzx => (load, I8, true, false),
            lbzux => (load, I8, true, true),
            lhz => (load, I16, false, false),
            lhzu => (load, I16, false, true),
            lhzx => (load, I16, true, false),
            lhzux => (load, I16, true, true),
            lha => (signed, I16, false, false),
            lhau => (signed, I16, false, true),
            lhax => (signed, I16, true, false),
            lhaux => (signed, I16, true, true),
            lwz => (load, I32, false, false),
            lwzu => (load, I32, false, true),
            lwzx => (load, I32, true, false),
            lwzux => (load, I32, true, true),
            lwa => (signed, I32, false, false),
            lwax => (signed, I32, true, false),
            lwaux => (signed, I32, true, true),
            ld => (load, I64, false, false),
            ldu => (load, I64, false, true),
            ldx => (load, I64, true, false),
            ldux => (load, I64, true, true),
            lhbrx => (load, I16, true, false),
            lwbrx => (load, I32, true, false),
            ldbrx => (load, I64, true, false),
            stb => (What::Store, I8, false, false),
            stbu => (What::Store, I8, false, true),
            stbx => (What::Store, I8, true, false),
            stbux => (What::Store, I8, true, true),
            sth => (What::Store, I16, false, false),
            sthu => (What::Store, I16, false, true),
            sthx => (What::Store, I16, true, false),
            sthux => (What::Store, I16, true, true),
            stw => (What::Store, I32, false, false),
            stwu => (What::Store, I32, false, true),
            stwx => (What::Store, I32, true, false),
            stwux => (What::Store, I32, true, true),
            std_ => (What::Store, I64, false, false),
            stdu => (What::Store, I64, false, true),
            stdx => (What::Store, I64, true, false),
            stdux => (What::Store, I64, true, true),
            sthbrx => (What::Store, I16, true, false),
            stwbrx => (What::Store, I32, true, false),
            stdbrx => (What::Store, I64, true, false),
            lfs => (What::LoadFloat, I32, false, false),
            lfsu => (What::LoadFloat, I32, false, true),
            lfsx => (What::LoadFloat, I32, true, false),
            lfsux => (What::LoadFloat, I32, true, true),
            lfd => (What::LoadFloat, I64, false, false),
            lfdu => (What::LoadFloat, I64, false, true),
            lfdx => (What::LoadFloat, I64, true, false),
            lfdux => (What::LoadFloat, I64, true, true),
            stfs => (What::StoreFloat, I32, false, false),
            stfsu => (What::StoreFloat, I32, false, true),
            stfsx => (What::StoreFloat, I32, true, false),
            stfsux => (What::StoreFloat, I32, true, true),
            stfd => (What::StoreFloat, I64, false, false),
            stfdu => (What::StoreFloat, I64, false, true),
            stfdx => (What::StoreFloat, I64, true, false),
            stfdux => (What::StoreFloat, I64, true, true),
            stfiwx => (What::StoreLowWord, I32, true, false),
            _ => return None,
        };
        let ds = matches!(op, ld | ldu | lwa | std_ | stdu);
        let little = matches!(op, lhbrx | lwbrx | ldbrx | sthbrx | stwbrx | stdbrx);
        Some(Self { what, size, indexed, update, ds, little })
    }
}
