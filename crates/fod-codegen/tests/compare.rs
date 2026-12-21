//! Runs the same instructions through the interpreter and through generated code, from the same random state, and
//! compares every register and the memory.

use fod_codegen::program::{Part, compile};
use fod_codegen::run::{Loaded, Memory};
use fod_codegen::{Host, program::Options};
use fod_container::image::Image;
use fod_container::self_file::Section;
use fod_ppu::analyze::{Analysis, Function, Source};
use fod_ppu::cpu::Cpu;
use fod_ppu::insn::{Insn, Op, decode};
use fod_ppu::interp::{Next, Raw, Stop, step};
use std::collections::{BTreeMap, BTreeSet};

const CODE: u32 = 0x1_0000;
const BLR: u32 = 0x4E80_0020;
/// The memory instructions work on.
const DATA: u32 = 0x0200_0000;
const DATA_SIZE: usize = 0x1000;
const MIDDLE: u32 = DATA + 0x800;

/// SplitMix64: the same numbers on every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ z >> 31
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    /// Often an edge.
    fn whole(&mut self) -> u64 {
        const EDGES: [u64; 12] = [
            0,
            1,
            2,
            u64::MAX,
            i64::MIN as u64,
            i64::MAX as u64,
            0x7FFF_FFFF,
            0x8000_0000,
            0xFFFF_FFFF,
            0xFFFF_FFFF_8000_0000,
            32,
            64,
        ];
        match self.below(4) {
            0 => EDGES[self.below(EDGES.len())],
            1 => self.next() & 0x7F,
            2 => self.next() >> self.below(64),
            _ => self.next(),
        }
    }
    fn float(&mut self) -> f64 {
        const EDGES: [f64; 14] = [
            0.0,
            -0.0,
            1.0,
            -1.5,
            2.5,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            3e9,
            -3e9,
            1e19,
            -1e19,
            1e-310,
            3.4e38,
        ];
        match self.below(4) {
            0 => EDGES[self.below(EDGES.len())],
            1 => f64::from((self.next() as i32 as f32) / 1024.0),
            2 => (self.next() as i64 as f64) / 65536.0,
            _ => f64::from_bits(self.next()),
        }
    }
    fn vector(&mut self) -> u128 {
        (0..4).fold(0, |v, _| {
            let lane = if self.below(2) == 0 { (self.float() as f32).to_bits() } else { self.whole() as u32 };
            v << 32 | u128::from(lane)
        })
    }
    fn state(&mut self) -> Cpu {
        let mut c = Cpu {
            gpr: std::array::from_fn(|_| self.whole()),
            fpr: std::array::from_fn(|_| self.float()),
            vr: std::array::from_fn(|_| self.vector()),
            cr: std::array::from_fn(|_| self.next() as u8 & 1),
            ..Default::default()
        };
        (c.lr, c.ctr) = (self.whole(), self.whole());
        (c.ca, c.ov, c.so) = (self.next() as u8 & 1, self.next() as u8 & 1, self.next() as u8 & 1);
        (c.fpscr, c.vrsave) = (self.next() as u32, self.next() as u32);
        c
    }
}

/// Instructions that touch memory need registers that point into it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Plain,
    /// Base register and displacement.
    Displacement,
    /// Sum of two registers.
    Sum,
}

fn shape(raw: u32) -> Shape {
    let op = decode(raw).unwrap().name();
    let cache = ["dcbt", "dcbtst", "dcbst", "dcbf", "icbi"].contains(&op);
    match raw >> 26 {
        32..=62 if raw >> 26 != 59 => Shape::Displacement,
        31 if op.starts_with(['l', 's']) || op == "dcbz" => {
            let shifts = ["slw", "srw", "sld", "srd", "sraw", "srad", "srawi", "sradi", "subf", "sync"];
            let arithmetic = shifts.contains(&op) || op.starts_with("subf");
            if arithmetic || cache { Shape::Plain } else { Shape::Sum }
        }
        _ => Shape::Plain,
    }
}

/// A random instruction of a kind, given the bits that say which it is.
fn encode(r: &mut Random, primary: u32, low: u32) -> u32 {
    let raw = primary << 26 | (r.next() as u32 & 0x03FF_F800) | low;
    match shape(raw) {
        Shape::Displacement => {
            // Base registers 1 to 31, small displacements, the low bits as they are: some belong to the opcode.
            let a = 1 + r.below(31) as u32;
            let d = (r.below(1024) as i32 - 512) as u32 & 0xFFFC | low & 3;
            raw & 0xFFE0_0000 | a << 16 | d
        }
        _ => raw,
    }
}

