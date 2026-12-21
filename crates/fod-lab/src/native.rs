//! The generated code of the real game: how long it takes to make, whether it does what the interpreter does, and how
//! fast it is.

use crate::Any;
use fod_codegen::program::{Options, Part, Program};
use fod_codegen::run::{Loaded, Memory};
use fod_codegen::{Host, program};
use fod_container::image::Image;
use fod_ppu::analyze::{Analysis, analyze};
use fod_ppu::cpu::Cpu;
use fod_ppu::insn::{Op, decode};
use fod_ppu::interp::{Machine, Next, Raw, Stop, step};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Instant;

/// Where a return ends a run: no code is there.
const END: u32 = 0xFFFF_0000;
const STACK: u32 = 0x3000_0000;
const HEAP: u32 = 0x3100_0000;
const ROOM: u32 = 0x10_0000;

pub fn compile(images: &[Image]) -> Any<(Vec<Analysis>, Program)> {
    build(images, false)
}

fn build(images: &[Image], exact: bool) -> Any<(Vec<Analysis>, Program)> {
    let analyses: Vec<_> = images.iter().map(analyze).collect();
    let parts: Vec<_> = images.iter().zip(&analyses).map(|(image, analysis)| Part { image, analysis }).collect();
    let t = Instant::now();
    let p = program::compile(&parts, &Options { exact }, &|_, _| {})?;
    println!("{} functions, {} KB of native code in {:.1?}", p.functions.len(), p.code.len() >> 10, t.elapsed());
    let mut left: BTreeMap<_, usize> = BTreeMap::new();
    for (image, a) in images.iter().zip(&analyses) {
        for b in a.functions.values().flat_map(|f| &f.blocks) {
            for at in (b.0..b.1).step_by(4) {
                let raw = image.u32(at)?;
                if let Err(Stop::Unsupported(op)) = step(&mut Cpu::default(), &mut Nowhere, at, raw) {
                    *left.entry(op).or_default() += 1;
                }
            }
        }
    }
    println!("used and in neither the interpreter nor the generator: {left:?}");
    Ok((analyses, p))
}

struct Nowhere;
impl Machine for Nowhere {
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

/// The program's memory as the interpreter may use it: only what is open, every change noted so it can be undone.
struct Watched<'a> {
    raw: Raw,
    open: &'a [(u32, u32)],
    changed: HashMap<u32, u8>,
    /// Words of translated code, and those of them the program read as data.
    code: &'a HashSet<u32>,
    code_read: BTreeSet<u32>,
}

impl Watched<'_> {
    fn check(&self, at: u32, n: usize) -> Result<(), Stop> {
        let end = at.checked_add(n as u32).ok_or(Stop::Memory(at))?;
        if self.open.iter().any(|o| at >= o.0 && end <= o.1) { Ok(()) } else { Err(Stop::Memory(at)) }
    }
}

impl Machine for Watched<'_> {
    fn load<const N: usize>(&mut self, at: u32) -> Result<[u8; N], Stop> {
        self.check(at, N)?;
        self.code_read.extend((at & !3..at + N as u32).step_by(4).filter(|w| self.code.contains(w)));
        self.raw.load(at)
    }
    fn store<const N: usize>(&mut self, at: u32, bytes: [u8; N]) -> Result<(), Stop> {
        self.check(at, N)?;
        let old: [u8; N] = self.raw.load(at)?;
        for (n, b) in old.into_iter().enumerate() {
            self.changed.entry(at + n as u32).or_insert(b);
        }
        self.raw.store(at, bytes)
    }
    fn swap<const N: usize>(&mut self, at: u32, old: [u8; N], new: [u8; N]) -> Result<bool, Stop> {
        if !(at as usize).is_multiple_of(N) {
            return Err(Stop::Memory(at));
        }
        let same = self.load::<N>(at)? == old;
        if same {
            self.store(at, new)?;
        }
        Ok(same)
    }
    fn time(&mut self) -> u64 {
        0
    }
}

