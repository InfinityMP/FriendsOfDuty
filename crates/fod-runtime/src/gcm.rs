//! Graphics: the libraries the game sets it up with, and the chip that reads its commands.
//!
//! The chip runs on a thread of its own. It follows the command stream, keeps the registers, answers labels and
//! reports, and shows a buffer at each flip. Drawing from the registers is the renderer's work.

use crate::game::TURN;
use crate::guest::{atomic, give, read, write};
use crate::kernel::{Wait, lock};
use crate::machine::{self, Call, SYSTEM, machine, own_function, small};
use crate::pace::{self, Costs};
use crate::syscalls::{a, system_time};
use crate::{report, threads};
use fod_ppu::cpu::Cpu;
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
use std::sync::atomic::{AtomicU32, AtomicU64};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const FAILURE: u64 = 0x8021_00FF;
const NO_ROOM: u64 = 0x8021_0001;

/// The chip's own memory.
pub const LOCAL: u32 = 0xC000_0000;
pub const LOCAL_SIZE: u32 = 0x0F90_0000;
const MEGABYTE: u32 = 1 << 20;
/// How far the chip can see into main memory.
const MAPPED: usize = 256;
/// The default command buffer is used in pieces of this size, after a first page for the system.
const SEGMENT: u32 = 0x8000;
const FIRST: u32 = 0x1000;
/// Where the reports lie after the labels.
const REPORTS: u32 = 0x1400;

/// A command of our own for "show buffer n", in the place the system's own has.
const FLIP: u32 = 0xFEAC;

struct Setup {
    /// The game's command context, the control registers and the labels.
    context: u32,
    control: u32,
    labels: u32,
    /// Main memory the default command buffer takes.
    commands: u32,
    commands_size: u32,
}

static SETUP: OnceLock<Setup> = OnceLock::new();
/// Main memory the chip sees: the megabyte of main memory at each megabyte of its own addresses, plus one; 0 is none.
static MAP: [AtomicU32; MAPPED] = [const { AtomicU32::new(0) }; MAPPED];

#[derive(Clone, Copy, Debug, Default)]
pub struct Buffer {
    pub offset: u32,
    pub pitch: u32,
    pub width: u32,
    pub height: u32,
}

pub static BUFFERS: Mutex<[Buffer; 8]> = Mutex::new([Buffer { offset: 0, pitch: 0, width: 0, height: 0 }; 8]);
/// What the display library was given as its sources, and the format of each.
static SOURCES: Mutex<[Buffer; 8]> = Mutex::new([Buffer { offset: 0, pitch: 0, width: 0, height: 0 }; 8]);

static FLIP_HANDLER: AtomicU32 = AtomicU32::new(0);
static VBLANK_HANDLER: AtomicU32 = AtomicU32::new(0);
/// 0 once shown, 1 while waiting.
static FLIP_STATUS: AtomicU32 = AtomicU32::new(0);
/// When the game last asked for a flip.
static ASKED: AtomicU64 = AtomicU64::new(0);
/// How many microseconds after its turn began that was.
static TOOK: AtomicU32 = AtomicU32::new(0);
static LAST_FLIP: AtomicU64 = AtomicU64::new(0);
pub static FLIPS: AtomicU64 = AtomicU64::new(0);

/// Number of vertical blanks so far, and flips the interrupt thread still has to tell the game of.
#[derive(Default)]
struct Beats {
    blanks: u64,
    flips: u32,
}
static BEATS: OnceLock<Wait<Beats>> = OnceLock::new();

fn setup() -> &'static Setup {
    SETUP.get().expect("the game sets graphics up first")
}

/// Main memory address of an offset the chip uses for it.
fn main_address(offset: u32) -> Option<u32> {
    let m = MAP.get((offset >> 20) as usize)?.load(Acquire).checked_sub(1)?;
    Some(m << 20 | offset & 0xF_FFFF)
}

