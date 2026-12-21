//! The console's libraries, function by function.

use crate::error::*;
use crate::files;
use crate::guest::{atomic, give, read, text, write, write_text};
use crate::kernel::lock;
use crate::machine::{self, Call, machine};
use crate::syscalls::{a, system_time};
use crate::{gcm, io, network, report, rooms, saves, threads};
use fod_container::sfo::{Sfo, Value};
use fod_ppu::cpu::Cpu;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed, Release, SeqCst};
use std::sync::atomic::{AtomicBool, fence};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Names of what the game imports, for messages about those we do not have.
const NAMES: &str = include_str!("names.txt");

pub fn name_of(nid: u32) -> String {
    let name = NAMES.split_whitespace().find(|n| fod_container::image::nid(n) == nid);
    name.map_or(format!("{nid:#010x}"), Into::into)
}

pub fn all() -> impl Iterator<Item = (&'static str, Call)> {
    [SYSTEM, gcm::LIST, io::LIST, network::LIST, rooms::LIST, saves::LIST].into_iter().flatten().copied()
}

const SYSTEM: &[(&str, Call)] = &[
    ("sys_initialize_tls", |_| 0), // done before the program began
    ("sys_time_get_system_time", |_| system_time()),
    ("sys_process_exit", |c| report::end(c.gpr[3] as i32)),
    ("sys_prx_exitspawn_with_level", |_| 0), // unloads the modules; the process ends right after
    ("_sys_process_atexitspawn", |_| 0),
    ("_sys_process_at_Exitspawn", |_| 0),
    ("sys_ppu_thread_get_id", |c| {
        write(a(c, 0), u64::from(threads::me()));
        0
    }),
    ("sys_ppu_thread_create", |c| {
        let joinable = c.gpr[8] & 1 != 0;
        match threads::create(a(c, 1), c.gpr[5], a(c, 3), a(c, 4), joinable, &text(a(c, 6))) {
            Ok(id) => {
                write(a(c, 0), u64::from(id));
                0
            }
            Err(e) => e.into(),
        }
    }),
    ("sys_ppu_thread_exit", |c| threads::exit(c.gpr[3])),
    ("sys_ppu_thread_once", |c| {
        // 0: not run yet, 1: running, 2: done
        let control = atomic(a(c, 0));
        if control.compare_exchange(0, 1u32.to_be(), AcqRel, Acquire).is_ok() {
            let f = a(c, 1);
            machine::call(c, f, &[]);
            control.store(2u32.to_be(), Release);
        }
        while control.load(Acquire) == 1u32.to_be() {
            std::thread::yield_now();
        }
        0
    }),
    ("sys_lwmutex_create", |c| {
        let (m, attributes) = (a(c, 0), a(c, 1));
        write(m, FREE);
        write(m + 4, 0u32);
        write(m + 8, read::<u32>(attributes) | read::<u32>(attributes + 4));
        write(m + 12, 0u32);
        write(m + 16, m);
        write(m + 20, 0u32);
        0
    }),
    ("sys_lwmutex_destroy", |c| {
        if read::<u32>(a(c, 0)) != FREE {
            return EBUSY.into();
        }
        write(a(c, 0), GONE);
        0
    }),
    ("sys_lwmutex_lock", |c| light_lock(a(c, 0), c.gpr[4]).into()),
    ("sys_lwmutex_unlock", |c| light_unlock(a(c, 0)).into()),
    ("sys_prx_register_library", |_| 0), // modules are linked when the program is built
    ("sys_prx_load_module", |c| {
        let path = text(a(c, 0));
        let file = path.rsplit('/').next().unwrap_or(&path).to_ascii_lowercase();
        let file = file.split('.').next().unwrap_or(&file);
        let Some(n) = machine().images.iter().skip(1).position(|i| i.name.to_ascii_lowercase() == file) else {
            report::log(&format!("there is no module {path}"));
            return ENOENT.into();
        };
        machine::place(&machine().images[n + 1]);
        report::log(&format!("loaded {path}"));
        MODULES + n as u64 + 1
    }),
    ("sys_prx_start_module", |c| module(c, 0xBC9A_0086)),
    ("sys_prx_stop_module", |c| module(c, 0xAB77_9874)),
    ("sys_prx_unload_module", |_| 0),
    ("_sys_spu_printf_initialize", |_| 0),
    ("_sys_spu_printf_finalize", |_| 0),
    ("cellSysmoduleInitialize", |_| 0),
    ("cellSysmoduleLoadModule", |_| 0),
    ("cellSysmoduleUnloadModule", |_| 0),
    ("cellFsMkdir", files::make_folder),
    ("cellFsOpendir", files::open_folder),
    ("cellFsReaddir", files::read_folder),
    ("cellFsClosedir", files::close),
    ("SBCSstoUTF8s", |c| {
        // Source, its length, destination, its length, and which set of characters: only Latin-1 is asked for.
        if a(c, 4) != 5 {
            report::stop(c, "SBCSstoUTF8s with another set of characters");
        }
        let length = read::<u32>(a(c, 1)) as usize;
        let text: String = crate::guest::bytes(a(c, 0), length).iter().map(|&b| char::from(b)).collect();
        let room = read::<u32>(a(c, 3)) as usize;
        write(a(c, 3), text.len() as u32);
        if a(c, 2) == 0 {
            return 0;
        }
        if text.len() > room {
            return 3; // the destination is too small
        }
        crate::guest::bytes(a(c, 2), text.len()).copy_from_slice(text.as_bytes());
        0
    }),
    ("cellGameBootCheck", |c| {
        give(a(c, 0), 2u32); // from the hard disk
        give(a(c, 1), 0u32);
        if a(c, 2) != 0 {
            write(a(c, 2), 40u32 << 20); // KB free on the disk
            write(a(c, 2) + 4, 0u32);
            write(a(c, 2) + 8, 4u32);
        }
        if a(c, 3) != 0 {
            write_text(a(c, 3), 32, "NPUB30065");
        }
        0
    }),
    ("cellGameContentPermit", |c| {
        write_text(a(c, 0), 128, "/dev_hdd0/game/NPUB30065");
        write_text(a(c, 1), 128, "/dev_hdd0/game/NPUB30065/USRDIR");
        0
    }),
    ("cellGameGetParamString", |c| {
        let name = match a(c, 0) {
            0 | 1 => "TITLE",
            100 => "TITLE_ID",
            101 => "VERSION",
            106 => "APP_VER",
            _ => return 0x8002_CB07, // not a text we know
        };
        write_text(a(c, 1), a(c, 2) as usize, sfo().text(name).unwrap_or(""));
        0
    }),
    ("cellGameGetParamInt", |c| {
        let name = match a(c, 0) {
            102 => "PARENTAL_LEVEL",
            103 => "RESOLUTION",
            104 => "SOUND_FORMAT",
            _ => return 0x8002_CB07,
        };
        let Some(Value::Number(n)) = sfo().0.get(name) else { return 0x8002_CB07 };
        write(a(c, 1), *n);
        0
    }),
    // The console's own message boxes. Without a button they only say something until the game closes them.
    ("cellMsgDialogOpen2", |c| {
        let ask = match a(c, 0) & 0x70 {
            0 => Ask::Nothing,
            0x10 => Ask::YesOrNo,
            _ => Ask::Fine,
        };
        open_message(c, text(a(c, 1)), ask, (a(c, 2), c.gpr[6]))
    }),
    ("cellMsgDialogOpenErrorCode", |c| {
        let what = format!("An error has occurred. ({:08X})", a(c, 0));
        open_message(c, what, Ask::Fine, (a(c, 1), c.gpr[5]))
    }),
    ("cellMsgDialogClose", |_| {
        if close_message(u64::MAX) { 0 } else { 0x8002_B302 } // none is open
    }),
    ("cellSysutilRegisterCallback", |c| {
        lock(&CALLBACKS)[a(c, 0) as usize & 3] = (a(c, 1), c.gpr[5]);
        0
    }),
    ("cellSysutilUnregisterCallback", |c| {
        lock(&CALLBACKS)[a(c, 0) as usize & 3] = (0, 0);
        0
    }),
    ("cellSysutilCheckCallback", |c| {
        rooms::news(c);
        let events = std::mem::take(&mut *lock(&EVENTS));
        for e in events {
            e(c);
        }
        0
    }),
    ("cellSysutilGetSystemParamInt", |c| {
        let v: u32 = match a(c, 0) {
            0x111 => 1, // English (United States)
            0x112 => 1, // cross is "enter"
            0x114 => 1, // month last
            0x115 => 0,
            0x116 => 0, // time zone, as `sys_time_get_timezone` says
            0x117 => 0,
            0x121 => 0, // no parental control
            0x123 => 0,
            0x141 => 0,
            0x155 => 0,
            0x156 => 1, // vibration
            _ => return 0x8002_B102,
        };
        write(a(c, 1), v);
        0
    }),
    // Music from the console's own player: there is none.
    ("cellSysutilEnableBgmPlayback", |_| 0),
    ("cellSysutilGetBgmPlaybackStatus", |c| {
        crate::guest::bytes(a(c, 0), 32).fill(0);
        write(a(c, 0), 1u8); // stopped
        0
    }),
    ("cellVideoOutGetState", |c| {
        crate::guest::bytes(a(c, 2), 16).fill(0);
        // 720p, progressive, 16:9, 59.94 Hz.
        for (b, at) in [2u8, 2, 1, 2, 0, 0, 0, 1].into_iter().zip(a(c, 2) + 8..) {
            write(at, b);
        }
        0
    }),
    ("cellVideoOutGetResolution", |c| {
        let (w, h) = match a(c, 0) {
            1 => (1920u16, 1080u16),
            2 => (1280, 720),
            4 => (720, 480),
            5 => (720, 576),
            _ => return 0x8002_B222,
        };
        write(a(c, 1), w);
        write(a(c, 1) + 2, h);
        0
    }),
    ("cellVideoOutGetResolutionAvailability", |c| u64::from(a(c, 0) == 0 && a(c, 1) == 2)),
    ("cellVideoOutConfigure", |_| 0),
    ("cellVideoOutSetGamma", |_| 0),
    ("cellAudioOutGetSoundAvailability", |c| if a(c, 1) == 0 { 2 } else { 0 }),
    ("cellAudioOutConfigure", |_| 0),
    ("cellAudioOutSetCopyControl", |_| 0),
];