/// Every way to write each instruction, as (primary opcode, low 11 bits).
fn forms() -> BTreeMap<Op, Vec<(u32, u32)>> {
    let mut out: BTreeMap<Op, Vec<(u32, u32)>> = BTreeMap::new();
    for primary in 0..64u32 {
        for low in 0..0x800 {
            if let Some(op) = decode(primary << 26 | low) {
                out.entry(op).or_default().push((primary, low));
            }
        }
    }
    out
}

/// Points the registers an instruction takes its address from into the test memory.
fn aim(r: &mut Random, c: &mut Cpu, raw: u32) {
    let i = Insn(raw);
    match shape(raw) {
        Shape::Plain => {}
        Shape::Displacement => c.gpr[i.ra()] = u64::from(MIDDLE) + r.below(64) as u64,
        Shape::Sum => {
            let near = r.below(256) as u64;
            if i.ra() == 0 {
                c.gpr[i.rb()] = u64::from(MIDDLE) + near;
            } else if i.ra() == i.rb() {
                c.gpr[i.ra()] = u64::from(MIDDLE) / 2 + near;
            } else {
                // High halves that cancel out or not: only the low half of the sum counts.
                c.gpr[i.ra()] = u64::from(MIDDLE).wrapping_add(r.next() << 32);
                c.gpr[i.rb()] = near.wrapping_sub(128);
            }
        }
    }
}

struct Bench {
    memory: Memory,
    loaded: Loaded,
    functions: Vec<Vec<u32>>,
}

unsafe extern "C" fn interpret(cpu: *mut Cpu, raw: u32, at: u32) {
    // SAFETY: the generated code passes the register block it was given, whose memory is the test's.
    let result = unsafe {
        let mut memory = Raw::new((*cpu).memory);
        step(&mut *cpu, &mut memory, at, raw)
    };
    assert_eq!(result, Ok(Next::Following), "{raw:08x}");
}
unsafe extern "C" fn nothing(_: *mut Cpu) {
    unreachable!("the test code calls nothing");
}
unsafe extern "C" fn no_import(_: *mut Cpu, _: u32) {
    unreachable!("the test code imports nothing");
}

fn image(code: Vec<u32>) -> Image {
    let size = code.len() as u32 * 4;
    Image {
        name: "test".into(),
        base: CODE,
        memory: code.iter().flat_map(|w| w.to_be_bytes()).collect(),
        entry: 0,
        toc: 0,
        sections: vec![Section { kind: 1, flags: 6, addr: CODE, size }],
        imports: Vec::new(),
        exports: Vec::new(),
        pointers: Vec::new(),
        tls: None,
    }
}

impl Bench {
    /// Each list of instructions becomes a function of its own.
    fn new(functions: Vec<Vec<u32>>) -> Self {
        let mut code = Vec::new();
        let mut analysis = Analysis::default();
        for f in &functions {
            let start = CODE + code.len() as u32 * 4;
            code.extend(f);
            code.push(BLR);
            let end = CODE + code.len() as u32 * 4;
            let function = Function {
                start,
                source: Source::Call,
                blocks: vec![(start, end)],
                tables: BTreeMap::new(),
                import: None,
                leaves_to: BTreeSet::new(),
            };
            analysis.functions.insert(start, function);
        }
        let image = image(code);
        let parts = [Part { image: &image, analysis: &analysis }];
        let program = compile(&parts, &Options { exact: true }, &|_, _| {}).unwrap();
        if functions.len() < 100 {
            assert_eq!(program, compile(&parts, &Options { exact: true }, &|_, _| {}).unwrap(), "not the same twice");
        }
        let memory = Memory::new().unwrap();
        memory.open(DATA, DATA_SIZE as u32).unwrap();
        Self { memory, loaded: Loaded::new(&program).unwrap(), functions }
    }

    fn data(&mut self) -> &mut [u8] {
        // SAFETY: opened in `new`, and only used from here between runs.
        unsafe { std::slice::from_raw_parts_mut(self.memory.start().add(DATA as usize), DATA_SIZE) }
    }