/// The address behind an offset, in the chip's own memory (`location` 0) or main memory.
pub fn address(location: u32, offset: u32) -> Option<u32> {
    if location == 0 { (offset < LOCAL_SIZE).then_some(LOCAL + offset) } else { main_address(offset) }
}

fn offset_of(address: u32) -> Option<u32> {
    if (LOCAL..LOCAL + LOCAL_SIZE).contains(&address) {
        return Some(address - LOCAL);
    }
    let want = (address >> 20) + 1;
    let n = MAP.iter().position(|m| m.load(Acquire) == want)?;
    Some((n as u32) << 20 | address & 0xF_FFFF)
}

fn map(at: u32, offset: u32, size: u32) -> bool {
    if size == 0 || !(at | offset | size).is_multiple_of(MEGABYTE) || (offset + size) / MEGABYTE > MAPPED as u32 {
        return false;
    }
    for n in 0..size / MEGABYTE {
        MAP[(offset / MEGABYTE + n) as usize].store(at / MEGABYTE + n + 1, Release);
    }
    true
}

pub const LIST: &[(&str, Call)] = &[
    ("_cellGcmInitBody", init),
    ("_cellGcmFunc15", |_| 0),
    ("cellGcmGetConfiguration", |c| {
        let s = setup();
        let values = [LOCAL, s.commands, LOCAL_SIZE, s.commands_size, 650_000_000, 500_000_000];
        values.into_iter().zip((a(c, 0)..).step_by(4)).for_each(|(v, at)| write(at, v));
        0
    }),
    ("cellGcmGetControlRegister", |_| setup().control.into()),
    ("cellGcmGetLabelAddress", |c| (setup().labels + (a(c, 0) & 0xFF) * 16).into()),
    ("cellGcmGetReport", |c| read::<u32>(setup().labels + REPORTS + (a(c, 1) & 2047) * 16 + 8).into()),
    ("cellGcmGetReportDataLocation", |c| {
        let index = a(c, 0);
        let at = match a(c, 1) {
            1 => main_address(0x0E00_0000 + index * 16),
            _ => Some(setup().labels + REPORTS + (index & 2047) * 16),
        };
        at.map_or(0, |at| read::<u32>(at + 8).into())
    }),
    ("cellGcmAddressToOffset", |c| match offset_of(a(c, 0)) {
        Some(o) => {
            write(a(c, 1), o);
            0
        }
        None => FAILURE,
    }),
    ("cellGcmIoOffsetToAddress", |c| match main_address(a(c, 0)) {
        Some(at) => {
            write(a(c, 1), at);
            0
        }
        None => FAILURE,
    }),
    ("cellGcmMapEaIoAddress", |c| if map(a(c, 0), a(c, 1), a(c, 2)) { 0 } else { FAILURE }),
    ("cellGcmMapMainMemory", |c| {
        let (at, size) = (a(c, 0), a(c, 1));
        let need = (size / MEGABYTE) as usize;
        let free = |n: &usize| MAP[*n..*n + need].iter().all(|m| m.load(Acquire) == 0);
        let Some(n) = (0..=MAPPED.saturating_sub(need)).find(free) else { return NO_ROOM };
        let offset = n as u32 * MEGABYTE;
        if !map(at, offset, size) {
            return FAILURE;
        }
        write(a(c, 2), offset);
        0
    }),
    ("cellGcmSetDisplayBuffer", |c| {
        let b = Buffer { offset: a(c, 1), pitch: a(c, 2), width: a(c, 3), height: a(c, 4) };
        report::log(&format!("display buffer {}: {b:x?}", a(c, 0)));
        lock(&BUFFERS)[a(c, 0) as usize & 7] = b;
        0
    }),
    ("cellGcmSetTileInfo", |_| 0), // tiles only change how the chip's memory is laid out inside
    ("cellGcmBindTile", |_| 0),
    ("cellGcmUnbindTile", |_| 0),
    ("cellGcmBindZcull", |_| 0),
    ("cellGcmUnbindZcull", |_| 0),
    ("cellGcmSetDebugOutputLevel", |_| 0),
    ("cellGcmSetGraphicsHandler", |_| 0),
    ("cellGcmSetFlipMode", |_| 0), // always with the vertical blank
    ("cellGcmGetFlipStatus", |_| FLIP_STATUS.load(Acquire).into()),
    ("cellGcmResetFlipStatus", |_| {
        FLIP_STATUS.store(1, Release);
        0
    }),
    ("cellGcmGetLastFlipTime", |_| LAST_FLIP.load(Relaxed)),
    ("cellGcmSetFlipHandler", |c| {
        FLIP_HANDLER.store(a(c, 0), Release);
        0
    }),
    ("cellGcmSetVBlankHandler", |c| {
        VBLANK_HANDLER.store(a(c, 0), Release);
        0
    }),
    ("_cellGcmSetFlipCommand", |c| {
        let (context, id) = (a(c, 0), a(c, 1));
        put_commands(c, context, &[1 << 18 | FLIP, id])
    }),
    ("_cellGcmSetFlipCommandWithWaitLabel", |c| {
        let (context, id, label, value) = (a(c, 0), a(c, 1), a(c, 2), a(c, 3));
        put_commands(c, context, &[2 << 18 | 0x64, label * 16, value, 1 << 18 | FLIP, id])
    }),
    // The display library: it would scale the game's picture to the television's size. Ours is scaled when shown.
    ("cellRescInit", |_| 0),
    ("cellRescExit", |_| 0),
    ("cellRescSetDisplayMode", |_| 0),
    ("cellRescGetNumColorBuffers", |_| 2),
    ("cellRescGetBufferSize", |c| {
        // Two pictures of 1280 by 720, and small rooms for what it draws with, which we do not need.
        give(a(c, 0), 2 * 1280 * 720 * 4u32);
        give(a(c, 1), 0x1000u32);
        give(a(c, 2), 0x1000u32);
        0
    }),
    ("cellRescSetDsts", |_| 0),
    ("cellRescSetBufferAddress", |_| 0),
    ("cellRescAdjustAspectRatio", |_| 0),
    ("cellRescCreateInterlaceTable", |_| 0),
    ("cellRescSetSrc", |c| {
        let at = a(c, 1);
        let size = [read::<u16>(at + 8), read::<u16>(at + 10)].map(u32::from);
        let b = Buffer { offset: read(at + 12), pitch: read(at + 4), width: size[0], height: size[1] };
        report::log(&format!("picture {}: format {} {b:x?}", a(c, 0), read::<u32>(at)));
        lock(&SOURCES)[a(c, 0) as usize & 7] = b;
        0
    }),
    ("cellRescSetConvertAndFlip", |c| {
        let (context, id) = (a(c, 0), a(c, 1));
        let now = system_time();
        ASKED.store(now, Relaxed);
        TOOK.store(now.saturating_sub(TURN.load(Relaxed)) as u32, Relaxed);
        put_commands(c, context, &[1 << 18 | FLIP, 0x100 | id])
    }),
    ("cellRescSetWaitFlip", |_| 0), // the chip never runs past a flip
    ("cellRescSetFlipHandler", |c| {
        FLIP_HANDLER.store(a(c, 0), Release);
        0
    }),
    ("cellRescSetVBlankHandler", |c| {
        VBLANK_HANDLER.store(a(c, 0), Release);
        0
    }),
];

