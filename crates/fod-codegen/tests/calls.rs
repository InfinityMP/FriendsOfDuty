//! Calls, returns, loops, jump tables and the ways out of generated code, in a small program written by hand. The
//! answers are known, not taken from the interpreter.

use fod_codegen::Host;
use fod_codegen::file::{self, Stored};
use fod_codegen::hook::Hook;
use fod_codegen::program::{Options, Part, compile};
use fod_codegen::run::{Loaded, Memory};
use fod_container::image::{Image, Import};
use fod_container::self_file::Section;
use fod_ppu::analyze::analyze;
use fod_ppu::cpu::Cpu;
use fod_ppu::interp::{Next, Raw, step};
use std::cell::RefCell;

const CODE: u32 = 0x1_0000;
const DESCRIPTORS: u32 = 0x1_1000;
const TOC: u32 = 0x1_2000;
const STACK: u32 = 0x2_0000;

const BLR: u32 = 0x4E80_0020;
const BCTR: u32 = 0x4E80_0420;
const BCTRL: u32 = 0x4E80_0421;
const MFLR0: u32 = 0x7C08_02A6;
const MTLR0: u32 = 0x7C08_03A6;
const SC: u32 = 0x4400_0002;

fn d(op: u32, t: u32, a: u32, imm: i32) -> u32 {
    op << 26 | t << 21 | a << 16 | (imm as u32 & 0xFFFF)
}
fn li(t: u32, v: i32) -> u32 {
    d(14, t, 0, v)
}
fn addi(t: u32, a: u32, v: i32) -> u32 {
    d(14, t, a, v)
}
fn cmpwi(field: u32, a: u32, v: i32) -> u32 {
    d(11, field << 2, a, v)
}
fn x(xo: u32, t: u32, a: u32, b: u32) -> u32 {
    31 << 26 | t << 21 | a << 16 | b << 11 | xo << 1
}
fn mr(to: u32, from: u32) -> u32 {
    x(444, from, to, from)
}
fn mtctr(r: u32) -> u32 {
    31 << 26 | r << 21 | 9 << 16 | 467 << 1
}
/// A branch over `words`; `bo` and `bi` as in the manual.
fn bc(bo: u32, bi: u32, words: i32) -> u32 {
    d(16, bo, bi, words * 4)
}
fn stdu(t: u32, a: u32, v: i32) -> u32 {
    d(62, t, a, v) | 1
}
fn std(t: u32, a: u32, v: i32) -> u32 {
    d(62, t, a, v)
}
fn ld(t: u32, a: u32, v: i32) -> u32 {
    d(58, t, a, v)
}

const EQ: u32 = 2;
const IF: u32 = 12;
const IF_NOT: u32 = 4;
const COUNTING: u32 = 16;

/// Lays functions out one after another. A call is written as `CALL + number`, a jump as `JUMP + number`.
const CALL: u32 = 0xFFFF_1000;
const JUMP: u32 = 0xFFFF_2000;

fn image(functions: &[Vec<u32>]) -> (Image, Vec<u32>) {
    let mut starts = Vec::new();
    let mut at = CODE;
    for f in functions {
        starts.push(at);
        at += f.len() as u32 * 4;
    }
    let size = at - CODE;
    let mut memory = vec![0u8; 0x3000];
    let mut put = |at: u32, w: u32| memory[(at - CODE) as usize..][..4].copy_from_slice(&w.to_be_bytes());
    for (f, &start) in functions.iter().zip(&starts) {
        for (n, &w) in f.iter().enumerate() {
            let at = start + n as u32 * 4;
            let to = |base: u32| starts[(w - base) as usize].wrapping_sub(at) & 0x03FF_FFFC;
            let w = match w & 0xFFFF_F000 {
                CALL => 18 << 26 | to(CALL) | 1,
                JUMP => 18 << 26 | to(JUMP),
                _ => w,
            };
            put(at, w);
        }
    }
    for (n, &start) in starts.iter().enumerate() {
        put(DESCRIPTORS + n as u32 * 8, start);
        put(DESCRIPTORS + n as u32 * 8 + 4, TOC);
        put(TOC + n as u32 * 4, start); // the code addresses again, for calls through a register
    }
    let image = Image {
        name: "test".into(),
        base: CODE,
        memory,
        entry: DESCRIPTORS,
        toc: TOC,
        sections: vec![
            Section { kind: 1, flags: 6, addr: CODE, size },
            Section { kind: 1, flags: 3, addr: DESCRIPTORS, size: starts.len() as u32 * 8 },
        ],
        imports: vec![Import { library: "sysTest".into(), nid: 7, slot: TOC + 0x800, variable: false, target: None }],
        exports: Vec::new(),
        pointers: Vec::new(),
        tls: None,
    };
    (image, starts)
}