unsafe extern "C" fn interpret(cpu: *mut Cpu, raw: u32, at: u32) {
    // SAFETY: the generated code passes the register block it was given.
    let r = unsafe { step(&mut *cpu, &mut Raw::new((*cpu).memory), at, raw) };
    if r != Ok(Next::Following) {
        eprintln!("{raw:08x} at {at:#x}: {r:?}");
        std::process::abort();
    }
}
/// The console's own functions all do the same here, whoever calls: they give 0.
unsafe extern "C" fn system_call(cpu: *mut Cpu) {
    // SAFETY: as above.
    unsafe { (*cpu).gpr[3] = 0 };
}
unsafe extern "C" fn import(cpu: *mut Cpu, _: u32) {
    // SAFETY: as above.
    unsafe { (*cpu).gpr[3] = 0 };
}
unsafe extern "C" fn unknown(cpu: *mut Cpu) {
    // SAFETY: as above.
    eprintln!("a call to {:#x}, where no function is", unsafe { (*cpu).ctr });
    std::process::abort();
}

struct Bench<'a> {
    images: &'a [Image],
    analyses: Vec<Analysis>,
    memory: Memory,
    loaded: Loaded,
    open: Vec<(u32, u32)>,
    imports: HashMap<u32, ()>,
    code: HashSet<u32>,
}

impl<'a> Bench<'a> {
    fn new(images: &'a [Image], exact: bool) -> Any<Self> {
        let (analyses, p) = build(images, exact)?;
        let memory = Memory::new()?;
        let mut open = vec![(STACK, STACK + ROOM), (HEAP, HEAP + ROOM)];
        for i in images {
            open.push((i.base, i.end()));
        }
        for &(from, to) in &open {
            memory.open(from, to - from)?;
        }
        for i in images {
            // SAFETY: just opened, and long enough.
            unsafe { memory.start().add(i.base as usize).copy_from(i.memory.as_ptr(), i.memory.len()) };
        }
        let imports = analyses.iter().flat_map(|a| a.functions.values()).filter(|f| f.import.is_some());
        let imports = imports.map(|f| (f.start, ())).collect();
        let blocks = analyses.iter().flat_map(|a| a.functions.values()).flat_map(|f| &f.blocks);
        let code = blocks.flat_map(|b| (b.0..b.1).step_by(4)).collect();
        Ok(Self { images, code, loaded: Loaded::new(&p)?, analyses, memory, open, imports })
    }

    /// Runs a function in the interpreter, following its calls. Gives the instructions run and what memory was before.
    /// With `lost`, the flags a call may destroy get this value whenever another function begins or goes on.
    fn interpret(
        &self,
        c: &mut Cpu,
        start: u32,
        limit: u64,
        lost: Option<u8>,
    ) -> (Result<u64, Stop>, HashMap<u32, u8>) {
        let lose = |c: &mut Cpu| {
            if let Some(v) = lost {
                (0..8).chain(20..32).for_each(|n| c.cr[n] = v);
                c.ca = v;
            }
        };
        // SAFETY: `Watched` keeps to what is open.
        let raw = unsafe { Raw::new(self.memory.start()) };
        let mut m =
            Watched { raw, open: &self.open, changed: HashMap::new(), code: &self.code, code_read: BTreeSet::new() };
        let (mut at, mut n) = (start, 0);
        c.lr = END.into();
        let result = loop {
            if at == END {
                break Ok(n);
            }
            if n == limit {
                break Err(Stop::Trap);
            }
            if self.imports.contains_key(&at) {
                if let Err(e) = m.store((c.gpr[1] as u32).wrapping_add(40), c.gpr[2].to_be_bytes()) {
                    break Err(e);
                }
                (c.gpr[3], at) = (0, c.lr as u32);
                lose(c);
                continue;
            }
            let Some(image) = self.images.iter().find(|i| i.is_code(at)) else { break Err(Stop::Memory(at)) };
            let Ok(raw) = image.u32(at) else { break Err(Stop::Memory(at)) };
            n += 1;
            match step(c, &mut m, at, raw) {
                Ok(Next::Following) => at += 4,
                Ok(Next::Jump(to)) => {
                    // A return, or a jump that leaves for another function; not a loop back to this one's start.
                    if decode(raw) == Some(Op::bclr) || self.is_function(to) && self.function_of(at) != Some(to) {
                        lose(c);
                    }
                    at = to;
                }
                Ok(Next::Call(to)) if self.is_function(to) => {
                    at = to;
                    lose(c);
                }
                Ok(Next::Call(to)) => break Err(Stop::Memory(to)),
                Ok(Next::SystemCall) => (c.gpr[3], at) = (0, at + 4),
                Err(e) => break Err(e),
            }
        };
        for at in m.code_read {
            println!("{start:#x} reads the code at {at:#x}");
        }
        (result, m.changed)
    }