fn init(c: &mut Cpu) -> u64 {
    let (context_pointer, commands_size, io_size, io) = (a(c, 0), a(c, 1), a(c, 2), a(c, 3));
    if SETUP.get().is_some() {
        return FAILURE;
    }
    if machine().memory.open(LOCAL, LOCAL_SIZE).is_err() || !map(io, 0, io_size) {
        return FAILURE;
    }
    let labels = SYSTEM.take(0x1_0000, 0x1_0000).expect("room for the labels");
    let pattern = [0x1337_C0D3u32, 0x1337_BABE, 0x1337_BEEF, 0x1337_F001];
    // The first 64 labels are the system's own and begin at 0; one of them says that the last flip is done, which it
    // always is here, as the chip does not go on before.
    (256..1024).for_each(|n| write(labels + n * 4, pattern[n as usize % 4]));
    let s = Setup { context: small(16), control: small(0x40), labels, commands: io, commands_size: io_size };
    let begin = io + FIRST;
    write(s.context, begin);
    write(s.context + 4, io + SEGMENT.min(commands_size) - 4);
    write(s.context + 8, begin);
    write(s.context + 12, own_function("the command buffer is full", next_segment));
    write(s.control, FIRST);
    write(s.control + 4, FIRST);
    write(s.control + 8, u32::MAX);
    write(context_pointer, s.context);
    LAST_COMMANDS.store(commands_size, Release);
    let control = s.control;
    let _ = SETUP.set(s);
    BEATS.get_or_init(Wait::default);
    std::thread::Builder::new().name("graphics".into()).spawn(move || Chip::new(control).run()).expect("a thread");
    std::thread::Builder::new().name("vertical blank".into()).spawn(blanks).expect("a thread");
    threads::serve("graphics interrupts", interrupts);
    0
}