thread_local! {
    static SEEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}
fn note(s: String) {
    SEEN.with(|v| v.borrow_mut().push(s));
}

unsafe extern "C" fn interpret(cpu: *mut Cpu, raw: u32, at: u32) {
    // SAFETY: the generated code passes the register block it was given.
    let r = unsafe { step(&mut *cpu, &mut Raw::new((*cpu).memory), at, raw) };
    assert_eq!(r, Ok(Next::Following));
}
unsafe extern "C" fn system_call(cpu: *mut Cpu) {
    // SAFETY: as above.
    let c = unsafe { &mut *cpu };
    note(format!("system call {}", c.gpr[11]));
    c.gpr[3] += 1000;
}
unsafe extern "C" fn import(cpu: *mut Cpu, index: u32) {
    // SAFETY: as above.
    let c = unsafe { &mut *cpu };
    note(format!("import {index}"));
    c.gpr[3] *= 2;
}
unsafe extern "C" fn unknown(cpu: *mut Cpu) {
    // SAFETY: as above.
    let c = unsafe { &mut *cpu };
    note(format!("unknown {:#x}", c.ctr));
    c.gpr[3] = 77;
}

#[test]
fn a_program() {
    // 0: factorial, calling itself, r31 kept across the call
    let factorial = vec![
        cmpwi(0, 3, 1),
        bc(IF, 1, 3), // more than 1: go on
        li(3, 1),
        BLR,
        stdu(1, 1, -128),
        MFLR0,
        std(0, 1, 144),
        std(31, 1, 120),
        mr(31, 3),
        addi(3, 3, -1),
        CALL,
        x(233, 3, 3, 31), // mulld
        ld(31, 1, 120),
        ld(0, 1, 144),
        MTLR0,
        addi(1, 1, 128),
        BLR,
    ];
    // 1: sum of 1 to r3, counting down
    let sum = vec![mtctr(3), li(3, 0), li(4, 0), addi(4, 4, 1), x(266, 3, 3, 4), bc(COUNTING, 0, -2), BLR];
    // 2: a jump table in the code; 10 + r3*10 for 0 to 2, else -1
    let table = vec![
        d(10, 0, 3, 2),                                         // cmplwi r3,2
        bc(IF, 1, 17),                                          // more: last case
        d(32, 11, 2, 0x400),                                    // lwz r11,0x400(r2)
        30 << 26 | 3 << 21 | 9 << 16 | 2 << 11 | 0x1E << 6 | 8, // rldic r9,r3,2,30
        x(23, 0, 9, 11),                                        // lwzx r0,r9,r11
        x(986, 0, 0, 0),                                        // extsw r0,r0
        x(266, 0, 0, 11),
        mtctr(0),
        BCTR,
        0x0C,
        0x14,
        0x1C,
        li(3, 10),
        BLR,
        li(3, 20),
        BLR,
        li(3, 30),
        BLR,
        li(3, -1),
        BLR,
    ];
    // 3: jumps to the sum for good, with 2 more
    let tail = vec![addi(3, 3, 2), JUMP + 1];
    // 4: calls through the address in r4; returns early if r3 is 0; CR2 lives through the call
    let through = vec![
        cmpwi(0, 3, 0),
        0x4D82_0020, // beqlr
        stdu(1, 1, -128),
        MFLR0,
        std(0, 1, 144),
        cmpwi(2, 3, 5),
        mtctr(4),
        BCTRL,
        bc(IF_NOT, 8 + EQ, 2), // r3 was not 5
        addi(3, 3, 10_000),
        ld(0, 1, 144),
        MTLR0,
        addi(1, 1, 128),
        BLR,
    ];
    // 5: a system call, then the console function an import stands for
    let outside = vec![
        stdu(1, 1, -128),
        MFLR0,
        std(0, 1, 144),
        li(11, 42),
        SC,
        CALL + 6,
        ld(2, 1, 40),
        ld(0, 1, 144),
        MTLR0,
        addi(1, 1, 128),
        BLR,
    ];
    // 6: the stub of import 0
    let slot = TOC + 0x800;
    let stub = vec![
        0x3980_0000,
        0x658C_0000 | slot >> 16,
        0x818C_0000 | slot & 0xFFFF,
        0xF841_0028,
        0x800C_0000,
        0x804C_0004,
        0x7C09_03A6,
        BCTR,
    ];
    let functions = [factorial, sum, table, tail, through, outside, stub];
    let (mut image, starts) = image(&functions);
    image.memory[(TOC + 0x400 - CODE) as usize..][..4].copy_from_slice(&(starts[2] + 36).to_be_bytes());

    let analysis = analyze(&image);
    assert!(analysis.complete(), "{:?}", analysis.problems);
    assert_eq!(analysis.functions[&starts[2]].tables[&(starts[2] + 32)].targets.len(), 3);
    assert_eq!(analysis.functions[&starts[6]].import, Some(0));
    assert!(analysis.functions[&starts[3]].leaves_to.contains(&starts[1]));

    let parts = [Part { image: &image, analysis: &analysis }];
    let program = compile(&parts, &Options::default(), &|_, _| {}).unwrap();

    // Through the file, as the game gets it.
    let mut bytes = Vec::new();
    file::write(&mut bytes, &Stored { program, images: vec![image.clone()], source: "abc".into() }).unwrap();
    let stored = file::read(&bytes).unwrap();
    assert_eq!((stored.source.as_str(), &stored.images[0].memory), ("abc", &image.memory));
    assert_eq!(stored.images[0].imports, image.imports);
    for cut in [0, 7, 20, bytes.len() / 2, bytes.len() - 1] {
        assert!(file::read(&bytes[..cut]).is_err(), "{cut}");
    }
    let mut damaged = bytes.clone();
    *damaged.last_mut().unwrap() ^= 1;
    assert!(file::read(&damaged).is_err());

    let loaded = Loaded::new(&stored.program).unwrap();
    let memory = Memory::new().unwrap();
    memory.open(CODE, STACK + 0x1000 - CODE).unwrap();
    // SAFETY: opened just now, and longer than the image.
    unsafe { memory.start().add(CODE as usize).copy_from(image.memory.as_ptr(), image.memory.len()) };
    let host = Host { functions: loaded.table(), interpret, system_call, import, unknown };
    let run = |at: u32, r3: u64, r4: u64| {
        let mut c = Cpu { memory: memory.start(), host: std::ptr::from_ref(&host).cast(), ..Default::default() };
        (c.gpr[1], c.gpr[2], c.gpr[3], c.gpr[4]) = (u64::from(STACK), TOC.into(), r3, r4);
        (c.gpr[31], c.cr[8]) = (31, 1);
        // SAFETY: the program keeps to the memory opened above.
        unsafe { loaded.call(&mut c, at) };
        assert_eq!((c.gpr[1], c.gpr[2], c.gpr[31]), (STACK.into(), TOC.into(), 31), "a register was not kept");
        let seen = SEEN.with(|v| std::mem::take(&mut *v.borrow_mut()));
        (c.gpr[3] as i64, seen)
    };
    let none = Vec::<String>::new;
    assert_eq!(run(starts[0], 1, 0), (1, none()));
    assert_eq!(run(starts[0], 12, 0), (479_001_600, none()));
    assert_eq!(run(starts[1], 100, 0), (5050, none()));
    for (n, r) in [(0, 10), (1, 20), (2, 30), (3, -1), (0xFFFF_FFFF, -1)] {
        assert_eq!(run(starts[2], n, 0), (r, none()), "{n}");
    }
    assert_eq!(run(starts[3], 2, 0), (10, none()));
    assert_eq!(run(starts[4], 0, 0), (0, none()));
    assert_eq!(run(starts[4], 4, starts[1].into()), (10, none()));
    assert_eq!(run(starts[4], 5, starts[1].into()), (10_015, none()));
    assert_eq!(run(starts[5], 1, 0), (2002, vec!["system call 42".to_string(), "import 0".into()]));
    // Addresses that are no function's: in the code, and far from it on both sides.
    for at in [starts[1] + 4, 0x10, 0x7000_0000, 0xFFFF_FFFC] {
        assert_eq!(run(starts[4], 1, at.into()), (77, vec![format!("unknown {at:#x}")]));
        assert_eq!(run(at, 1, 0), (77, vec![format!("unknown {at:#x}")]));
    }
}

