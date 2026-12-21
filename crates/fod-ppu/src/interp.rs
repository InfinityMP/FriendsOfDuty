//! An interpreter, one instruction at a time, written from the architecture manuals and not from the code generator: the
//! two are checked against each other. It also runs what was not translated.
//!
//! Where the manual leaves a result undefined, it gives what is simplest to give in both. The status bits of
//! floating-point arithmetic (FPSCR) are kept as written, but arithmetic does not set them.

use crate::cpu::{Cpu, EQ, GT, LT, NO_RESERVATION, SO};
use crate::insn::{Insn, Op, decode};

/// Memory and clock.
pub trait Machine {
    fn load<const N: usize>(&mut self, at: u32) -> Result<[u8; N], Stop>;
    fn store<const N: usize>(&mut self, at: u32, bytes: [u8; N]) -> Result<(), Stop>;
    /// Stores `new` if `old` is still there, as one step no other thread can come between.
    fn swap<const N: usize>(&mut self, at: u32, old: [u8; N], new: [u8; N]) -> Result<bool, Stop>;
    /// The time base register.
    fn time(&mut self) -> u64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    NotAnInstruction,
    /// An instruction the game does not use, which nobody wrote.
    Unsupported(Op),
    /// The program stopped itself (`tw`, `td`).
    Trap,
    /// A [`Machine`] refused an address.
    Memory(u32),
}

/// Where to go after an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Following,
    Jump(u32),
    /// A jump that set the link register.
    Call(u32),
    SystemCall,
}

/// Ones from bit `from` to bit `to`, bit 0 being the highest; around the end when `from` is the greater.
fn mask(from: u32, to: u32) -> u64 {
    let (a, b) = (u64::MAX >> from, u64::MAX << (63 - to));
    if from <= to { a & b } else { a | b }
}

fn words(v: u128) -> [u32; 4] {
    let b = v.to_be_bytes();
    std::array::from_fn(|i| u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]))
}

fn halves(v: u128) -> [i16; 8] {
    let b = v.to_be_bytes();
    std::array::from_fn(|i| i16::from_be_bytes([b[i * 2], b[i * 2 + 1]]))
}

fn from_words(w: [u32; 4]) -> u128 {
    w.iter().fold(0, |v, &w| v << 32 | u128::from(w))
}

fn map2(a: u128, b: u128, f: impl Fn(u32, u32) -> u32) -> u128 {
    let (a, b) = (words(a), words(b));
    from_words(std::array::from_fn(|i| f(a[i], b[i])))
}

fn map2f(a: u128, b: u128, f: impl Fn(f32, f32) -> f32) -> u128 {
    map2(a, b, |a, b| f(f32::from_bits(a), f32::from_bits(b)).to_bits())
}

fn map1f(b: u128, f: impl Fn(f32) -> f32) -> u128 {
    map2f(b, b, |b, _| f(b))
}

/// As the hardware turns numbers into integers: out of range gives the nearest, NaN the lowest.
fn to_i32(v: f64) -> f64 {
    let i = if v.is_nan() { i32::MIN } else { v as i32 };
    f64::from_bits(0xFFF8_0000_0000_0000 | u64::from(i as u32))
}

fn to_i64(v: f64) -> f64 {
    f64::from_bits(if v.is_nan() { i64::MIN } else { v as i64 } as u64)
}

impl Cpu {
    fn compare<T: PartialOrd>(&mut self, field: usize, a: T, b: T) {
        let so = self.so;
        let f = &mut self.cr[field * 4..field * 4 + 4];
        (f[LT], f[GT], f[EQ], f[SO]) = (u8::from(a < b), u8::from(a > b), u8::from(a == b), so);
    }

    fn compare_float(&mut self, field: usize, a: f64, b: f64) {
        self.compare(field, a, b);
        self.cr[field * 4 + SO] = u8::from(a.is_nan() || b.is_nan());
    }

    /// Sets CR6 from a vector comparison: all true, or all false.
    fn compare_vector(&mut self, i: Insn, a: usize, b: usize, f: impl Fn(u32, u32) -> bool) {
        let v = map2(self.vr[a], self.vr[b], |a, b| if f(a, b) { u32::MAX } else { 0 });
        self.vr[i.rd()] = v;
        if i.0 & 0x400 != 0 {
            self.cr[24..28].copy_from_slice(&[u8::from(v == u128::MAX), 0, u8::from(v == 0), 0]);
        }
    }

    /// `a + b + carry` into `rd`, with the flags asked for.
    fn add(&mut self, i: Insn, a: u64, b: u64, carry: u8, sets_carry: bool) {
        let sum = u128::from(a) + u128::from(b) + u128::from(carry);
        let r = sum as u64;
        if sets_carry {
            self.ca = (sum >> 64) as u8;
        }
        if i.oe() {
            self.overflow((a ^ r) & (b ^ r) & 1 << 63 != 0);
        }
        self.result(i.rd(), r, i.rcbit());
    }

    fn overflow(&mut self, ov: bool) {
        self.ov = u8::from(ov);
        self.so |= self.ov;
    }

    fn result(&mut self, to: usize, v: u64, record: bool) {
        self.gpr[to] = v;
        if record {
            self.compare(0, v as i64, 0);
        }
    }

    fn float(&mut self, i: Insn, v: f64) {
        self.fpr[i.rd()] = v;
        if i.rcbit() {
            let top = self.fpscr >> 28;
            self.set_cr_word(top << 24, 0x40);
        }
    }
}