/// The part of the mapped memory the default command buffer uses.
static LAST_COMMANDS: AtomicU32 = AtomicU32::new(0);

/// Called by the game when its command buffer is full: goes on in the next piece, once the chip has left it.
fn next_segment(c: &mut Cpu) -> u64 {
    let (s, context) = (setup(), a(c, 0));
    let size = LAST_COMMANDS.load(Acquire);
    let current: u32 = read(context + 8);
    if !(s.commands..s.commands + size).contains(&current) {
        report::stop(c, "a command buffer of the game's own is full, and it has no function for that");
    }
    let now = (current - s.commands) / SEGMENT;
    let next = if (now + 2) * SEGMENT <= size { now + 1 } else { 0 };
    let begin = if next == 0 { FIRST } else { next * SEGMENT };
    let end = next * SEGMENT + SEGMENT;
    write(current, 0x2000_0000 | begin);
    // The chip may read up to the jump, and then waits at the new piece's start.
    atomic(s.control).store((begin).to_be(), Release);
    while (begin + 1..end).contains(&u32::from_be(atomic(s.control + 4).load(Acquire))) {
        std::thread::yield_now();
    }
    write(context, s.commands + begin);
    write(context + 8, s.commands + begin);
    write(context + 4, s.commands + end - 4);
    0
}

/// Adds commands to the game's stream, as its own code does.
fn put_commands(c: &mut Cpu, context: u32, words: &[u32]) -> u64 {
    let bytes = words.len() as u32 * 4;
    if read::<u32>(context + 8) + bytes > read::<u32>(context + 4) {
        let full = read(context + 12);
        machine::call(c, full, &[context.into(), (words.len() as u32).into()]);
    }
    let at: u32 = read(context + 8);
    words.iter().zip((at..).step_by(4)).for_each(|(&w, at)| write(at, w));
    write(context + 8, at + bytes);
    0
}

/// How many vertical blanks there are in 1.001 seconds, which is how many pictures the game may show. In step with the
/// screen there are at most as many as that shows.
static RATE: AtomicU32 = AtomicU32::new(60);

pub fn set_rate(rate: u32) {
    RATE.store(rate.clamp(10, 1000), Relaxed);
}