/// Out of two functions at once, into the middle of a third, whose registers they had overwritten.
#[test]
fn a_jump_out_of_functions() {
    let enter = |keep: bool| {
        let mut v = vec![stdu(1, 1, -128), MFLR0, std(0, 1, 144)];
        v.extend(keep.then_some(std(31, 1, 120)));
        v
    };
    let leave = [ld(31, 1, 120), ld(0, 1, 144), MTLR0, addi(1, 1, 128), BLR];
    // 0: marks its place. The first time it goes down, the second it gives the jump's value and 100 times its own.
    let mut outer = enter(true);
    outer.extend([
        mr(31, 3),
        addi(3, 2, 0xC00),
        CALL + 1,
        cmpwi(0, 3, 0),
        bc(IF_NOT, EQ, 5),
        mr(3, 31),
        CALL + 3,
        li(3, -1), // it never returns
        bc(20, 0, 3),
        d(7, 31, 31, 100), // mulli
        x(266, 3, 3, 31),
    ]);
    outer.extend(leave);
    // 1 and 2: where setjmp and longjmp are
    let stand_in = |n| vec![addi(3, 3, n), std(3, 1, -8), ld(3, 1, -8), BLR];
    // 3 and 4: on the way, with other values in the registers that outlive calls
    let mut middle = enter(true);
    middle.extend([addi(31, 3, 1234), CALL + 4]);
    middle.extend(leave);
    let mut inner = enter(true);
    inner.extend([li(31, 4321), mr(4, 3), addi(3, 2, 0xC00), CALL + 2]);
    inner.extend(leave);
    let (image, starts) = image(&[outer, stand_in(1), stand_in(2), middle, inner]);

    let analysis = analyze(&image);
    assert!(analysis.complete(), "{:?}", analysis.problems);
    let program = compile(&[Part { image: &image, analysis: &analysis }], &Options::default(), &|_, _| {}).unwrap();
    let mut loaded = Loaded::new(&program).unwrap();
    assert!(loaded.replace_jumps(starts[1] + 4, starts[2]).is_err());
    loaded.replace_jumps(starts[1], starts[2]).unwrap();
    let memory = Memory::new().unwrap();
    memory.open(CODE, STACK + 0x1000 - CODE).unwrap();
    // SAFETY: opened just now, and longer than the image.
    unsafe { memory.start().add(CODE as usize).copy_from(image.memory.as_ptr(), image.memory.len()) };
    let host = Host { functions: loaded.table(), interpret, system_call, import, unknown };
    for (value, result) in [(7, 707), (0, 1), (-3i64, -303)] {
        let mut c = Cpu { memory: memory.start(), host: std::ptr::from_ref(&host).cast(), ..Default::default() };
        (c.gpr[1], c.gpr[2], c.gpr[3], c.gpr[31]) = (STACK.into(), TOC.into(), value as u64, 31);
        // SAFETY: the program keeps to the memory opened above.
        unsafe { loaded.call(&mut c, starts[0]) };
        assert_eq!((c.gpr[3] as i64, c.gpr[1], c.gpr[31]), (result, STACK.into(), 31), "{value}");
    }
}