    /// Runs one function in the interpreter. With `flip`, every NaN an instruction works out gets the other sign.
    fn interpret(&mut self, number: usize, at: u32, c: &mut Cpu, before: &[u8], flip: bool) -> Result<Vec<u8>, String> {
        self.data().copy_from_slice(before);
        // SAFETY: the test memory is open, and the instructions were aimed at it.
        let mut raw = unsafe { Raw::new(self.memory.start()) };
        for (n, &w) in self.functions[number].iter().enumerate() {
            match step(c, &mut raw, at + n as u32 * 4, w) {
                Ok(Next::Following) => {}
                other => return Err(format!("the interpreter gave {other:?}")),
            }
            if flip {
                flip_nan(c, w);
            }
        }
        Ok(self.data().to_vec())
    }

    /// Runs one function both ways and gives the first difference. `Ok(false)`: they differ, but in something that
    /// depends on the sign of a NaN, which is open.
    fn compare(&mut self, number: usize, start: &Cpu, before: &[u8]) -> Result<bool, String> {
        let host = Host {
            functions: self.loaded.table(),
            interpret,
            system_call: nothing,
            import: no_import,
            unknown: nothing,
        };
        let at = CODE + self.functions[..number].iter().map(|f| f.len() as u32 + 1).sum::<u32>() * 4;
        let mut start = start.clone();
        start.memory = self.memory.start();
        start.host = std::ptr::from_ref(&host).cast();
        start.ctr = at.into(); // as `Loaded::call` leaves it
        let mut a = start.clone();
        let after = self.interpret(number, at, &mut a, before, false)?;
        self.data().copy_from_slice(before);
        let mut b = start.clone();
        // SAFETY: as above, and `host` has this program's table.
        unsafe { self.loaded.call(&mut b, at) };
        let native = self.data().to_vec();
        let Some(found) = difference(&a, &b).or_else(|| memory_difference(&after, &native)) else { return Ok(true) };
        let mut flipped = start;
        let other = self.interpret(number, at, &mut flipped, before, true)?;
        let open = difference(&a, &flipped).is_some() || memory_difference(&after, &other).is_some();
        if open { Ok(false) } else { Err(found) }
    }
}

/// Turns the sign of the NaNs an arithmetic instruction just gave. Not of moves and loads: those are exact.
fn flip_nan(c: &mut Cpu, raw: u32) {
    use Op::*;
    let Some(op) = decode(raw) else { return };
    let to = (raw >> 21 & 31) as usize;
    let double = matches!(op, fadd | fsub | fmul | fdiv | fsqrt | fmadd | fmsub | fnmadd | fnmsub | frsp | frsqrte);
    if (raw >> 26 == 59 || double) && c.fpr[to].is_nan() {
        c.fpr[to] = f64::from_bits(c.fpr[to].to_bits() ^ 1 << 63);
    }
    let name = op.name();
    if raw >> 26 == 4 && name.ends_with("fp") && !name.starts_with("vcmp") {
        for lane in 0..4 {
            if f32::from_bits((c.vr[to] >> (lane * 32)) as u32).is_nan() {
                c.vr[to] ^= 1 << (lane * 32 + 31);
            }
        }
    }
}

fn memory_difference(a: &[u8], b: &[u8]) -> Option<String> {
    // The sign of a NaN is as open in memory as it is in a register.
    let nan = |n: usize| a[n] ^ b[n] == 0x80 && a[n] & 0x7F == 0x7F && a.get(n + 1).is_some_and(|x| x & 0x80 != 0);
    let n = (0..a.len()).find(|&n| a[n] != b[n] && !nan(n))?;
    Some(format!("memory at {n:#x}: {:02x} is {:02x}", a[n], b[n]))
}

/// Which NaN comes out is not defined closely enough to compare.
fn same_float(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan()
}

fn same_vector(a: u128, b: u128) -> bool {
    (0..4).all(|n| {
        let (a, b) = ((a >> (n * 32)) as u32, (b >> (n * 32)) as u32);
        a == b || f32::from_bits(a).is_nan() && f32::from_bits(b).is_nan()
    })
}