/// The vertical blanks: 59.94 times a second on the console.
fn blanks() {
    threads::hurry();
    let mut due = Instant::now();
    let mut screen = crate::screen::Follower::default();
    let beats = BEATS.get().expect("set up");
    loop {
        let loads = crate::game::loads();
        let rate = RATE.load(Relaxed);
        if loads || !screen.next(rate) {
            let rate = if loads { rate.max(240) } else { rate };
            let now = Instant::now();
            if now.saturating_duration_since(due) > Duration::from_millis(100) {
                due = now;
            }
            due += Duration::from_nanos(1_001_000_000 / u64::from(rate));
            std::thread::sleep(due.saturating_duration_since(now));
        }
        beats.change(|b| b.blanks += 1);
    }
}

/// A thread of the game's that runs the functions it gave us for vertical blanks and flips.
fn interrupts(c: &mut Cpu) {
    let beats = BEATS.get().expect("set up");
    let mut seen = 0;
    loop {
        let (blank, flips) = beats
            .until(0, |b| {
                (b.blanks != seen || b.flips > 0).then(|| {
                    let blank = b.blanks != seen;
                    seen = b.blanks;
                    (blank, std::mem::take(&mut b.flips))
                })
            })
            .unwrap_or_default();
        let told = [(blank as u32, &VBLANK_HANDLER), (flips, &FLIP_HANDLER)];
        for (times, handler) in told {
            for _ in 0..times {
                match handler.load(Acquire) {
                    0 => {}
                    f => drop(machine::call(c, f, &[1])),
                }
            }
        }
    }
}

/// Where the chip is, for reports.
pub fn state() -> String {
    let Some(s) = SETUP.get() else { return "graphics not set up".into() };
    let at = [0, 4, 8].map(|n| read::<u32>(s.control + n));
    let near: Vec<_> = (0..12)
        .filter_map(|n| main_address(at[1].wrapping_add(n * 4)))
        .map(|a| format!("{:08x}", read::<u32>(a)))
        .collect();
    let handlers = [&FLIP_HANDLER, &VBLANK_HANDLER].map(|h| h.load(Relaxed));
    format!(
        "graphics: written to {:#x}, read to {:#x}, reference {:#x}, {} flips, handlers {handlers:x?}; next {}",
        at[0],
        at[1],
        at[2],
        FLIPS.load(Relaxed),
        near.join(" ")
    )
}

/// What the chip was told so far, which is all a drawing depends on besides memory.
pub struct State {
    /// By register number divided by 4.
    pub registers: Box<[u32; 0x4000]>,
    /// The vertex program memory, four words for each instruction.
    pub program: Box<[u32; 2048]>,
    pub constants: Box<[[f32; 4]; 512]>,
    /// What every vertex gets for an input that has no array.
    pub inputs: [[f32; 4]; 16],
    /// Set when the program or the constants change; the renderer clears them.
    pub program_changed: bool,
    pub constants_changed: bool,
}

impl State {
    pub fn get(&self, register: u32) -> u32 {
        self.registers[(register >> 2) as usize]
    }
    pub fn float(&self, register: u32) -> f32 {
        f32::from_bits(self.get(register))
    }
}

/// Runs of vertices between one "begin" and its "end".
#[derive(Default)]
pub struct Draw {
    pub primitive: u32,
    pub indexed: bool,
    /// First and count.
    pub runs: Vec<(u32, u32)>,
    /// Vertices written into the command stream itself, as they lie in memory.
    pub inline: Vec<u32>,
}

/// Turns what the chip is told into a picture. All calls come from the chip's thread, in the order of the commands.
pub trait Renderer: Send {
    fn clear(&mut self, s: &State, what: u32);
    fn draw(&mut self, s: &mut State, d: &Draw);
    /// Copies a rectangle, maybe to another size: the chip's 2D side.
    fn copy(&mut self, s: &State);
    /// The game says that textures in memory are not what they were.
    fn textures_changed(&mut self);
    /// Makes a buffer ready for the window.
    fn show(&mut self, b: Buffer);
    /// Puts what `show` made ready in the window: it is time. It stays for this many of the screen's pictures.
    fn present(&mut self, stays: u32);
    /// What cost time since this was last asked.
    fn costs(&mut self) -> Costs;
}