/// Runs the instruction `raw` at `at`.
pub fn step<M: Machine>(c: &mut Cpu, m: &mut M, at: u32, raw: u32) -> Result<Next, Stop> {
    use Op::*;
    let i = Insn(raw);
    let op = decode(raw).ok_or(Stop::NotAnInstruction)?;
    let (d, a, b) = (i.rd(), i.ra(), i.rb());
    let (ra, rb, rs) = (c.gpr[a], c.gpr[b], c.gpr[d]);
    let ra0 = if a == 0 { 0 } else { ra };
    // Addresses are 32 bits; an update keeps the whole sum.
    let ea_d = ra0.wrapping_add(i.simm() as u64);
    let ea_ds = ra0.wrapping_add(i.ds() as u64);
    let ea_x = ra0.wrapping_add(rb);
    let (fa, fb, fc) = (c.fpr[a], c.fpr[b], c.fpr[i.rc()]);
    let (va, vb, vc) = (c.vr[a], c.vr[b], c.vr[i.rc()]);
    let rc = i.rcbit();
    let single = |v: f64| f64::from(v as f32);

    macro_rules! load {
        ($ty:ty, $ea:expr, $update:expr, $as:ty) => {{
            let ea: u64 = $ea;
            c.gpr[d] = <$ty>::from_be_bytes(m.load(ea as u32)?) as $as as u64;
            if $update {
                c.gpr[a] = ea;
            }
        }};
    }
    macro_rules! store {
        ($ty:ty, $ea:expr, $update:expr) => {{
            let ea: u64 = $ea;
            m.store(ea as u32, (rs as $ty).to_be_bytes())?;
            if $update {
                c.gpr[a] = ea;
            }
        }};
    }
    macro_rules! float {
        (load $ty:ty, $ea:expr, $update:expr) => {{
            let ea: u64 = $ea;
            c.fpr[d] = <$ty>::from_be_bytes(m.load(ea as u32)?) as f64;
            if $update {
                c.gpr[a] = ea;
            }
        }};
        (store $ty:ty, $ea:expr, $update:expr) => {{
            let ea: u64 = $ea;
            m.store(ea as u32, (c.fpr[d] as $ty).to_be_bytes())?;
            if $update {
                c.gpr[a] = ea;
            }
        }};
    }
    macro_rules! logic {
        ($v:expr) => {
            c.result(a, $v, rc)
        };
    }
    macro_rules! cr_logic {
        ($f:expr) => {{
            let f: fn(u8, u8) -> u8 = $f;
            c.cr[d] = f(c.cr[a], c.cr[b]) & 1;
        }};
    }
    let traps = |to: usize, x: i64, y: i64, ux: u64, uy: u64| {
        to & 16 != 0 && x < y
            || to & 8 != 0 && x > y
            || to & 4 != 0 && x == y
            || to & 2 != 0 && ux < uy
            || to & 1 != 0 && ux > uy
    };

    match op {
        // Branches
        b_ => {
            let to = i.target(at);
            if i.lk() {
                c.lr = u64::from(at) + 4;
                return Ok(Next::Call(to));
            }
            return Ok(Next::Jump(to));
        }
        bc | bclr | bcctr => {
            let bo = d;
            if bo & 4 == 0 && op != bcctr {
                c.ctr = c.ctr.wrapping_sub(1);
            }
            let counted = bo & 4 != 0 || op == bcctr || (c.ctr as u32 != 0) != (bo & 2 != 0);
            let holds = bo & 16 != 0 || (c.cr[a] != 0) == (bo & 8 != 0);
            let to = match op {
                bc => i.target(at),
                bclr => c.lr as u32 & !3,
                _ => c.ctr as u32 & !3,
            };
            if i.lk() {
                c.lr = u64::from(at) + 4;
            }
            if counted && holds {
                return Ok(if i.lk() { Next::Call(to) } else { Next::Jump(to) });
            }
        }
        sc => return Ok(Next::SystemCall),
        tw | twi => {
            let y = if op == tw { rb as i32 } else { i.simm() as i32 };
            if traps(d, (ra as i32).into(), y.into(), (ra as u32).into(), (y as u32).into()) {
                return Err(Stop::Trap);
            }
        }
        td | tdi => {
            let y = if op == td { rb as i64 } else { i.simm() };
            if traps(d, ra as i64, y, ra, y as u64) {
                return Err(Stop::Trap);
            }
        }

        // Condition register
        mcrf => c.cr.copy_within(i.crfs() * 4..i.crfs() * 4 + 4, i.crfd() * 4),
        crnor => cr_logic!(|a, b| !(a | b)),
        crandc => cr_logic!(|a, b| a & !b),
        crxor => cr_logic!(|a, b| a ^ b),
        crnand => cr_logic!(|a, b| !(a & b)),
        crand => cr_logic!(|a, b| a & b),
        creqv => cr_logic!(|a, b| !(a ^ b)),
        crorc => cr_logic!(|a, b| a | !b),
        cror => cr_logic!(|a, b| a | b),
        mfcr => c.gpr[d] = c.cr_word().into(),
        mtcrf => c.set_cr_word(rs as u32, i.crm()),
        cmp if i.l() => c.compare(i.crfd(), ra as i64, rb as i64),
        cmp => c.compare(i.crfd(), ra as i32, rb as i32),
        cmpi if i.l() => c.compare(i.crfd(), ra as i64, i.simm()),
        cmpi => c.compare(i.crfd(), ra as i32, i.simm() as i32),
        cmpl if i.l() => c.compare(i.crfd(), ra, rb),
        cmpl => c.compare(i.crfd(), ra as u32, rb as u32),
        cmpli if i.l() => c.compare(i.crfd(), ra, i.uimm()),
        cmpli => c.compare(i.crfd(), ra as u32, i.uimm() as u32),

        // Special registers
        mfspr => {
            c.gpr[d] = match i.spr() {
                1 => c.xer(),
                8 => c.lr,
                9 => c.ctr,
                256 => c.vrsave.into(),
                268 => m.time(),
                _ => return Err(Stop::Unsupported(op)),
            }
        }
        mtspr => match i.spr() {
            1 => c.set_xer(rs),
            8 => c.lr = rs,
            9 => c.ctr = rs,
            256 => c.vrsave = rs as u32,
            _ => return Err(Stop::Unsupported(op)),
        },
        mftb => {
            let t = m.time();
            c.gpr[d] = if i.spr() == 269 { t >> 32 } else { t };
        }

        // Whole-number arithmetic
        addi => c.gpr[d] = ea_d,
        addis => c.gpr[d] = ra0.wrapping_add((i.simm() << 16) as u64),
        addic | addic_rc => {
            let (r, carry) = ra.overflowing_add(i.simm() as u64);
            c.ca = carry.into();
            c.result(d, r, op == addic_rc);
        }
        subfic => {
            let imm = i.simm() as u64;
            c.ca = (imm >= ra).into();
            c.gpr[d] = imm.wrapping_sub(ra);
        }
        mulli => c.gpr[d] = ra.wrapping_mul(i.simm() as u64),
        add => c.add(i, ra, rb, 0, false),
        addc => c.add(i, ra, rb, 0, true),
        adde => c.add(i, ra, rb, c.ca, true),
        addze => c.add(i, ra, 0, c.ca, true),
        addme => c.add(i, ra, u64::MAX, c.ca, true),
        subf => c.add(i, !ra, rb, 1, false),
        subfc => c.add(i, !ra, rb, 1, true),
        subfe => c.add(i, !ra, rb, c.ca, true),
        subfze => c.add(i, !ra, 0, c.ca, true),
        subfme => c.add(i, !ra, u64::MAX, c.ca, true),
        neg => c.add(i, !ra, 0, 1, false),
        mullw => {
            let r = i64::from(ra as i32) * i64::from(rb as i32);
            if i.oe() {
                c.overflow(i32::try_from(r).is_err());
            }
            c.result(d, r as u64, rc);
        }
        mulld => {
            let (r, over) = (ra as i64).overflowing_mul(rb as i64);
            if i.oe() {
                c.overflow(over);
            }
            c.result(d, r as u64, rc);
        }
        mulhw => c.result(d, ((i64::from(ra as i32) * i64::from(rb as i32)) >> 32) as u64, rc),
        mulhwu => c.result(d, (u64::from(ra as u32) * u64::from(rb as u32)) >> 32, rc),
        mulhd => c.result(d, ((i128::from(ra as i64) * i128::from(rb as i64)) >> 64) as u64, rc),
        mulhdu => c.result(d, ((u128::from(ra) * u128::from(rb)) >> 64) as u64, rc),
        divw | divwu | divd | divdu => {
            let r = match op {
                divw => (ra as i32).checked_div(rb as i32).map(|r| u64::from(r as u32)),
                divwu => (ra as u32).checked_div(rb as u32).map(u64::from),
                divd => (ra as i64).checked_div(rb as i64).map(|r| r as u64),
                _ => ra.checked_div(rb),
            };
            if i.oe() {
                c.overflow(r.is_none());
            }
            c.result(d, r.unwrap_or(0), rc);
        }

        // Logic, shifts and rotates
        ori => c.gpr[a] = rs | i.uimm(),
        oris => c.gpr[a] = rs | i.uimm() << 16,
        xori => c.gpr[a] = rs ^ i.uimm(),
        xoris => c.gpr[a] = rs ^ i.uimm() << 16,
        andi_rc => c.result(a, rs & i.uimm(), true),
        andis_rc => c.result(a, rs & i.uimm() << 16, true),
        and => logic!(rs & rb),
        andc => logic!(rs & !rb),
        or => logic!(rs | rb),
        orc => logic!(rs | !rb),
        xor => logic!(rs ^ rb),
        nor => logic!(!(rs | rb)),
        nand => logic!(!(rs & rb)),
        eqv => logic!(!(rs ^ rb)),
        extsb => logic!(rs as i8 as u64),
        extsh => logic!(rs as i16 as u64),
        extsw => logic!(rs as i32 as u64),
        cntlzw => logic!((rs as u32).leading_zeros().into()),
        cntlzd => logic!(rs.leading_zeros().into()),
        rlwinm | rlwnm | rlwimi => {
            let by = if op == rlwnm { rb as u32 & 31 } else { i.sh() as u32 };
            let r = u64::from((rs as u32).rotate_left(by));
            let r = r << 32 | r;
            let m = mask(i.mb() as u32 + 32, i.me() as u32 + 32);
            logic!(if op == rlwimi { r & m | ra & !m } else { r & m });
        }
        rldicl => logic!(rs.rotate_left(i.sh64()) & mask(i.mb64(), 63)),
        rldicr => logic!(rs.rotate_left(i.sh64()) & mask(0, i.mb64())),
        rldic => logic!(rs.rotate_left(i.sh64()) & mask(i.mb64(), 63 - i.sh64())),
        rldimi => {
            let m = mask(i.mb64(), 63 - i.sh64());
            logic!(rs.rotate_left(i.sh64()) & m | ra & !m);
        }
        rldcl => logic!(rs.rotate_left(rb as u32 & 63) & mask(i.mb64(), 63)),
        rldcr => logic!(rs.rotate_left(rb as u32 & 63) & mask(0, i.mb64())),
        slw => logic!((rs as u32).checked_shl(rb as u32 & 63).unwrap_or(0).into()),
        srw => logic!((rs as u32).checked_shr(rb as u32 & 63).unwrap_or(0).into()),
        sld => logic!(rs.checked_shl(rb as u32 & 127).unwrap_or(0)),
        srd => logic!(rs.checked_shr(rb as u32 & 127).unwrap_or(0)),
        sraw | srawi => {
            let by = if op == srawi { i.sh() as u32 } else { rb as u32 & 63 };
            let v = i64::from(rs as i32);
            let r = v >> by; // the sign fills whatever `by` is, as it is under 64
            c.ca = (v < 0 && r << by != v).into();
            logic!(r as u64);
        }
        srad | sradi => {
            let by = if op == sradi { i.sh64() } else { rb as u32 & 127 };
            let v = rs as i64;
            let r = v >> by.min(63);
            c.ca = (v < 0 && (by > 63 || r << by != v)).into();
            logic!(r as u64);
        }

        // Loads and stores
        lbz | lbzu => load!(u8, ea_d, op == lbzu, u64),
        lbzx | lbzux => load!(u8, ea_x, op == lbzux, u64),
        lhz | lhzu => load!(u16, ea_d, op == lhzu, u64),
        lhzx | lhzux => load!(u16, ea_x, op == lhzux, u64),
        lha | lhau => load!(i16, ea_d, op == lhau, i64),
        lhax | lhaux => load!(i16, ea_x, op == lhaux, i64),
        lwz | lwzu => load!(u32, ea_d, op == lwzu, u64),
        lwzx | lwzux => load!(u32, ea_x, op == lwzux, u64),
        lwa => load!(i32, ea_ds, false, i64),
        lwax | lwaux => load!(i32, ea_x, op == lwaux, i64),
        ld | ldu => load!(u64, ea_ds, op == ldu, u64),
        ldx | ldux => load!(u64, ea_x, op == ldux, u64),
        stb | stbu => store!(u8, ea_d, op == stbu),
        stbx | stbux => store!(u8, ea_x, op == stbux),
        sth | sthu => store!(u16, ea_d, op == sthu),
        sthx | sthux => store!(u16, ea_x, op == sthux),
        stw | stwu => store!(u32, ea_d, op == stwu),
        stwx | stwux => store!(u32, ea_x, op == stwux),
        std_ | stdu => store!(u64, ea_ds, op == stdu),
        stdx | stdux => store!(u64, ea_x, op == stdux),
        lhbrx => c.gpr[d] = u16::from_le_bytes(m.load(ea_x as u32)?).into(),
        lwbrx => c.gpr[d] = u32::from_le_bytes(m.load(ea_x as u32)?).into(),
        ldbrx => c.gpr[d] = u64::from_le_bytes(m.load(ea_x as u32)?),
        sthbrx => m.store(ea_x as u32, (rs as u16).to_le_bytes())?,
        stwbrx => m.store(ea_x as u32, (rs as u32).to_le_bytes())?,
        stdbrx => m.store(ea_x as u32, rs.to_le_bytes())?,
        lmw => {
            for (n, r) in (d..32).enumerate() {
                c.gpr[r] = u32::from_be_bytes(m.load((ea_d as u32).wrapping_add(n as u32 * 4))?).into();
            }
        }
        stmw => {
            for (n, r) in (d..32).enumerate() {
                m.store((ea_d as u32).wrapping_add(n as u32 * 4), (c.gpr[r] as u32).to_be_bytes())?;
            }
        }
        lfs | lfsu => float!(load f32, ea_d, op == lfsu),
        lfsx | lfsux => float!(load f32, ea_x, op == lfsux),
        lfd | lfdu => float!(load f64, ea_d, op == lfdu),
        lfdx | lfdux => float!(load f64, ea_x, op == lfdux),
        stfs | stfsu => float!(store f32, ea_d, op == stfsu),
        stfsx | stfsux => float!(store f32, ea_x, op == stfsux),
        stfd | stfdu => float!(store f64, ea_d, op == stfdu),
        stfdx | stfdux => float!(store f64, ea_x, op == stfdux),
        stfiwx => m.store(ea_x as u32, (c.fpr[d].to_bits() as u32).to_be_bytes())?,

        // Reservations: the store happens if the value is unchanged.
        lwarx => {
            let v = u32::from_be_bytes(m.load(ea_x as u32)?);
            (c.reserved_at, c.reserved, c.gpr[d]) = (ea_x as u32 as u64, v.into(), v.into());
        }
        ldarx => {
            let v = u64::from_be_bytes(m.load(ea_x as u32)?);
            (c.reserved_at, c.reserved, c.gpr[d]) = (ea_x as u32 as u64, v, v);
        }
        stwcx | stdcx => {
            let to = ea_x as u32;
            let done = c.reserved_at == u64::from(to)
                && if op == stwcx {
                    m.swap(to, (c.reserved as u32).to_be_bytes(), (rs as u32).to_be_bytes())?
                } else {
                    m.swap(to, c.reserved.to_be_bytes(), rs.to_be_bytes())?
                };
            c.reserved_at = NO_RESERVATION;
            c.cr[..4].copy_from_slice(&[0, 0, done.into(), c.so]);
        }

        // Caches and order. Memory is one here, and stronger ordered than the console's.
        dcbz => {
            for n in 0..16 {
                m.store((ea_x as u32 & !127) + n * 8, [0u8; 8])?;
            }
        }
        dcbt | dcbtst | dcbst | dcbf | icbi | isync | eieio | dss => {}
        sync => std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst),

        // Floating point
        fadd => c.float(i, fa + fb),
        fsub => c.float(i, fa - fb),
        fmul => c.float(i, fa * fc),
        fdiv => c.float(i, fa / fb),
        fsqrt => c.float(i, fb.sqrt()),
        fmadd => c.float(i, fused(fa, fc, fb)),
        fmsub => c.float(i, fused(fa, fc, -fb)),
        fnmadd => c.float(i, -fused(fa, fc, fb)),
        fnmsub => c.float(i, -fused(fa, fc, -fb)),
        fadds => c.float(i, single(fa + fb)),
        fsubs => c.float(i, single(fa - fb)),
        fmuls => c.float(i, single(fa * fc)),
        fdivs => c.float(i, single(fa / fb)),
        fsqrts => c.float(i, single(fb.sqrt())),
        fmadds => c.float(i, single(fused(fa, fc, fb))),
        fmsubs => c.float(i, single(fused(fa, fc, -fb))),
        fnmadds => c.float(i, single(-fused(fa, fc, fb))),
        fnmsubs => c.float(i, single(-fused(fa, fc, -fb))),
        fres => c.float(i, single(1.0 / fb)),
        frsqrte => c.float(i, 1.0 / fb.sqrt()),
        fsel => c.float(i, if fa >= 0.0 { fc } else { fb }),
        fmr => c.float(i, fb),
        fneg => c.float(i, f64::from_bits(fb.to_bits() ^ 1 << 63)),
        fabs => c.float(i, f64::from_bits(fb.to_bits() & !(1 << 63))),
        fnabs => c.float(i, f64::from_bits(fb.to_bits() | 1 << 63)),
        frsp => c.float(i, single(fb)),
        fctiw => c.float(i, to_i32(fb.round_ties_even())),
        fctiwz => c.float(i, to_i32(fb)),
        fctid => c.float(i, to_i64(fb.round_ties_even())),
        fctidz => c.float(i, to_i64(fb)),
        fcfid => c.float(i, fb.to_bits() as i64 as f64),
        fcmpu | fcmpo => c.compare_float(i.crfd(), fa, fb),
        mffs => c.float(i, f64::from_bits(c.fpscr.into())),
        mtfsf => {
            let fields = (0..8).filter(|f| i.fm() & 0x80 >> f != 0).fold(0u32, |m, f| m | 0xF000_0000 >> (f * 4));
            c.fpscr = c.fpscr & !fields | fb.to_bits() as u32 & fields;
        }
        mtfsb0 => c.fpscr &= !(0x8000_0000 >> d),
        mtfsb1 => c.fpscr |= 0x8000_0000 >> d,
        mcrfs => {
            let v = c.fpscr >> (28 - i.crfs() * 4) & 15;
            c.set_cr_word(v << (28 - i.crfd() * 4), 0x80 >> i.crfd());
        }

        // Vectors
        lvx | lvewx | lvehx | lvebx => c.vr[d] = u128::from_be_bytes(m.load(ea_x as u32 & !15)?),
        stvx => m.store(ea_x as u32 & !15, c.vr[d].to_be_bytes())?,
        stvewx => {
            let to = ea_x as u32 & !3;
            m.store(to, words(c.vr[d])[(to >> 2 & 3) as usize].to_be_bytes())?;
        }
        lvsl => c.vr[d] = u128::from_be_bytes(std::array::from_fn(|n| (ea_x as u8 & 15) + n as u8)),
        lvsr => c.vr[d] = u128::from_be_bytes(std::array::from_fn(|n| 16 - (ea_x as u8 & 15) + n as u8)),
        vand => c.vr[d] = va & vb,
        vandc => c.vr[d] = va & !vb,
        vor => c.vr[d] = va | vb,
        vxor => c.vr[d] = va ^ vb,
        vnor => c.vr[d] = !(va | vb),
        vsel => c.vr[d] = va & !vc | vb & vc,
        vperm => {
            let (a, b, by) = (va.to_be_bytes(), vb.to_be_bytes(), vc.to_be_bytes());
            c.vr[d] = u128::from_be_bytes(by.map(|n| {
                let n = usize::from(n & 31);
                if n < 16 { a[n] } else { b[n - 16] }
            }));
        }
        vsldoi => {
            let by = i.vsh() as u32 * 8;
            c.vr[d] = if by == 0 { va } else { va << by | vb >> (128 - by) };
        }
        vadduwm => c.vr[d] = map2(va, vb, u32::wrapping_add),
        vsubuwm => c.vr[d] = map2(va, vb, u32::wrapping_sub),
        vsubcuw => c.vr[d] = map2(va, vb, |a, b| (a >= b).into()),
        vmaxsw => c.vr[d] = map2(va, vb, |a, b| (a as i32).max(b as i32) as u32),
        vslw => c.vr[d] = map2(va, vb, |a, b| a << (b & 31)),
        vsrw => c.vr[d] = map2(va, vb, |a, b| a >> (b & 31)),
        vsraw => c.vr[d] = map2(va, vb, |a, b| (a as i32 >> (b & 31)) as u32),
        vmulesh | vmulosh => {
            let (x, y, odd) = (halves(va), halves(vb), usize::from(op == vmulosh));
            c.vr[d] =
                from_words(std::array::from_fn(|n| (i32::from(x[n * 2 + odd]) * i32::from(y[n * 2 + odd])) as u32));
        }
        vspltb => c.vr[d] = u128::from_be_bytes([vb.to_be_bytes()[a & 15]; 16]),
        vspltw => c.vr[d] = from_words([words(vb)[a & 3]; 4]),
        vspltish | vspltisw => {
            let v = ((a as i32) << 27 >> 27) as u32;
            c.vr[d] = from_words([if op == vspltisw { v } else { v << 16 | v & 0xFFFF }; 4]);
        }
        vaddfp => c.vr[d] = map2f(va, vb, |a, b| a + b),
        vsubfp => c.vr[d] = map2f(va, vb, |a, b| a - b),
        vmaddfp | vnmsubfp => {
            let [x, y, z] = [va, vb, vc].map(|v| words(v).map(f32::from_bits));
            c.vr[d] = from_words(std::array::from_fn(|n| {
                let r = if op == vmaddfp { fused_single(x[n], z[n], y[n]) } else { -fused_single(x[n], z[n], -y[n]) };
                r.to_bits()
            }));
        }
        vmaxfp => c.vr[d] = map2f(va, vb, |a, b| if a > b || a.is_nan() { a } else { b }),
        vminfp => c.vr[d] = map2f(va, vb, |a, b| if a < b || a.is_nan() { a } else { b }),
        vrefp => c.vr[d] = map1f(vb, |b| 1.0 / b),
        vrsqrtefp => c.vr[d] = map1f(vb, |b| 1.0 / b.sqrt()),
        vexptefp => c.vr[d] = map1f(vb, libm::exp2f),
        vlogefp => c.vr[d] = map1f(vb, libm::log2f),
        vrfiz => c.vr[d] = map1f(vb, f32::trunc),
        vrfip => c.vr[d] = map1f(vb, f32::ceil),
        vrfim => c.vr[d] = map1f(vb, f32::floor),
        vcfsx => c.vr[d] = map2(vb, vb, |b, _| (b as i32 as f32 / (1u32 << a) as f32).to_bits()),
        vcfux => c.vr[d] = map2(vb, vb, |b, _| (b as f32 / (1u32 << a) as f32).to_bits()),
        // Rust's conversions saturate and turn NaN into 0, as these do.
        vctsxs => c.vr[d] = map2(vb, vb, |b, _| (f64::from(f32::from_bits(b)) * f64::from(1u32 << a)) as i32 as u32),
        vctuxs => c.vr[d] = map2(vb, vb, |b, _| (f64::from(f32::from_bits(b)) * f64::from(1u32 << a)) as u32),
        vcmpequw => c.compare_vector(i, a, b, |a, b| a == b),
        vcmpgtuw => c.compare_vector(i, a, b, |a, b| a > b),
        vcmpgtsw => c.compare_vector(i, a, b, |a, b| a as i32 > b as i32),
        vcmpeqfp => c.compare_vector(i, a, b, |a, b| f32::from_bits(a) == f32::from_bits(b)),
        vcmpgtfp => c.compare_vector(i, a, b, |a, b| f32::from_bits(a) > f32::from_bits(b)),
        vcmpgefp => c.compare_vector(i, a, b, |a, b| f32::from_bits(a) >= f32::from_bits(b)),
        _ => return Err(Stop::Unsupported(op)),
    }
    Ok(Next::Following)
}