thread_local! {
    /// For hooks, which are given only their own record.
    static LOADED: RefCell<Option<&'static Loaded>> = const { RefCell::new(None) };
}

/// Notes what goes in and out, and as its number says changes one of them or leaves the function out.
extern "sysv64" fn watch(cpu: *mut Cpu, _: *mut u8, hook: &'static Hook) {
    // SAFETY: generated code passes its register block.
    let c = unsafe { &mut *cpu };
    note(format!("{} in {}", hook.number, c.gpr[3] as i64));
    match hook.number {
        1 => c.gpr[3] += 1,
        2 => {
            c.gpr[3] = 9;
            return;
        }
        _ => {}
    }
    let loaded = LOADED.with(|l| l.borrow().expect("set by the test"));
    // SAFETY: inside the hook, with the registers it was given.
    unsafe { loaded.call_original(c, hook) };
    note(format!("{} out {}", hook.number, c.gpr[3] as i64));
}

/// Hooks see calls from other functions, from themselves, through registers and by jumps, and can stand in a row.
#[test]
fn hooks_see_every_call() {
    // 0: r3 + (r3 - 1) + ... calling itself
    let sum = vec![
        cmpwi(0, 3, 0),
        bc(IF_NOT, EQ, 2),
        BLR,
        stdu(1, 1, -128),
        MFLR0,
        std(0, 1, 144),
        std(31, 1, 120),
        mr(31, 3),
        addi(3, 3, -1),
        CALL,
        x(266, 3, 3, 31),
        ld(31, 1, 120),
        ld(0, 1, 144),
        MTLR0,
        addi(1, 1, 128),
        BLR,
    ];
    // 1: jumps there for good; 2: calls it through a register
    let jumps = vec![JUMP];
    let through =
        vec![stdu(1, 1, -128), MFLR0, std(0, 1, 144), mtctr(4), BCTRL, ld(0, 1, 144), MTLR0, addi(1, 1, 128), BLR];
    let (image, starts) = image(&[sum, jumps, through]);
    let analysis = analyze(&image);
    let program = compile(&[Part { image: &image, analysis: &analysis }], &Options::default(), &|_, _| {}).unwrap();
    let memory: &'static Memory = Box::leak(Box::new(Memory::new().unwrap()));
    memory.open(CODE, STACK + 0x1000 - CODE).unwrap();
    // SAFETY: opened just now, and longer than the image.
    unsafe { memory.start().add(CODE as usize).copy_from(image.memory.as_ptr(), image.memory.len()) };
    let run = |numbers: &[u32], at: u32, r3: u64| {
        let mut loaded = Loaded::new(&program).unwrap();
        for &n in numbers {
            loaded.hook(starts[0], Box::leak(Box::new(Hook::new(starts[0], watch, n)))).unwrap();
        }
        assert!(loaded.hook(starts[0] + 4, Box::leak(Box::new(Hook::new(0, watch, 0)))).is_err());
        let loaded: &'static Loaded = Box::leak(Box::new(loaded));
        LOADED.with(|l| *l.borrow_mut() = Some(loaded));
        let host = Host { functions: loaded.table(), interpret, system_call, import, unknown };
        let mut c = Cpu { memory: memory.start(), host: std::ptr::from_ref(&host).cast(), ..Default::default() };
        (c.gpr[1], c.gpr[2], c.gpr[3], c.gpr[4], c.gpr[31]) = (STACK.into(), TOC.into(), r3, starts[0].into(), 31);
        // SAFETY: the program keeps to the memory opened above.
        unsafe { loaded.call(&mut c, at) };
        assert_eq!((c.gpr[1], c.gpr[2], c.gpr[31]), (STACK.into(), TOC.into(), 31), "a register was not kept");
        (c.gpr[3] as i64, SEEN.with(|v| std::mem::take(&mut *v.borrow_mut())))
    };
    for &at in &starts {
        assert_eq!(run(&[], at, 3), (6, vec![]));
        let seen = ["0 in 2", "0 in 1", "0 in 0", "0 out 0", "0 out 1", "0 out 3"].map(String::from).to_vec();
        assert_eq!(run(&[0], at, 2), (3, seen));
        assert_eq!(run(&[2], at, 5), (9, vec!["2 in 5".into()]));
    }
    // The later one is asked first, and passes on what it changed.
    let (_, seen) = run(&[2, 1], starts[0], 5);
    assert_eq!(seen, ["1 in 5", "2 in 6", "1 out 9"]);
}