/// What the game's own description file says.
fn sfo() -> &'static Sfo {
    static SFO: OnceLock<Sfo> = OnceLock::new();
    SFO.get_or_init(|| {
        let file = std::fs::read(machine().game.join("PARAM.SFO")).unwrap_or_default();
        Sfo::parse(&file).unwrap_or_else(|_| Sfo(Default::default()))
    })
}

/// What a message wants of the player.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ask {
    /// It goes by itself.
    Nothing,
    /// To say that they read it.
    Fine,
    YesOrNo,
}

type Message = (String, Ask, (u32, u64));
/// The open message, and the function that hears of the answer with its word.
static MESSAGE: Mutex<Option<Message>> = Mutex::new(None);
static SHOWN: AtomicBool = AtomicBool::new(false);

fn open_message(c: &Cpu, what: String, ask: Ask, to: (u32, u64)) -> u64 {
    report::log(&format!("message: {what}"));
    *lock(&MESSAGE) = Some((what, ask, to));
    if !SHOWN.load(Relaxed) {
        match ask {
            Ask::Nothing => {}
            Ask::Fine => answer(true),
            Ask::YesOrNo => report::stop(c, "a question, and there is nothing to show it with"),
        }
    }
    0
}

fn close_message(answer: u64) -> bool {
    let Some((_, _, (f, data))) = lock(&MESSAGE).take() else { return false };
    if f != 0 {
        later(move |c| {
            machine::call(c, f, &[answer, data]);
        });
    }
    true
}