static RENDERER: Mutex<Option<Box<dyn Renderer>>> = Mutex::new(None);

/// Must come before the game starts. Without a renderer nothing is drawn, and the game runs all the same.
pub fn set_renderer(r: Box<dyn Renderer>) {
    *lock(&RENDERER) = Some(r);
}

/// The chip: its place in the command stream, and its state.
struct Chip {
    control: u32,
    back: Option<u32>,
    state: State,
    semaphore: u32,
    draw: Draw,
    renderer: Option<Box<dyn Renderer>>,
    /// When the last picture was shown, and how long the chip had nothing to do since.
    shown: Instant,
    rested: Duration,
    /// The vertical blank it was shown at.
    blank: u64,
}

impl Chip {
    fn new(control: u32) -> Self {
        let state = State {
            registers: Box::new([0; 0x4000]),
            program: Box::new([0; 2048]),
            constants: Box::new([[0.0; 4]; 512]),
            inputs: [[0.0, 0.0, 0.0, 1.0]; 16],
            program_changed: true,
            constants_changed: true,
        };
        let renderer = lock(&RENDERER).take();
        Self {
            control,
            back: None,
            state,
            semaphore: 0,
            draw: Draw::default(),
            renderer,
            shown: Instant::now(),
            rested: Duration::ZERO,
            blank: 0,
        }
    }

    fn run(&mut self) {
        let (put, get) = (atomic(self.control), atomic(self.control + 4));
        let mut idle = 0u32;
        loop {
            let at = u32::from_be(get.load(Relaxed));
            if u32::from_be(put.load(Acquire)) == at {
                idle += 1;
                let from = Instant::now();
                if idle < 200 {
                    std::hint::spin_loop();
                } else {
                    std::thread::sleep(Duration::from_micros(200));
                }
                self.rested += from.elapsed();
                continue;
            }
            idle = 0;
            let next = self.command(at);
            get.store(next.to_be(), Release);
        }
    }

    fn lost(&self, at: u32, what: &str) -> ! {
        report::log(&format!("STOPPED: the graphics commands at {at:#x}: {what}"));
        threads::list().iter().for_each(|t| eprintln!("  thread {t}"));
        std::process::exit(5)
    }

    /// Does the command at `at` and gives the place of the next.
    fn command(&mut self, at: u32) -> u32 {
        let Some(place) = main_address(at) else { self.lost(at, "that is not mapped memory") };
        let w: u32 = read(place);
        if w & 0xE000_0003 == 0x2000_0000 {
            return w & 0x1FFF_FFFC;
        }
        match w & 3 {
            1 => return w & !3,
            2 => {
                if self.back.replace(at + 4).is_some() {
                    self.lost(at, "a call inside a call");
                }
                return w & !3;
            }
            _ => {}
        }
        if w & 0xFFFF_0003 == 0x0002_0000 {
            return self.back.take().unwrap_or_else(|| self.lost(at, "a return without a call"));
        }
        let (count, register, same) = (w >> 18 & 0x7FF, w & 0xFFFC, w & 0x4000_0000 != 0);
        if w & 0xA003_0003 != 0 {
            self.lost(at, &format!("{w:08x} is no command"));
        }
        for n in 0..count {
            let p = main_address(at + 4 + n * 4).unwrap_or_else(|| self.lost(at, "its values are not mapped"));
            self.set(if same { register } else { register + n * 4 }, read(p));
        }
        at + 4 + count * 4
    }