fn difference(a: &Cpu, b: &Cpu) -> Option<String> {
    let mut out = Vec::new();
    for n in 0..32 {
        if a.gpr[n] != b.gpr[n] {
            out.push(format!("r{n}: {:#x} is {:#x}", a.gpr[n], b.gpr[n]));
        }
        if !same_float(a.fpr[n], b.fpr[n]) {
            out.push(format!("f{n}: {:e} is {:e}", a.fpr[n], b.fpr[n]));
        }
        if !same_vector(a.vr[n], b.vr[n]) {
            out.push(format!("v{n}: {:032x} is {:032x}", a.vr[n], b.vr[n]));
        }
    }
    if a.cr != b.cr {
        out.push(format!("cr: {:08x} is {:08x}", a.cr_word(), b.cr_word()));
    }
    let rest = |c: &Cpu| (c.lr, c.ctr, c.xer(), c.fpscr, c.vrsave);
    if rest(a) != rest(b) {
        out.push(format!("lr, ctr, xer, fpscr, vrsave: {:x?} is {:x?}", rest(a), rest(b)));
    }
    (!out.is_empty()).then(|| out.join("; "))
}

/// Not compared here: what ends or leaves a function, or needs others.
fn left_out(op: Op) -> bool {
    use Op::*;
    matches!(op, b_ | bc | bclr | bcctr | sc | tw | twi | td | tdi | mftb | lwarx | ldarx | stwcx | stdcx)
}

/// Whether the interpreter can run it at all.
fn supported(raw: u32) -> bool {
    if matches!(decode(raw), Some(Op::mfspr | Op::mtspr)) {
        return [1, 8, 9, 256].contains(&Insn(raw).spr());
    }
    let mut c = Cpu::default();
    let mut nowhere = Nowhere;
    !matches!(step(&mut c, &mut nowhere, 0, raw), Err(Stop::Unsupported(_)))
}

/// Memory that has nothing.
struct Nowhere;

impl fod_ppu::interp::Machine for Nowhere {
    fn load<const N: usize>(&mut self, at: u32) -> Result<[u8; N], Stop> {
        Err(Stop::Memory(at))
    }
    fn store<const N: usize>(&mut self, at: u32, _: [u8; N]) -> Result<(), Stop> {
        Err(Stop::Memory(at))
    }
    fn swap<const N: usize>(&mut self, at: u32, _: [u8; N], _: [u8; N]) -> Result<bool, Stop> {
        Err(Stop::Memory(at))
    }
    fn time(&mut self) -> u64 {
        0
    }
}

/// The special registers we have, in the place of a random number.
fn special(r: &mut Random, raw: u32) -> u32 {
    if !matches!(decode(raw), Some(Op::mfspr | Op::mtspr)) {
        return raw;
    }
    let spr = [1u32, 8, 9, 256][r.below(4)];
    raw & !0x001F_F800 | (spr & 31) << 16 | (spr >> 5) << 11
}

#[test]
fn every_instruction() {
    let mut r = Random(1);
    let (mut functions, mut left, mut ops) = (Vec::new(), Vec::new(), 0);
    for (op, forms) in forms() {
        if left_out(op) {
            continue;
        }
        let words: Vec<u32> = (0..40)
            .map(|_| {
                let (primary, low) = forms[r.below(forms.len())];
                let raw = encode(&mut r, primary, low);
                special(&mut r, raw)
            })
            .filter(|&raw| decode(raw) == Some(op) && supported(raw))
            .collect();
        if words.is_empty() {
            left.push(op.name());
        } else {
            ops += 1;
        }
        functions.extend(words.into_iter().map(|w| vec![w]));
    }
    let mut bench = Bench::new(functions);
    let mut wrong: BTreeMap<&str, (usize, String)> = BTreeMap::new();
    let mut runs = 0;
    for n in 0..bench.functions.len() {
        let raw = bench.functions[n][0];
        for _ in 0..24 {
            let mut state = r.state();
            aim(&mut r, &mut state, raw);
            let before: Vec<u8> = (0..DATA_SIZE / 8).flat_map(|_| r.whole().to_be_bytes()).collect();
            runs += 1;
            if let Err(e) = bench.compare(n, &state, &before) {
                let w = wrong.entry(decode(raw).unwrap().name()).or_insert((0, format!("{raw:08x} {e}")));
                w.0 += 1;
            }
        }
    }
    println!("{ops} instructions, {runs} runs; not in the interpreter: {}", left.join(" "));
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(ops > 200);
}