/// Somebody shows messages to the player, and gives their answers. Else they are only written down.
pub fn show_messages() {
    SHOWN.store(true, Relaxed);
}

/// The message to show now.
pub fn message() -> Option<(String, Ask)> {
    lock(&MESSAGE).as_ref().map(|m| (m.0.clone(), m.1))
}

/// The player's answer to it: yes, or that it is fine; or no.
pub fn answer(yes: bool) {
    close_message(if yes { 1 } else { 2 });
}

type Later = Box<dyn FnOnce(&mut Cpu) + Send>;
static CALLBACKS: Mutex<[(u32, u64); 4]> = Mutex::new([(0, 0); 4]);
static EVENTS: Mutex<Vec<Later>> = Mutex::new(Vec::new());

/// Runs `f` when the game next asks for news from the system.
pub fn later(f: impl FnOnce(&mut Cpu) + Send + 'static) {
    lock(&EVENTS).push(Box::new(f));
}

/// Tells the game's registered callbacks.
pub fn system_event(status: u64, value: u64) {
    later(move |c| {
        let callbacks = *lock(&CALLBACKS);
        for (f, data) in callbacks.into_iter().filter(|c| c.0 != 0) {
            machine::call(c, f, &[status, value, data]);
        }
    });
}

const MODULES: u64 = 0x2300_0000;