/// Memory as the generated code uses it: 4 GB from a base address, unchecked.
pub struct Raw(pub *mut u8);

impl Raw {
    /// # Safety
    /// `base` must be the start of a region where every address the program uses can be read and written.
    pub unsafe fn new(base: *mut u8) -> Self {
        Self(base)
    }
}

impl Machine for Raw {
    fn load<const N: usize>(&mut self, at: u32) -> Result<[u8; N], Stop> {
        // SAFETY: promised to `new`.
        Ok(unsafe { self.0.add(at as usize).cast::<[u8; N]>().read_unaligned() })
    }

    fn store<const N: usize>(&mut self, at: u32, bytes: [u8; N]) -> Result<(), Stop> {
        // SAFETY: promised to `new`.
        unsafe { self.0.add(at as usize).cast::<[u8; N]>().write_unaligned(bytes) };
        Ok(())
    }

    fn swap<const N: usize>(&mut self, at: u32, old: [u8; N], new: [u8; N]) -> Result<bool, Stop> {
        use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
        if !(at as usize).is_multiple_of(N) {
            return Err(Stop::Memory(at));
        }
        let word = |b: [u8; N]| b.iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b));
        let (old, new) = (word(old), word(new));
        // SAFETY: promised to `new`, and aligned.
        unsafe {
            let p = self.0.add(at as usize);
            Ok(if N == 4 {
                AtomicU32::from_ptr(p.cast()).compare_exchange(old as u32, new as u32, SeqCst, SeqCst).is_ok()
            } else {
                AtomicU64::from_ptr(p.cast()).compare_exchange(old, new, SeqCst, SeqCst).is_ok()
            })
        }
    }

    fn time(&mut self) -> u64 {
        time_base()
    }
}

