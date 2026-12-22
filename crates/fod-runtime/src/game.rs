//! What we know of this game itself: places in its main program, and what we do there.
//!
//! The addresses are those of the one version there is, which the exporter checks.

use crate::guest::{read, write, write_text};
use crate::kernel::lock;
use crate::machine::{self, small};
use crate::{pointer, report};
use fod_ppu::cpu::Cpu;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TOC: u32 = 0x47_F530;
/// Adds a line of text to the commands the game runs at the start of its next turn, as if typed in its console.
const ADD_COMMANDS: u32 = 0x5_F828;
/// Puts an event in the game's queue: time (0 is now), kind, two values, and the length and place of more data.
const ADD_EVENT: u32 = 0x17_F460;
const EVENT_KEY: u64 = 1;
const EVENT_MOUSE: u64 = 3;
/// `setjmp` and `longjmp`.
pub(crate) const SET_JUMP: u32 = 0x35_8D48;
pub(crate) const LONG_JUMP: u32 = 0x35_8E6C;

/// A part of the game that is loaded beside the main program.
pub(crate) struct Part {
    /// Where its image begins.
    pub image: u32,
    /// Where the main program keeps what it knows of it, or 0 while it is not loaded.
    pub at: u32,
}

/// The menus, what is seen of a match, and the match.
pub(crate) const PARTS: [Part; 3] = [
    Part { image: 0x200_0000, at: 0x16E_10F8 },
    Part { image: 0x240_0000, at: 0x16B_82C8 },
    Part { image: 0x2A0_0000, at: 0x9C_471C },
];
/// The one of them that runs now, as the main program sees it.
pub(crate) const PARTS_RUNNING: u32 = 0x9C_4730;

/// Works out the four planes at the sides of what the soldier sees. The game draws nothing that is beyond one.
pub(crate) const SIDES: u32 = 0x27_8D08;
/// Where the game keeps what it knows of the picture it draws.
const VIEW: u32 = 0x18E_121C;
/// Who takes the keys now, one bit for each: the console, the menus, the message line, the game's own panels.
const KEYS_GO_TO: u32 = 0x140_2954;

/// What the soldier does, with these bits while they are at a gun that stands on the ground.
const SOLDIER: u32 = 0x12D_56D4;
const AT_GUN: u32 = 0xC000;

static WAITING: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static KEYS: Mutex<Vec<(u8, bool)>> = Mutex::new(Vec::new());
static MOVED: Mutex<Mouse> = Mutex::new(Mouse::new());
/// Parts of a step the game has not been told of yet.
static REST: Mutex<(f64, f64)> = Mutex::new((0.0, 0.0));
/// When the last turn began.
pub(crate) static TURN: AtomicU64 = AtomicU64::new(0);
/// The game's `sensitivity`, as we set it.
static SPEED: AtomicU64 = AtomicU64::new(0);
/// How much of the window's width and height the console's picture takes, as the bits of two numbers.
static PART: [AtomicU32; 2] = [const { AtomicU32::new(0x3F80_0000) }; 2];
static MENU: AtomicBool = AtomicBool::new(true);

/// The game's own numbers for keys that are no letter.
pub mod key {
    pub const TAB: u8 = 9;
    pub const SPACE: u8 = 32;
    pub const CTRL: u8 = 159;
    pub const SHIFT: u8 = 160;
    pub const F1: u8 = 167;
    pub const F2: u8 = 168;
    pub const MOUSE1: u8 = 200;
    pub const MOUSE2: u8 = 201;
    pub const MOUSE3: u8 = 202;
    pub const WHEEL_DOWN: u8 = 205;
    pub const WHEEL_UP: u8 = 206;
}

/// Lets the game run a command of its console soon. May come from any thread.
pub fn command(text: impl Into<String>) {
    lock(&WAITING).push_back(text.into());
}

/// A key of the keyboard or the mouse went down or up. The game does what its `bind` command says for it.
pub fn press(key: u8, down: bool) {
    lock(&KEYS).push((key, down));
}

/// While it loads a map the game takes no turns, but shows a picture for each thing it has read, and waits for it.
pub fn loads() -> bool {
    crate::syscalls::system_time().saturating_sub(TURN.load(Relaxed)) > 250_000
}

/// The mouse moved, in its own steps.
pub fn mouse(x: f64, y: f64) {
    crate::pace::moved();
    lock(&MOVED).moved((x, y), Instant::now());
}

/// The game is told of this many steps for each one of the mouse's, and to turn that much less for each: so it can turn
/// by parts of a step too.
const FINE: f64 = 8.0;

/// What the mouse did, by time. Many tell of it only 125 times a second: of 120 pictures most would then get one of
/// these, but some none and some two. So each counts for all the time since the one before.
struct Mouse {
    /// From when to when, and how far.
    moves: VecDeque<(Instant, Instant, (f64, f64))>,
    last: Option<Instant>,
    /// Seconds between the last ones.
    apart: VecDeque<f64>,
}