/// Runs a module's own start or stop function.
fn module(c: &mut Cpu, which: u32) -> u64 {
    let (n, count, data, result) = (c.gpr[3].wrapping_sub(MODULES) as usize, c.gpr[4], c.gpr[5], a(c, 3));
    let Some(image) = machine().images.get(n).filter(|_| n > 0) else { return ESRCH.into() };
    let own = image.exports.iter().find(|e| e.library.is_empty() && e.nid == which);
    let r = own.map_or(0, |e| machine::call(c, e.address, &[count, data]));
    give(result, r as u32);
    0
}

// The light mutex lies in the game's memory: owner, waiting, attributes, count, our number for it.
const FREE: u32 = 0xFFFF_FFFF;
const GONE: u32 = 0xFFFF_FFFE;
static WAITING: [(Mutex<()>, Condvar); 64] = [const { (Mutex::new(()), Condvar::new()) }; 64];

fn light_lock(m: u32, micros: u64) -> u32 {
    let (owner, me) = (atomic(m), threads::me());
    let now = u32::from_be(owner.load(Relaxed));
    if now == me {
        if read::<u32>(m + 8) & 0x10 == 0 {
            return EDEADLK;
        }
        write(m + 12, read::<u32>(m + 12) + 1);
        return OK;
    }
    let take = || owner.compare_exchange(FREE.to_be(), me.to_be(), AcqRel, Acquire).is_ok();
    if !take() {
        if u32::from_be(owner.load(Relaxed)) == GONE {
            return EINVAL;
        }
        let end = (micros != 0).then(|| Instant::now() + Duration::from_micros(micros));
        let (gate, changed) = &WAITING[(m >> 4) as usize % 64];
        let waiting = atomic(m + 4);
        // The number of those waiting is only changed with the gate held.
        let mut held = lock(gate);
        waiting.store((u32::from_be(waiting.load(Relaxed)) + 1).to_be(), Release);
        fence(SeqCst);
        let got = loop {
            if take() {
                break true;
            }
            if end.is_some_and(|e| Instant::now() >= e) {
                break false;
            }
            // `light_unlock` wakes us; the limit is only there for the caller's own.
            held = changed.wait_timeout(held, Duration::from_millis(20)).unwrap_or_else(PoisonError::into_inner).0;
        };
        waiting.store((u32::from_be(waiting.load(Relaxed)) - 1).to_be(), Release);
        if !got {
            return ETIMEDOUT;
        }
    }
    write(m + 12, 1u32);
    OK
}

fn light_unlock(m: u32) -> u32 {
    let owner = atomic(m);
    if u32::from_be(owner.load(Relaxed)) != threads::me() {
        return EPERM;
    }
    let count = read::<u32>(m + 12) - 1;
    write(m + 12, count);
    if count == 0 {
        owner.store(FREE.to_be(), Release);
        fence(SeqCst);
        if atomic(m + 4).load(Relaxed) != 0 {
            let (gate, changed) = &WAITING[(m >> 4) as usize % 64];
            drop(lock(gate));
            changed.notify_all();
        }
    }
    OK
}