    fn set(&mut self, register: u32, v: u32) {
        self.state.registers[(register >> 2) as usize & 0x3FFF] = v;
        let labels = setup().labels;
        match register {
            0x50 => atomic(self.control + 8).store(v.to_be(), Release),
            0x64 => self.semaphore = v,
            0x68 => {
                let word = atomic(labels + (self.semaphore & 0xFFC));
                let mut tries = 0u32;
                while word.load(Acquire) != v.to_be() {
                    tries += 1;
                    if tries > 200 {
                        std::thread::sleep(Duration::from_micros(100));
                    }
                }
            }
            0x6C => atomic(labels + (self.semaphore & 0xFFC)).store(v.to_be(), Release),
            // Written once all drawing before it is done; the first of the two swaps two of its bytes.
            0x1D70 => {
                let v = v & 0xFF00_FF00 | (v & 0xFF) << 16 | v >> 16 & 0xFF;
                self.label(labels, v);
            }
            0x1D74 => self.label(labels, v),
            0x1800 => {
                // Asked for in main memory, the game waits there until the last word is 0, as when the sun is in view.
                let at = match self.state.get(0x1A8) {
                    0xBAD6_8000 => main_address(0x0E00_0000 + (v & 0xF_FFF0)),
                    _ => Some(labels + REPORTS + (v & 0x7FF0)),
                };
                let Some(at) = at else {
                    self.once(register, "a report to main memory that is not mapped");
                    return;
                };
                write(at, system_time() * 1000);
                write(at + 8, 0u32);
                atomic(at + 12).store(0, Release);
            }
            FLIP => self.flip(v),
            _ => self.drawing(register, v),
        }
    }

    /// The registers drawing is made of. Those that only keep a value are not named here.
    fn drawing(&mut self, register: u32, v: u32) {
        let s = &mut self.state;
        match register {
            0x0B80..0x0C00 => {
                let (at, n) = (s.get(0x1E9C) as usize & 511, (register >> 2 & 3) as usize);
                s.program[at * 4 + n] = v;
                s.program_changed = true;
                if n == 3 {
                    s.registers[0x1E9C >> 2] = at as u32 + 1;
                }
            }
            0x1F00..0x1F80 => {
                let n = (register - 0x1F00) >> 2;
                let at = (s.get(0x1EFC) + n / 4) as usize & 511;
                s.constants[at][n as usize % 4] = f32::from_bits(v);
                s.constants_changed = true;
            }
            0x1C00..0x1D00 => {
                s.inputs[(register - 0x1C00) as usize / 16][(register >> 2 & 3) as usize] = f32::from_bits(v)
            }
            0x1500..0x1600 => {
                s.inputs[(register - 0x1500) as usize / 16][(register >> 2 & 3) as usize] = f32::from_bits(v)
            }
            0x1880..0x1900 => {
                let (n, high) = ((register - 0x1880) as usize / 8, register & 4 != 0);
                if high {
                    s.inputs[n][1] = f32::from_bits(v);
                } else {
                    s.inputs[n] = [f32::from_bits(v), 0.0, 0.0, 1.0];
                }
            }
            0x1940..0x1980 => {
                s.inputs[(register - 0x1940) as usize / 4] = v.to_le_bytes().map(|b| f32::from(b) / 255.0);
            }
            0x1808 if v != 0 => self.draw = Draw { primitive: v, ..Draw::default() },
            0x1808 => {
                let d = std::mem::take(&mut self.draw);
                if let Some(r) = &mut self.renderer
                    && !(d.runs.is_empty() && d.inline.is_empty())
                {
                    r.draw(&mut self.state, &d);
                }
            }
            0x1814 | 0x1824 => {
                self.draw.indexed = register == 0x1824;
                self.draw.runs.push((v & 0xFF_FFFF, (v >> 24) + 1));
            }
            0x1818 => self.draw.inline.push(v),
            0x180C | 0x1810 => self.once(register, "indices in the command stream are not drawn yet"),
            0x1D94 => {
                if let Some(r) = &mut self.renderer {
                    r.clear(&self.state, v);
                }
            }
            0x1FD8 => {
                if let Some(r) = &mut self.renderer {
                    r.textures_changed();
                }
            }
            0xC40C => {
                if let Some(r) = &mut self.renderer {
                    r.copy(&self.state);
                }
            }
            // Points of a picture in the commands themselves, which is how the game changes a shader's constants.
            0xA400..0xC000 => {
                let (at, size) = (s.get(0xA304), s.get(0xA30C) & 0xFFFF);
                let n = (register - 0xA400) >> 2;
                let (x, y) = ((at & 0xFFFF) + n % size.max(1), (at >> 16) + n / size.max(1));
                let location = s.get(0x6188) & 1;
                let to = address(location, s.get(0x630C) + y * (s.get(0x6304) >> 16) + x * 4);
                match to {
                    Some(to) if matches!(s.get(0x6300), 0xA | 0xB) => {
                        if n % size.max(1) < s.get(0xA308) & 0xFFFF {
                            write(to, v);
                        }
                    }
                    _ => self.once(0xA400, "a picture in the commands of another format or place"),
                }
            }
            0x2328 => self.once(register, "the memory copier is not used yet"),
            _ => {}
        }
    }