impl Mouse {
    const fn new() -> Self {
        Self { moves: VecDeque::new(), last: None, apart: VecDeque::new() }
    }

    /// The usual time between two of them.
    fn usual(&self) -> Duration {
        let mut all: Vec<_> = self.apart.iter().copied().collect();
        all.sort_by(f64::total_cmp);
        Duration::from_secs_f64(all.get(all.len() / 2).copied().unwrap_or(0.001))
    }

    fn moved(&mut self, by: (f64, f64), now: Instant) {
        // After a rest it tells of the last moment only.
        let since = self.last.replace(now).map(|l| now - l).filter(|s| *s < Duration::from_millis(20));
        if let Some(s) = since {
            if self.apart.len() == 31 {
                self.apart.pop_front();
            }
            self.apart.push_back(s.as_secs_f64());
        }
        // Those that come in a bunch belong to the same time.
        let long = since.map_or_else(|| self.usual(), |s| s.max(Duration::from_micros(50)));
        self.moves.push_back((now - long, now, by));
    }

    /// How far it has gone since this was last asked. That is late by the time between two of its reports, as we cannot
    /// know what it does now.
    fn take(&mut self, now: Instant) -> (f64, f64) {
        let until = now - self.usual();
        let mut sum = (0.0, 0.0);
        while let Some((from, to, by)) = self.moves.front_mut() {
            if *from >= until {
                break;
            }
            let part = ((until - *from).as_secs_f64() / (*to - *from).as_secs_f64()).min(1.0);
            let some = (by.0 * part, by.1 * part);
            sum = (sum.0 + some.0, sum.1 + some.1);
            if *to <= until {
                self.moves.pop_front();
                continue;
            }
            *by = (by.0 - some.0, by.1 - some.1);
            *from = until;
            break;
        }
        sum
    }
}

/// Whether a menu has the keys, and not the soldier.
pub fn menu() -> bool {
    MENU.load(Relaxed)
}

/// How fast the mouse turns the soldier: 1 is the game's own speed, a full turn in about 3,300 of its steps.
pub fn set_mouse_speed(speed: f64) {
    let speed = (speed * 5.0).clamp(0.001, 50.0);
    SPEED.store(speed.to_bits(), Relaxed);
    command(format!("set sensitivity {:.6}", speed / FINE));
}

/// Says how much of the window's width and height the console's picture takes, if the window shows more of the world.
pub fn set_part(part: [f32; 2]) {
    PART.iter().zip(part).for_each(|(p, v)| p.store(v.to_bits(), Relaxed));
}

/// The game's own function for `SIDES`, but for the whole window. Without that, what stands in the part that the
/// console does not show would be missing.
pub(crate) extern "sysv64" fn sides(_: *mut Cpu) {
    let number = |at: u32| f32::from_bits(read(VIEW + at));
    let three = |at: u32| [0, 4, 8].map(|n| number(at + n));
    let from = three(1552);
    let ways = [1564, 1576, 1588].map(three);
    let mut out = VIEW + 2008;
    for (n, part) in PART.iter().enumerate() {
        let angle = number(1864 + n as u32 * 4);
        let normals = around(angle, f32::from_bits(part.load(Relaxed)), ways[0], ways[n + 1]);
        for normal in normals {
            let far: f32 = normal.iter().zip(from).map(|(a, b)| a * b).sum();
            for (k, v) in normal.into_iter().chain([far]).enumerate() {
                write(out + k as u32 * 4, v.to_bits());
            }
            // Its kind, "any direction", and which of its numbers are less than nothing.
            write(out + 16, 3u8);
            write(out + 17, (0..3).fold(0u8, |b, k| b | u8::from(normal[k] < 0.0) << k));
            out += 20;
        }
    }
}

/// The planes on both sides of a view of `angle` degrees, of which a picture shows `part`: each looks inwards.
fn around(angle: f32, part: f32, ahead: [f32; 3], across: [f32; 3]) -> [[f32; 3]; 2] {
    let half = ((angle.to_radians() / 2.0).tan() / part).atan();
    let (sin, cos) = half.sin_cos();
    [cos, -cos].map(|c| std::array::from_fn(|k| sin * ahead[k] + c * across[k]))
}

/// Calls a function of the game with its module's R2, in the middle of a call of the game's, which gets its registers
/// back.
pub(crate) fn call(c: &mut Cpu, function: u32, toc: u32, with: &[u64]) -> u64 {
    static DESCRIPTOR: OnceLock<u32> = OnceLock::new();
    let at = *DESCRIPTOR.get_or_init(|| small(8));
    write(at, function);
    write(at + 4, toc);
    let before = c.clone();
    machine::call(c, at, with);
    let result = c.gpr[3];
    *c = before;
    result
}

/// Something of ours to do in every turn of the game's main thread.
pub type EachTurn = Box<dyn Fn() + Send + Sync>;
static EACH_TURN: OnceLock<EachTurn> = OnceLock::new();