/// The console's clock: 79.8 MHz since this program began.
pub fn time_base() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t = START.get_or_init(std::time::Instant::now).elapsed();
    t.as_secs() * 79_800_000 + u64::from(t.subsec_nanos()) * 798 / 10_000
}

/// `a * b + c`, rounded once. By the processor where it can: the C library that stands in for it on some systems gives
/// the wrong sign to a result too small to show, and other NaNs.
fn fused(a: f64, b: f64, c: f64) -> f64 {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("fma") {
        use std::arch::x86_64::*;
        #[target_feature(enable = "fma")]
        fn by_processor(a: f64, b: f64, c: f64) -> f64 {
            _mm_cvtsd_f64(_mm_fmadd_sd(_mm_set_sd(a), _mm_set_sd(b), _mm_set_sd(c)))
        }
        // SAFETY: the processor has the instruction.
        return unsafe { by_processor(a, b, c) };
    }
    a.mul_add(b, c)
}

/// [`fused`] for singles.
fn fused_single(a: f32, b: f32, c: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("fma") {
        use std::arch::x86_64::*;
        #[target_feature(enable = "fma")]
        fn by_processor(a: f32, b: f32, c: f32) -> f32 {
            _mm_cvtss_f32(_mm_fmadd_ss(_mm_set_ss(a), _mm_set_ss(b), _mm_set_ss(c)))
        }
        // SAFETY: as above.
        return unsafe { by_processor(a, b, c) };
    }
    a.mul_add(b, c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 256 bytes at address 0x1000.
    struct Small([u8; 256]);
    impl Machine for Small {
        fn load<const N: usize>(&mut self, at: u32) -> Result<[u8; N], Stop> {
            let at = at.wrapping_sub(0x1000) as usize;
            self.0.get(at..at + N).and_then(|b| b.try_into().ok()).ok_or(Stop::Memory(at as u32))
        }
        fn store<const N: usize>(&mut self, at: u32, bytes: [u8; N]) -> Result<(), Stop> {
            let at = at.wrapping_sub(0x1000) as usize;
            self.0.get_mut(at..at + N).ok_or(Stop::Memory(at as u32))?.copy_from_slice(&bytes);
            Ok(())
        }
        fn swap<const N: usize>(&mut self, at: u32, old: [u8; N], new: [u8; N]) -> Result<bool, Stop> {
            let same = self.load::<N>(at)? == old;
            if same {
                self.store(at, new)?;
            }
            Ok(same)
        }
        fn time(&mut self) -> u64 {
            7
        }
    }

    fn x(xo: u32, d: u32, a: u32, b: u32) -> u32 {
        31 << 26 | d << 21 | a << 16 | b << 11 | xo << 1
    }

    /// Runs one instruction with r3 and r4 as given; the result is in r5 (or in rA for the logic group: r5 too).
    fn run(raw: u32, r3: u64, r4: u64) -> Cpu {
        let mut c = Cpu::default();
        (c.gpr[3], c.gpr[4]) = (r3, r4);
        assert_eq!(step(&mut c, &mut Small([0; 256]), 0, raw), Ok(Next::Following));
        c
    }

    #[test]
    fn fused_rounds_once_and_keeps_the_sign() {
        let black = std::hint::black_box::<f64>;
        // Too small to show, but negative.
        assert_eq!(fused(black(1e-200), -1e-200, 0.0).to_bits(), (-0.0f64).to_bits());
        assert_eq!(fused_single(black(1e-30) as f32, -1e-30, 0.0).to_bits(), (-0.0f32).to_bits());
        let e = f64::EPSILON;
        assert_eq!(fused(black(1.0 + e), 1.0 - e, -1.0), -e * e);
    }

    #[test]
    fn carries() {
        // addc, then what adde makes of it; subfc carries when it does not borrow.
        let c = run(x(10, 5, 3, 4), u64::MAX, 1);
        assert_eq!((c.gpr[5], c.ca), (0, 1));
        let c = run(x(8, 5, 3, 4), 5, 4); // 4 - 5
        assert_eq!((c.gpr[5], c.ca), (u64::MAX, 0));
        let c = run(x(8, 5, 3, 4), 4, 4);
        assert_eq!((c.gpr[5], c.ca), (0, 1));
        let mut c = Cpu { ca: 1, ..Default::default() };
        c.gpr[3] = u64::MAX;
        step(&mut c, &mut Small([0; 256]), 0, x(202, 5, 3, 0)).unwrap(); // addze
        assert_eq!((c.gpr[5], c.ca), (0, 1));
        // srawi: carry only when ones are lost from a negative number.
        for (v, r, ca) in [(-3i32, -2i64, 1), (-4, -2, 0), (3, 1, 0)] {
            let c = run(x(824, 3, 5, 1), v as u32 as u64, 0);
            assert_eq!((c.gpr[5] as i64, c.ca), (r, ca), "{v}");
        }
        let c = run(x(792, 3, 5, 4), 0x8000_0000, 40); // sraw by more than 31
        assert_eq!((c.gpr[5], c.ca), (u64::MAX, 1));
    }

    #[test]
    fn overflow_and_division() {
        let c = run(x(266 | 512, 5, 3, 4), i64::MAX as u64, 1); // addo
        assert_eq!((c.ov, c.so), (1, 1));
        let c = run(x(40 | 512, 5, 3, 4), 1, i64::MIN as u64); // subfo: MIN - 1
        assert_eq!((c.gpr[5], c.ov), (i64::MAX as u64, 1));
        assert_eq!(run(x(491, 5, 3, 4), (-7i32) as u32 as u64, 2).gpr[5], (-3i32) as u32 as u64);
        assert_eq!(run(x(491, 5, 3, 4), 7, 0).gpr[5], 0);
        assert_eq!(run(x(491, 5, 3, 4), 0x8000_0000, 0xFFFF_FFFF).gpr[5], 0);
        assert_eq!(run(x(75, 5, 3, 4), 0xFFFF_FFFF, 2).gpr[5], u64::MAX); // mulhw: high half of -2
    }

    #[test]
    fn rotates_and_masks() {
        assert_eq!(mask(0, 63), u64::MAX);
        assert_eq!(mask(32, 63), 0xFFFF_FFFF);
        assert_eq!(mask(60, 3), 0xF000_0000_0000_000F);
        // rlwinm r5,r3,8,24,31 takes the highest byte.
        let rlw = |sh: u32, mb: u32, me: u32| 21 << 26 | 3 << 21 | 5 << 16 | sh << 11 | mb << 6 | me << 1;
        assert_eq!(run(rlw(8, 24, 31), 0xAB00_0000, 0).gpr[5], 0xAB);
        // A mask that wraps around also keeps the copy in the high half.
        assert_eq!(run(rlw(0, 31, 0), 0x8000_0001, 0).gpr[5], 0x8000_0001_8000_0001);
        // rldicl r5,r3,0,32 clears the high half.
        assert_eq!(run(30 << 26 | 3 << 21 | 5 << 16 | 0x20, u64::MAX, 0).gpr[5], 0xFFFF_FFFF);
        assert_eq!(run(x(24, 3, 5, 4), 1, 32).gpr[5], 0); // slw by 32
        assert_eq!(run(x(27, 3, 5, 4), 1, 64).gpr[5], 0); // sld by 64
    }

    #[test]
    fn comparisons_and_branches() {
        let c = run(x(0, 1 << 2, 3, 4), 0xFFFF_FFFF, 1); // cmpw cr1,r3,r4: -1 < 1
        assert_eq!(c.cr[4..8], [1, 0, 0, 0]);
        let c = run(x(32, 1 << 2, 3, 4), 0xFFFF_FFFF, 1); // cmplw
        assert_eq!(c.cr[4..8], [0, 1, 0, 0]);
        let mut c = Cpu { ctr: 2, lr: 0x40, ..Default::default() };
        let mut m = Small([0; 256]);
        let bdnz = 0x4200_FFFC; // bdnz -4
        assert_eq!(step(&mut c, &mut m, 0x100, bdnz), Ok(Next::Jump(0xFC)));
        assert_eq!(step(&mut c, &mut m, 0x100, bdnz), Ok(Next::Following));
        assert_eq!(step(&mut c, &mut m, 0x100, 0x4E80_0020), Ok(Next::Jump(0x40)));
        assert_eq!(step(&mut c, &mut m, 0x100, 0x4800_0101), Ok(Next::Call(0x200)));
        assert_eq!(c.lr, 0x104);
        let mut c = Cpu::default();
        (c.fpr[1], c.fpr[2]) = (f64::NAN, 1.0);
        step(&mut c, &mut m, 0, 63 << 26 | 1 << 16 | 2 << 11).unwrap(); // fcmpu cr0,f1,f2
        assert_eq!(c.cr[..4], [0, 0, 0, 1]);
    }

    #[test]
    fn memory_is_big_endian() {
        let mut m = Small([0; 256]);
        let mut c = Cpu::default();
        (c.gpr[3], c.gpr[4], c.gpr[6]) = (0x1122_3344, 0x1000, 0x20);
        step(&mut c, &mut m, 0, 36 << 26 | 3 << 21 | 4 << 16 | 8).unwrap(); // stw r3,8(r4)
        assert_eq!(m.0[8..12], [0x11, 0x22, 0x33, 0x44]);
        step(&mut c, &mut m, 0, 42 << 26 | 5 << 21 | 4 << 16 | 10).unwrap(); // lha r5,10(r4)
        assert_eq!(c.gpr[5], 0x3344);
        step(&mut c, &mut m, 0, 37 << 26 | 3 << 21 | 4 << 16 | 0x10).unwrap(); // stwu r3,16(r4)
        assert_eq!(c.gpr[4], 0x1010);
        // rA = 0 means zero, not r0.
        c.gpr[0] = 0x1000;
        assert_eq!(step(&mut c, &mut m, 0, 32 << 26 | 5 << 21), Err(Stop::Memory(0u32.wrapping_sub(0x1000))));
        // dcbz clears the whole line of 128 bytes.
        m.0.fill(9);
        c.gpr[4] = 0x1085;
        step(&mut c, &mut m, 0, x(1014, 0, 0, 4)).unwrap();
        assert!(m.0[128..].iter().all(|&b| b == 0) && m.0[..128].iter().all(|&b| b == 9));
    }

    #[test]
    fn reservations() {
        let mut m = Small([0; 256]);
        let mut c = Cpu::default();
        (c.gpr[3], c.gpr[4]) = (5, 0x1000);
        let (lwarx, stwcx) = (x(20, 6, 0, 4), x(150, 3, 0, 4) | 1);
        step(&mut c, &mut m, 0, stwcx).unwrap();
        assert_eq!((c.cr[EQ], m.0[3]), (0, 0)); // nothing reserved
        step(&mut c, &mut m, 0, lwarx).unwrap();
        step(&mut c, &mut m, 0, stwcx).unwrap();
        assert_eq!((c.cr[EQ], m.0[3]), (1, 5));
        step(&mut c, &mut m, 0, lwarx).unwrap();
        m.0[3] = 6; // somebody else was faster
        step(&mut c, &mut m, 0, stwcx).unwrap();
        assert_eq!((c.cr[EQ], m.0[3]), (0, 6));
    }

    #[test]
    fn floats() {
        let mut m = Small([0; 256]);
        let mut one = |xo: u32, f: [f64; 3]| {
            let mut c = Cpu::default();
            c.fpr[1..4].copy_from_slice(&f);
            step(&mut c, &mut m, 0, 63 << 26 | 4 << 21 | 1 << 16 | 2 << 11 | 3 << 6 | xo << 1).unwrap();
            c.fpr[4]
        };
        assert_eq!(one(29, [2.0, 1.0, 3.0]), 7.0); // fmadd: f1*f3+f2
        assert_eq!(one(30, [2.0, 1.0, 3.0]), -5.0); // fnmsub: -(f1*f3-f2)
        assert_eq!(one(23, [-0.0, 1.0, 3.0]), 3.0); // fsel: -0 counts as not negative
        assert_eq!(one(23, [f64::NAN, 1.0, 3.0]), 1.0);
        let mut to_int = |v: f64, xo: u32| {
            let mut c = Cpu::default();
            c.fpr[2] = v;
            step(&mut c, &mut m, 0, 63 << 26 | 4 << 21 | 2 << 11 | xo << 1).unwrap();
            c.fpr[4].to_bits() as u32 as i32
        };
        for (v, r) in [(1.9, 1), (-1.9, -1), (3e9, i32::MAX), (-3e9, i32::MIN), (f64::NAN, i32::MIN)] {
            assert_eq!(to_int(v, 15), r, "{v}");
        }
        assert_eq!((to_int(2.5, 14), to_int(3.5, 14)), (2, 4));
    }

    #[test]
    fn vectors() {
        let mut m = Small(std::array::from_fn(|i| i as u8));
        let v = |xo: u32, d: u32, a: u32, b: u32| 4 << 26 | d << 21 | a << 16 | b << 11 | xo;
        let mut c = Cpu::default();
        c.gpr[4] = 0x1013;
        step(&mut c, &mut m, 0, x(103, 1, 0, 4)).unwrap(); // lvx ignores the low bits
        assert_eq!(c.vr[1], 0x1011_1213_1415_1617_1819_1A1B_1C1D_1E1F);
        step(&mut c, &mut m, 0, x(6, 2, 0, 4)).unwrap(); // lvsl
        assert_eq!(c.vr[2], 0x0304_0506_0708_090A_0B0C_0D0E_0F10_1112);
        c.vr[3] = u128::MAX;
        step(&mut c, &mut m, 0, v(43 | 2 << 6, 4, 1, 3)).unwrap(); // vperm v4,v1,v3,v2
        assert_eq!(c.vr[4], 0x1314_1516_1718_191A_1B1C_1D1E_1FFF_FFFF);
        step(&mut c, &mut m, 0, v(44 | 4 << 6, 5, 1, 3)).unwrap(); // vsldoi by 4
        assert_eq!(c.vr[5], 0x1415_1617_1819_1A1B_1C1D_1E1F_FFFF_FFFF);
        step(&mut c, &mut m, 0, v(908, 6, 0x1F, 0)).unwrap(); // vspltisw -1
        assert_eq!(c.vr[6], u128::MAX);
        step(&mut c, &mut m, 0, v(652, 7, 1, 1)).unwrap(); // vspltw v7,v1,1
        assert_eq!(c.vr[7], 0x1415_1617_1415_1617_1415_1617_1415_1617);
        step(&mut c, &mut m, 0, v(134 | 0x400, 8, 1, 1)).unwrap(); // vcmpequw.
        assert_eq!((c.vr[8], &c.cr[24..28]), (u128::MAX, &[1u8, 0, 0, 0][..]));
        c.vr[9] = from_words([(-1.5f32).to_bits(), 3e9f32.to_bits(), f32::NAN.to_bits(), 2.0f32.to_bits()]);
        step(&mut c, &mut m, 0, v(970, 10, 1, 9)).unwrap(); // vctsxs, scaled by 2
        assert_eq!(words(c.vr[10]), [-3i32 as u32, 0x7FFF_FFFF, 0, 4]);
        c.vr[11] = 0x0001_FFFE_0003_0004_0005_0006_0007_0008;
        step(&mut c, &mut m, 0, v(328, 12, 11, 11)).unwrap(); // vmulosh
        assert_eq!(words(c.vr[12]), [4, 16, 36, 64]);
    }
}