    /// Says once for each register that something is missing.
    fn once(&mut self, register: u32, what: &str) {
        static SAID: Mutex<Vec<u32>> = Mutex::new(Vec::new());
        let mut said = lock(&SAID);
        if !said.contains(&register) {
            said.push(register);
            report::log(&format!("graphics register {register:#x}: {what}"));
        }
    }

    fn label(&self, labels: u32, v: u32) {
        atomic(labels + (self.state.get(0x1D6C) & 0xFFC)).store(v.to_be(), Release);
    }

    /// Shows a buffer from the next vertical blank on.
    fn flip(&mut self, id: u32) {
        let buffers = if id & 0x100 != 0 { &SOURCES } else { &BUFFERS };
        let shown = lock(buffers)[id as usize & 7];
        if let Some(r) = &mut self.renderer {
            r.show(shown);
        }
        let beats = BEATS.get().expect("set up");
        let mut first = None;
        let from = Instant::now();
        let turn = TURN.load(Relaxed);
        let game = TOOK.load(Relaxed) as f32 / 1000.0;
        let blank = beats.until(0, |b| (*first.get_or_insert(b.blanks) != b.blanks).then_some(b.blanks)).unwrap_or(0);
        if let Some(r) = &mut self.renderer {
            r.present(crate::screen::stays());
        }
        let (now, rested) = (Instant::now(), std::mem::take(&mut self.rested) + from.elapsed());
        let apart = now.duration_since(std::mem::replace(&mut self.shown, now));
        let ms = |d: Duration| d.as_secs_f32() * 1000.0;
        let (apart, drawing) = (ms(apart), ms(apart.saturating_sub(rested)));
        let costs = self.renderer.as_mut().map(|r| r.costs()).unwrap_or_default();
        let missed = (blank - std::mem::replace(&mut self.blank, blank)).saturating_sub(1) as u32;
        if missed > 0 && machine::TRACE.load(Relaxed) > 0 {
            let ago = |t: u64| (system_time().saturating_sub(t)) as f32 / 1000.0;
            report::log(&format!(
                "late by {missed}: {apart:.1} ms, drawing {drawing:.1}, turn {game:.1}; ms ago: turn {:.1}, flip asked {:.1}, drawn {:.1}; {costs}",
                ago(turn),
                ago(ASKED.load(Relaxed)),
                ms(from.elapsed())
            ));
        }
        let (draws, programs, textures) = (costs.draws, costs.programs.0, costs.textures.0);
        pace::add(
            crate::game::loads(),
            pace::Shown { at: now, apart, game, drawing, missed, draws, programs, textures, card: costs.card },
        );
        LAST_FLIP.store(system_time(), Relaxed);
        FLIP_STATUS.store(0, Release);
        FLIPS.fetch_add(1, Relaxed);
        beats.change(|b| b.flips += 1);
    }
}
