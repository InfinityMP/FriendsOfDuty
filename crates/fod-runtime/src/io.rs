//! Controllers and sound.

use crate::guest::{bytes, read, write};
use crate::kernel::lock;
use crate::machine::{Call, SYSTEM, small};
use crate::report;
use crate::syscalls::a;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const LIST: &[(&str, Call)] = &[
    ("cellPadInit", |_| 0),
    ("cellPadEnd", |_| 0),
    ("cellPadGetInfo2", |c| {
        crate::game::turn(c);
        let at = a(c, 0);
        bytes(at, 124).fill(0);
        write(at, 7u32); // most at once
        write(at + 4, 1u32); // now
        // The first is connected, and the first time it is asked about, that is news. The game waits for both.
        write(at + 12, if TOLD.swap(true, Relaxed) { 1u32 } else { 3 });
        write(at + 12 + 56, 0x1Fu32); // what it can do: all a DualShock 3 can
        0
    }),
    ("cellPadGetData", |c| {
        let (port, at) = (a(c, 0), a(c, 1));
        if port != 0 {
            return 0x8012_1107; // no such device
        }
        bytes(at, 132).fill(0);
        write(at, 24u32);
        let pad = *lock(&PAD);
        let mouse = crate::pointer::held().to_le_bytes();
        let buttons = [pad.buttons[0] | mouse[0], pad.buttons[1] | mouse[1]];
        let analog = [0, 0, buttons[0], buttons[1], pad.sticks[0], pad.sticks[1], pad.sticks[2], pad.sticks[3]];
        analog.into_iter().zip((at + 4..).step_by(2)).for_each(|(v, at)| write(at, u16::from(v)));
        0
    }),
    ("cellAudioInit", |_| {
        std::thread::Builder::new().name("sound".into()).spawn(clock).expect("a thread");
        0
    }),
    ("cellAudioPortOpen", |c| {
        let at = a(c, 0);
        let (channels, blocks) = (read::<u64>(at) as u32, read::<u64>(at + 8) as u32);
        if !matches!(channels, 2 | 8) || !matches!(blocks, 8 | 16 | 32) {
            return PARAMETER;
        }
        let mut ports = lock(&PORTS);
        let Some(n) = ports.iter().position(Option::is_none) else { return 0x8031_0705 };
        let size = channels * blocks * 256 * 4;
        let Some(memory) = SYSTEM.take(size, 0x1_0000) else { return 0x8031_070B };
        report::log(&format!("sound port {n}: {channels} channels, {blocks} blocks"));
        ports[n] = Some(Port { channels, blocks, size, memory, index: small(8), running: false });
        write(a(c, 1), n as u32);
        0
    }),
    ("cellAudioGetPortConfig", |c| {
        let ports = lock(&PORTS);
        let Some(Some(p)) = ports.get(a(c, 0) as usize) else { return PARAMETER };
        let at = a(c, 1);
        write(at, p.index);
        write(at + 4, if p.running { 2u32 } else { 1 });
        write(at + 8, u64::from(p.channels));
        write(at + 16, u64::from(p.blocks));
        write(at + 24, p.size);
        write(at + 28, p.memory);
        0
    }),
    ("cellAudioPortStart", |c| set_running(a(c, 0), true)),
    ("cellAudioPortStop", |c| set_running(a(c, 0), false)),
    ("cellAudioPortClose", |c| {
        let mut ports = lock(&PORTS);
        let Some(p) = ports.get_mut(a(c, 0) as usize).and_then(Option::take) else { return PARAMETER };
        SYSTEM.free(p.memory);
        0
    }),
];

static TOLD: AtomicBool = AtomicBool::new(false);

const PARAMETER: u64 = 0x8031_0704;

/// A controller as the console reports it: the two bytes of buttons, then right and left stick (x, y).
#[derive(Clone, Copy)]
pub struct Pad {
    pub buttons: [u8; 2],
    pub sticks: [u8; 4],
}

pub static PAD: Mutex<Pad> = Mutex::new(Pad { buttons: [0; 2], sticks: [128; 4] });

struct Port {
    channels: u32,
    blocks: u32,
    size: u32,
    memory: u32,
    /// Where the block being played is told.
    index: u32,
    running: bool,
}

static PORTS: Mutex<[Option<Port>; 8]> = Mutex::new([const { None }; 8]);

fn set_running(n: u32, running: bool) -> u64 {
    let mut ports = lock(&PORTS);
    let Some(Some(p)) = ports.get_mut(n as usize) else { return PARAMETER };
    p.running = running;
    0
}

/// Where sound goes: two channels, 48,000 samples a second.
pub trait Speaker: Send {
    /// Samples it has not played yet, and how many there should be.
    fn waiting(&self) -> usize;
    fn enough(&self) -> usize;
    fn play(&mut self, block: &[[f32; 2]]);
}

static SPEAKER: Mutex<Option<Box<dyn Speaker>>> = Mutex::new(None);

/// Must come before the game starts. Without it the game plays to nobody.
pub fn set_speaker(s: Box<dyn Speaker>) {
    *lock(&SPEAKER) = Some(s);
}

/// Plays a block of 256 samples every 5.33 ms, by the speakers' own clock if there are any.
fn clock() {
    let mut speaker = lock(&SPEAKER).take();
    let block = Duration::from_nanos(256 * 1_000_000_000 / 48_000);
    let mut due = Instant::now();
    loop {
        match &speaker {
            // Speakers that stop asking must not stop the game.
            Some(s) => {
                let late = Instant::now() + Duration::from_millis(50);
                while s.waiting() > s.enough() && Instant::now() < late {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            None => {
                due += block;
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
        }
        let mut sum = [[0.0f32; 2]; 256];
        for p in lock(&PORTS).iter().flatten().filter(|p| p.running) {
            let now = read::<u64>(p.index);
            p.add(now as u32, &mut sum);
            write(p.index, (now + 1) % u64::from(p.blocks));
        }
        if let Some(s) = &mut speaker
            && s.waiting() <= s.enough() + 4096
        {
            s.play(&sum);
        }
    }
}

impl Port {
    /// Adds a block to what is played. Eight channels are front left and right, middle, bass, and two pairs behind.
    fn add(&self, block: u32, to: &mut [[f32; 2]; 256]) {
        let channels = self.channels as usize;
        let size = channels * 256 * 4;
        let from = bytes(self.memory + block * size as u32, size);
        for (to, from) in to.iter_mut().zip(from.chunks_exact(channels * 4)) {
            let v = |n: usize| f32::from_be_bytes([from[n * 4], from[n * 4 + 1], from[n * 4 + 2], from[n * 4 + 3]]);
            if channels == 2 {
                *to = [to[0] + v(0), to[1] + v(1)];
            } else {
                let middle = (v(2) + v(3)) * 0.707;
                to[0] += v(0) + middle + (v(4) + v(6)) * 0.707;
                to[1] += v(1) + middle + (v(5) + v(7)) * 0.707;
            }
        }
    }
}