/// Once, before the game starts.
pub fn each_turn(work: EachTurn) {
    let _ = EACH_TURN.set(work);
}

/// Called by the game's main thread once for each of its turns.
pub(crate) fn turn(c: &mut Cpu) {
    static ROOM: OnceLock<u32> = OnceLock::new();
    const SIZE: u32 = 1024;
    TURN.store(crate::syscalls::system_time(), Relaxed);
    let keys = read::<u32>(KEYS_GO_TO);
    MENU.store(keys & 0xF != 0, Relaxed);
    pointer::turn(c, keys & 2 != 0);
    while let Some(text) = { lock(&WAITING).pop_front() } {
        let at = *ROOM.get_or_init(|| small(SIZE));
        report::log(&format!("command: {text}"));
        write_text(at, SIZE as usize, &format!("{text}\n"));
        call(c, ADD_COMMANDS, TOC, &[at.into()]);
    }
    let keys = std::mem::take(&mut *lock(&KEYS));
    for (key, down) in keys {
        call(c, ADD_EVENT, TOC, &[0, EVENT_KEY, key.into(), down.into(), 0, 0]);
    }
    let whole = {
        // At a gun the game does not look at `sensitivity`, and doubles the steps.
        let at_gun = read::<u32>(SOLDIER) & AT_GUN != 0;
        let part = if at_gun { f64::from_bits(SPEED.load(Relaxed)) / 2.0 } else { FINE };
        let new = lock(&MOVED).take(Instant::now());
        let mut m = lock(&REST);
        *m = (m.0 + new.0 * part, m.1 + new.1 * part);
        let whole = (m.0.trunc(), m.1.trunc());
        *m = (m.0 - whole.0, m.1 - whole.1);
        whole
    };
    if whole != (0.0, 0.0) {
        call(c, ADD_EVENT, TOC, &[0, EVENT_MOUSE, whole.0 as i64 as u64, whole.1 as i64 as u64, 0, 0]);
    }
    if let Some(work) = EACH_TURN.get() {
        crate::calls::waiting(c, work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What each picture gets of a mouse that moves evenly and tells of it `reports` times a second.
    fn told(reports: f64, step: f64) -> Vec<f64> {
        let start = Instant::now();
        let at = |s: f64| start + Duration::from_secs_f64(s);
        let (mut m, mut n) = (Mouse::new(), 1);
        let mut out = Vec::new();
        for picture in 1..=240 {
            let now = f64::from(picture) / 120.0;
            while f64::from(n) / reports <= now {
                m.moved((step, 0.0), at(f64::from(n) / reports));
                n += 1;
            }
            out.push(m.take(at(now)).0);
        }
        out
    }

    #[test]
    fn a_slow_mouse_turns_evenly() {
        for reports in [125.0, 133.0, 500.0, 1000.0] {
            // 960 steps a second are 8 for each picture.
            let got = told(reports, 960.0 / reports);
            assert!(got[30..].iter().all(|g| (g - 8.0).abs() < 0.05), "{reports}: {got:?}");
        }
    }

    #[test]
    fn nothing_the_mouse_did_is_lost() {
        let start = Instant::now();
        let at = |ms: f64| start + Duration::from_secs_f64(ms / 1000.0);
        let mut m = Mouse::new();
        let mut sum = 0.0;
        for (n, ms) in [0.0, 1.0, 1.0, 9.0, 300.0, 308.0, 309.0].into_iter().enumerate() {
            m.moved((n as f64 + 1.0, 0.0), at(ms));
            sum += m.take(at(ms + 0.5)).0;
        }
        sum += m.take(at(400.0)).0;
        assert!((sum - 28.0).abs() < 1e-9, "{sum}");
        assert_eq!(m.take(at(500.0)), (0.0, 0.0));
    }

    #[test]
    fn the_sides_open_with_the_window() {
        let (ahead, left) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        // 90 degrees: a point is inside up to as far to the side as it is ahead.
        let inside = |planes: [[f32; 3]; 2], p: [f32; 3]| {
            planes.iter().all(|n| n.iter().zip(p).map(|(a, b)| a * b).sum::<f32>() > 0.0)
        };
        let usual = around(90.0, 1.0, ahead, left);
        assert!(inside(usual, [1.0, 0.99, 0.0]) && inside(usual, [1.0, -0.99, 0.0]));
        assert!(!inside(usual, [1.0, 1.01, 0.0]) && !inside(usual, [1.0, -1.01, 0.0]));
        // The console's picture is half as wide as the window, so that shows twice as far to the sides.
        let wide = around(90.0, 0.5, ahead, left);
        assert!(inside(wide, [1.0, 1.99, 0.0]) && !inside(wide, [1.0, 2.01, 0.0]));
        assert!(inside(wide, [1.0, -1.99, 0.0]) && !inside(wide, [1.0, -2.01, 0.0]));
    }
}