    fn function_of(&self, at: u32) -> Option<u32> {
        self.analyses.iter().filter_map(|a| a.functions.range(..=at).next_back()).map(|f| *f.0).max()
    }

    fn is_function(&self, at: u32) -> bool {
        self.analyses.iter().any(|a| a.functions.contains_key(&at))
    }

    fn undo(&self, before: &HashMap<u32, u8>) -> HashMap<u32, u8> {
        // SAFETY: only addresses `Watched` let through.
        unsafe {
            let at = |a: u32| self.memory.start().add(a as usize);
            let now = before.keys().map(|&a| (a, at(a).read())).collect();
            before.iter().for_each(|(&a, &b)| at(a).write(b));
            now
        }
    }

    fn host(&self) -> Host {
        Host { functions: self.loaded.table(), interpret, system_call, import, unknown }
    }
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ z >> 31
    }
    /// What a game function may be given: small numbers, places in memory, numbers with a fraction.
    fn arguments(&mut self, c: &mut Cpu) {
        for r in 3..11 {
            c.gpr[r] = match self.next() % 4 {
                0 => self.next() % 9,
                1 => self.next() as u32 as i32 as u64,
                _ => u64::from(HEAP) + 0x8000 + (self.next() % 0x4000) * 16,
            };
        }
        for r in 1..14 {
            c.fpr[r] = f64::from((self.next() as i32 >> (self.next() % 28)) as f32 / 64.0);
        }
    }
}

/// Registers a caller may look at after a call: results, and those a function must keep.
fn seen(c: &Cpu) -> Vec<(String, u64)> {
    let float = |v: f64| if v.is_nan() { u64::MAX } else { v.to_bits() };
    let mut out: Vec<_> = (1..5).chain(13..32).map(|n| (format!("r{n}"), c.gpr[n])).collect();
    out.extend((1..5).chain(14..32).map(|n| (format!("f{n}"), float(c.fpr[n]))));
    out.extend((8..20).map(|n| (format!("cr bit {n}"), c.cr[n].into())));
    out
}