#[test]
fn random_sequences() {
    // Values kept in registers, singles known as such, flags: what one instruction alone does not show.
    let mut r = Random(2);
    let forms: Vec<(Op, Vec<(u32, u32)>)> = forms().into_iter().filter(|(op, _)| !left_out(*op)).collect();
    // The floating instructions are what the generator treats specially, so half of all are.
    let floating: Vec<usize> =
        (0..forms.len()).filter(|&n| matches!(forms[n].1[0].0, 48 | 50 | 52 | 54 | 59 | 63)).collect();
    let mut functions = Vec::new();
    while functions.len() < 4000 {
        let mut f = Vec::new();
        while f.len() < 14 {
            let n = if r.below(2) == 0 { floating[r.below(floating.len())] } else { r.below(forms.len()) };
            let (primary, low) = forms[n].1[r.below(forms[n].1.len())];
            let raw = encode(&mut r, primary, low);
            let raw = special(&mut r, raw);
            // Few registers, so that one instruction's result is another's input; not where those bits say what it is.
            let fewer = |raw: u32, bits: u32| if decode(raw & !bits) == decode(raw) { raw & !bits } else { raw };
            let mut raw = fewer(raw, 0x18 << 21);
            if primary < 32 || primary >= 59 && primary != 62 {
                raw = fewer(fewer(raw, 0x18 << 16), 0x18 << 11);
            }
            if primary >= 59 || primary == 4 {
                raw = fewer(raw, 0x18 << 6);
            }
            // r20 to r31 are only ever addresses: nothing writes them.
            match shape(raw) {
                Shape::Displacement => raw = raw & !(31 << 16) | (20 + r.below(6) as u32) << 16,
                Shape::Sum => raw = raw & !(31 << 16 | 31 << 11) | (20 + r.below(6) as u32) << 16 | 26 << 11,
                Shape::Plain => {}
            }
            let op = decode(raw);
            let many = matches!(op, Some(Op::lmw | Op::stmw));
            let updates = op.is_some_and(|o| o.name().ends_with('u') || o.name().ends_with("ux"));
            if op.is_some_and(|o| !left_out(o)) && !many && !updates && supported(raw) {
                f.push(raw);
            }
        }
        functions.push(f);
    }
    let mut bench = Bench::new(functions);
    let mut wrong = Vec::new();
    let (mut runs, mut open) = (0, 0);
    for n in 0..bench.functions.len() {
        for _ in 0..8 {
            let mut state = r.state();
            for a in 20..26 {
                state.gpr[a] = u64::from(MIDDLE) + r.below(64) as u64;
            }
            state.gpr[26] = r.below(256) as u64;
            let before: Vec<u8> = (0..DATA_SIZE / 8).flat_map(|_| r.whole().to_be_bytes()).collect();
            runs += 1;
            match bench.compare(n, &state, &before) {
                Ok(true) => {}
                Ok(false) => open += 1,
                Err(e) => {
                    let text: Vec<_> =
                        bench.functions[n].iter().map(|&w| format!("{w:08x} {}", decode(w).unwrap().name())).collect();
                    wrong.push(format!("{}\n  {e}", text.join(", ")));
                    break;
                }
            }
        }
    }
    println!("{runs} runs, {open} of them differ by the sign of a NaN");
    assert!(open * 200 < runs, "{open} of {runs} runs show the sign of a NaN: too many to say much");
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        bench.functions.len(),
        wrong[..wrong.len().min(4)].join("\n")
    );
}

#[test]
fn a_difference_is_seen() {
    // Compiled as one thing, interpreted as another.
    let pairs = [
        (0x7C64_2A14u32, 0x7C64_2850u32), // add r3,r4,r5 and subf r3,r4,r5
        (0x7C04_2800, 0x7C04_2840),       // cmpw and cmplw
        (0x9064_0000, 0x9864_0000),       // stw and stb r3,0(r4)
        (0xEC22_182A, 0xFC22_182A),       // fadds and fadd f1,f2,f3
        (0x1022_1C84, 0x1022_1CC4),       // vor and vxor v1,v2,v3
    ];
    let mut bench = Bench::new(pairs.iter().map(|p| vec![p.0]).collect());
    let mut r = Random(3);
    let mut state = r.state();
    (state.gpr[4], state.gpr[5], state.gpr[3]) = (0xFFFF_FFFF, 1, 0x1234_5678);
    (state.fpr[2], state.fpr[3]) = (1.0, 1e-9);
    (state.vr[2], state.vr[3]) = (1, 3);
    for (n, pair) in pairs.into_iter().enumerate() {
        if n == 2 {
            state.gpr[4] = MIDDLE.into();
        }
        let before = [0; DATA_SIZE];
        assert_eq!(bench.compare(n, &state, &before), Ok(true), "{n}");
        bench.functions[n][0] = pair.1;
        assert!(bench.compare(n, &state, &before).is_err(), "{n}");
    }
}