/// Runs every function of the game `runs` times with random arguments, both ways.
pub fn compare(images: &[Image], runs: u64, exact: bool) -> Any<()> {
    let bench = Bench::new(images, exact)?;
    let host = bench.host();
    let mut r = Random(5);
    // The same random bytes in the heap and stack for all.
    for at in (0..ROOM).step_by(4) {
        let v = match r.next() % 3 {
            0 => (HEAP + 0x8000 + (r.next() % 0x4000) as u32 * 16).to_be_bytes(),
            1 => ((r.next() as i32 >> (r.next() % 28)) as f32 / 64.0).to_be_bytes(),
            _ => ((r.next() % 64) as u32).to_be_bytes(),
        };
        // SAFETY: open since `Bench::new`.
        unsafe { bench.memory.start().add((HEAP + at) as usize).cast::<[u8; 4]>().write(v) };
    }
    let (mut same, mut left, mut instructions, mut wrong) = (0u64, 0u64, 0u64, Vec::new());
    let mut flags: BTreeMap<u32, BTreeSet<String>> = BTreeMap::new();
    let mut whole = 0;
    for (image, a) in images.iter().zip(&bench.analyses) {
        for f in a.functions.values().filter(|f| f.import.is_none()) {
            let mut any = false;
            for _ in 0..runs {
                let mut c = Cpu { memory: bench.memory.start(), ..Default::default() };
                c.host = std::ptr::from_ref(&host).cast();
                (c.gpr[1], c.gpr[2]) = (u64::from(STACK) + 0x8_0000, image.toc.into());
                r.arguments(&mut c);
                let (mut native, mut other) = (c.clone(), c.clone());
                let (result, before) = bench.interpret(&mut c, f.start, 20_000, if exact { None } else { Some(0) });
                let after = bench.undo(&before);
                let Ok(n) = result else {
                    left += 1; // went where random arguments lead: outside, or in circles
                    continue;
                };
                (any, instructions) = (true, instructions + n);
                // What comes out different when only the lost flags do: native code may differ there, and nowhere else.
                let (_, before2) = bench.interpret(&mut other, f.start, 20_000, if exact { None } else { Some(1) });
                let after2 = bench.undo(&before2);
                native.lr = END.into();
                // SAFETY: the interpreter just showed that this run stays in open memory and ends.
                unsafe { bench.loaded.call(&mut native, f.start) };
                let result = bench.undo(&before);
                let open = |a: &u32| after.get(a) != after2.get(a);
                let bytes = after.iter().find(|(a, b)| result[a] != **b && !open(a));
                let registers = seen(&c).into_iter().zip(seen(&other)).zip(seen(&native));
                let register = registers.clone().find(|((a, b), n)| a == b && a != n);
                let mut depends: BTreeSet<_> = registers.filter(|((a, b), _)| a != b).map(|((a, _), _)| a.0).collect();
                depends.extend(after.keys().filter(|a| open(a)).map(|a| {
                    if (STACK..STACK + ROOM).contains(a) { "stack".into() } else { format!("memory at {a:#x}") }
                }));
                if !depends.is_empty() {
                    flags.entry(f.start).or_default().extend(depends);
                }
                if bytes.is_some() || register.is_some() {
                    wrong.push(format!("{:#x} in {}: {register:x?} {bytes:x?}", f.start, image.name));
                    break;
                }
                same += 1;
            }
            whole += usize::from(any);
        }
    }
    let functions: usize = bench.analyses.iter().map(|a| a.functions.len()).sum();
    println!(
        "{whole} of {functions} functions ran to their end at least once: {same} runs the same, {} not; {left} left out; {instructions} instructions",
        wrong.len()
    );
    let beyond: Vec<_> = flags.iter().filter(|f| f.1.iter().any(|w| w != "stack")).collect();
    println!(
        "{} functions leave lost flags on the stack; {} show them elsewhere: {beyond:x?}",
        flags.len(),
        beyond.len()
    );
    wrong.iter().take(120).for_each(|w| println!("  {w}"));
    Ok(())
}

/// The functions that run longest with random arguments, in the interpreter and as native code.
pub fn speed(images: &[Image]) -> Any<()> {
    let bench = Bench::new(images, false)?;
    let host = bench.host();
    let mut r = Random(9);
    let mut found = Vec::new();
    for (image, a) in images.iter().zip(&bench.analyses) {
        for f in a.functions.values().filter(|f| f.import.is_none()) {
            for _ in 0..3 {
                let mut c = Cpu { memory: bench.memory.start(), ..Default::default() };
                c.host = std::ptr::from_ref(&host).cast();
                (c.gpr[1], c.gpr[2]) = (u64::from(STACK) + 0x8_0000, image.toc.into());
                r.arguments(&mut c);
                let start = c.clone();
                let (result, before) = bench.interpret(&mut c, f.start, 200_000, None);
                bench.undo(&before);
                if let Ok(n) = result.map(|n| n.max(1)) {
                    found.push((n, f.start, start, before));
                }
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.dedup_by_key(|f| f.1);
    let (mut all, mut time) = (0u64, 0.0);
    for (n, at, start, before) in found.iter().take(60) {
        let mut best = f64::MAX;
        for _ in 0..30 {
            let mut c = start.clone();
            let t = Instant::now();
            // SAFETY: as in `compare`.
            unsafe { bench.loaded.call(&mut c, *at) };
            best = best.min(t.elapsed().as_secs_f64());
            bench.undo(before);
        }
        let image = images.iter().find(|i| i.is_code(*at)).ok_or("gone")?;
        println!(
            "{at:#x} {:<14} {n:>7} instructions  {:>7.2} billion a second  starts with {:?}",
            image.name,
            *n as f64 / best / 1e9,
            decode(image.u32(*at)?)
        );
        all += n;
        time += best;
    }
    println!("together: {:.2} billion guest instructions a second", all as f64 / time / 1e9);
    Ok(())
}
