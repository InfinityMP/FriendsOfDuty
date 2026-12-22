//! The program in memory, and the ways between it and us.

use crate::guest::{read, write};
use crate::{guest, libraries, report, syscalls, threads};
use fod_codegen::Host;
use fod_codegen::file::Stored;
use fod_codegen::run::{Loaded, Memory};
use fod_container::image::{Image, nid};
use fod_ppu::cpu::Cpu;
use fod_ppu::interp::{Next, Raw, step};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

/// A function of ours the game can call. Arguments are in `gpr[3..]`; the answer goes to `gpr[3]`.
pub type Call = fn(&mut Cpu) -> u64;

pub struct Import {
    pub name: String,
    pub call: Option<Call>,
}

pub struct Machine {
    pub memory: Memory,
    pub loaded: Loaded,
    pub host: Host,
    pub images: Vec<Image>,
    pub imports: Vec<Import>,
    /// The folder the exporter made (its `game/`), and the player's own, where the game writes.
    pub game: PathBuf,
    pub user: PathBuf,
    pub packs: Vec<Pack>,
}

/// An archive of files that is not among the game's own, and is shown to the game as if it were.
#[derive(Clone, Debug)]
pub struct Pack {
    /// Its name in the game's `main` folder. Of two files with one name the game takes the one in the archive that comes
    /// later in the alphabet; those that begin with `localized_` count least.
    pub name: String,
    pub path: PathBuf,
}

/// What mods add to the game before it starts.
#[derive(Default)]
pub struct More {
    pub packs: Vec<Pack>,
    pub hooks: Vec<crate::hooks::Request>,
}

// SAFETY: the pointers in `host` are to code and to the table of `loaded`, which never change.
unsafe impl Send for Machine {}
// SAFETY: as above.
unsafe impl Sync for Machine {}

static MACHINE: OnceLock<Machine> = OnceLock::new();

pub fn machine() -> &'static Machine {
    MACHINE.get().expect("the machine is started first")
}

pub fn try_machine() -> Option<&'static Machine> {
    MACHINE.get()
}

/// Our own functions as the game sees them: descriptors here, "code" addresses above, where no code is.
const DESCRIPTORS: u32 = 0x0FFE_0000;
const OURS: u32 = 0x0FFF_0000;
static OWN: Mutex<Vec<(&'static str, Call)>> = Mutex::new(Vec::new());

/// Gives the game a function pointer to one of our functions.
pub fn own_function(name: &'static str, call: Call) -> u32 {
    let mut own = crate::kernel::lock(&OWN);
    let n = own.iter().position(|o| o.0 == name).unwrap_or_else(|| {
        own.push((name, call));
        own.len() - 1
    }) as u32;
    write(DESCRIPTORS + n * 8, OURS + n * 4);
    write(DESCRIPTORS + n * 8 + 4, 0u32);
    DESCRIPTORS + n * 8
}

/// Memory the game asks for, by region: the kernel gives it out in pieces of 64 KiB or 1 MiB.
pub struct Region {
    from: u32,
    to: u32,
    used: Mutex<BTreeMap<u32, u32>>,
}

pub static HEAP: Region = Region { from: 0x2000_0000, to: 0x3D00_0000, used: Mutex::new(BTreeMap::new()) };
pub static STACKS: Region = Region { from: 0xD000_0000, to: 0xDFFF_0000, used: Mutex::new(BTreeMap::new()) };
/// What our side needs in the game's memory.
pub static SYSTEM: Region = Region { from: 0x4000_0000, to: 0x4FFF_0000, used: Mutex::new(BTreeMap::new()) };

impl Region {
    pub fn take(&self, size: u32, align: u32) -> Option<u32> {
        let size = size.max(1).checked_next_multiple_of(0x1_0000)?;
        let mut used = crate::kernel::lock(&self.used);
        let mut at = self.from.next_multiple_of(align);
        for (&start, &len) in used.iter() {
            if start >= at && start - at >= size {
                break;
            }
            at = at.max((start + len).next_multiple_of(align));
        }
        if at.checked_add(size)? > self.to {
            return None;
        }
        // Opening again may make watched pages writable without telling: they are said to be written first.
        crate::watch::open(at, size);
        machine().memory.open(at, size).ok()?;
        guest::bytes(at, size as usize).fill(0);
        used.insert(at, size);
        Some(at)
    }

    pub fn free(&self, at: u32) -> bool {
        crate::kernel::lock(&self.used).remove(&at).is_some()
    }

    pub fn total(&self) -> u32 {
        crate::kernel::lock(&self.used).values().sum()
    }
}

/// Small things of ours in the game's memory, for good.
pub fn small(size: u32) -> u32 {
    static NOW: Mutex<(u32, u32)> = Mutex::new((0, 0));
    let mut now = crate::kernel::lock(&NOW);
    let size = size.next_multiple_of(16);
    if now.1 < size {
        let room = size.max(0x1_0000);
        *now = (SYSTEM.take(room, 0x1_0000).expect("room for our own data"), room.next_multiple_of(0x1_0000));
    }
    let at = now.0;
    *now = (at + size, now.1 - size);
    at
}

pub fn start(stored: Stored, game: PathBuf, user: PathBuf, more: More) -> Result<(), Box<dyn std::error::Error>> {
    let mut loaded = Loaded::new(&stored.program)?;
    loaded.replace_jumps(crate::game::SET_JUMP, crate::game::LONG_JUMP)?;
    loaded.replace(crate::game::SIDES, crate::game::sides)?;
    crate::hooks::install(&mut loaded, more.hooks)?;
    let memory = Memory::new()?;
    guest::set_start(memory.start());
    for i in &stored.images {
        memory.open(i.base, i.end() - i.base)?;
    }
    memory.open(DESCRIPTORS, 0x1_0000)?;
    let known: HashMap<u32, (&str, Call)> = libraries::all().map(|(name, call)| (nid(name), (name, call))).collect();
    let import = |i: &fod_container::image::Import| match known.get(&i.nid) {
        Some((name, call)) => Import { name: (*name).into(), call: Some(*call) },
        None => Import { name: format!("{}:{}", i.library, libraries::name_of(i.nid)), call: None },
    };
    let imports = stored.images.iter().flat_map(|i| &i.imports).map(import).collect();
    let host = Host { functions: loaded.table(), interpret, system_call, import: call_import, unknown };
    let m = Machine { memory, loaded, host, images: stored.images, imports, game, user, packs: more.packs };
    MACHINE.set(m).map_err(|_| "a game is already running in this process")?;
    report::watch_for_faults();
    place(&machine().images[0]);
    Ok(())
}

/// Puts an image into memory as it is before its first instruction.
pub fn place(i: &Image) {
    guest::bytes(i.base, i.memory.len()).copy_from_slice(&i.memory);
}

/// Runs the main program to its end, on the calling thread.
pub fn run(arguments: &[&str]) -> ! {
    crate::calls::set_main();
    let image = &machine().images[0];
    let mut c = threads::first(image.tls);
    // The arguments: 8-byte pointers, then the texts.
    let block = small(0x1000);
    let mut at = block + 8 * (arguments.len() as u32 + 2);
    for (n, a) in arguments.iter().enumerate() {
        write(block + n as u32 * 8, u64::from(at));
        guest::write_text(at, a.len() + 1, a);
        at += a.len() as u32 + 1;
    }
    let nothing = block + 8 * arguments.len() as u32;
    let tls = image.tls.unwrap_or(fod_container::image::Tls { address: 0, file_size: 0, size: 0 });
    let given = [arguments.len() as u32, block, nothing, 0, threads::me(), tls.address, tls.file_size, tls.size];
    given.iter().zip(3..).for_each(|(&v, r)| c.gpr[r] = v.into());
    c.gpr[12] = 0x10_0000;
    call_at(&mut c, read(image.entry), read(image.entry + 4));
    report::end(c.gpr[3] as i32)
}

fn call_at(c: &mut Cpu, code: u32, toc: u32) {
    c.gpr[2] = toc.into();
    // SAFETY: `memory` and `host` are the machine's, set in `threads::cpu`.
    unsafe { machine().loaded.call(c, code) };
}

/// Calls a function of the game, given its descriptor, from inside one of ours.
pub fn call(c: &mut Cpu, descriptor: u32, arguments: &[u64]) -> u64 {
    let (sp, toc, lr, ctr) = (c.gpr[1], c.gpr[2], c.lr, c.ctr);
    // A frame of our own, so the caller's saved words stay as they are.
    c.gpr[1] = sp - 0x100;
    write(c.gpr[1] as u32, sp);
    write(c.gpr[1] as u32 + 0x10, lr);
    arguments.iter().zip(3..).for_each(|(&v, r)| c.gpr[r] = v);
    call_at(c, read(descriptor), read(descriptor + 4));
    (c.gpr[1], c.gpr[2], c.lr, c.ctr) = (sp, toc, lr, ctr);
    c.gpr[3]
}

/// The last thing each thread asked of us, for reports: a number of an import, or a system call with the top bit.
fn note(what: u32) {
    threads::last().store(what, Ordering::Relaxed);
}

pub fn describe(what: u32) -> String {
    match what {
        u32::MAX => "nothing yet".into(),
        w if w & 0x8000_0000 != 0 => format!("system call {}", w & 0x7FFF_FFFF),
        w => machine().imports.get(w as usize).map_or("?".into(), |i| i.name.clone()),
    }
}

/// Asked all the time, and of no interest.
const QUIET: [&str; 14] = [
    "sys_lwmutex",
    "sys_time_get_system_time",
    "sys_ppu_thread_get_id",
    "cellGcmGetControlRegister",
    "cellGcmAddressToOffset",
    "cellGcmGetLabelAddress",
    "cellSysutilCheckCallback",
    "recvfrom",
    "cellGcmGetReportDataLocation",
    "_cellGcmSetFlipCommand",
    "cellAudioGetPortConfig",
    "cellPadGet",
    "sceNpBasicSetPresenceDetails",
    "SBCSstoUTF8s",
];

pub static TRACE: AtomicU32 = AtomicU32::new(0);

fn trace(c: &Cpu, name: &str, given: [u64; 6], quiet: bool) {
    let level = TRACE.load(Ordering::Relaxed);
    if level > 1 || level == 1 && !quiet {
        let given: Vec<_> = given.iter().map(|v| format!("{v:x}")).collect();
        report::log(&format!("{name}({}) = {:x} from {:x}", given.join(", "), c.gpr[3], c.lr));
    }
}

unsafe extern "C" fn call_import(cpu: *mut Cpu, index: u32) {
    // SAFETY: generated code passes its own thread's register block.
    let c = unsafe { &mut *cpu };
    note(index);
    let i = &machine().imports[index as usize];
    let Some(call) = i.call else { report::missing(c, &i.name) };
    let given = std::array::from_fn(|n| c.gpr[3 + n]);
    c.gpr[3] = call(c);
    trace(c, &i.name, given, QUIET.iter().any(|q| i.name.starts_with(q)));
}

unsafe extern "C" fn system_call(cpu: *mut Cpu) {
    // SAFETY: as above.
    let c = unsafe { &mut *cpu };
    let number = c.gpr[11] as u32;
    note(number | 0x8000_0000);
    let Some((name, call)) = syscalls::find(number) else { report::missing(c, &format!("system call {number}")) };
    let given = std::array::from_fn(|n| c.gpr[3 + n]);
    c.gpr[3] = call(c);
    trace(c, name, given, matches!(number, 43 | 90..=110 | 128..=138 | 141..=147 | 403 | 801..=804 | 818));
}

unsafe extern "C" fn interpret(cpu: *mut Cpu, raw: u32, at: u32) {
    // SAFETY: as above, and `memory` is the game's.
    let c = unsafe { &mut *cpu };
    // SAFETY: as above.
    let mut memory = unsafe { Raw::new(c.memory) };
    match step(c, &mut memory, at, raw) {
        Ok(Next::Following) => {}
        other => report::stop(c, &format!("the instruction {raw:08x} at {at:#x}: {other:?}")),
    }
}

unsafe extern "C" fn unknown(cpu: *mut Cpu) {
    // SAFETY: as above.
    let c = unsafe { &mut *cpu };
    let at = c.ctr as u32;
    let own = crate::kernel::lock(&OWN).get((at.wrapping_sub(OURS) / 4) as usize).copied();
    match own {
        Some((name, call)) if at >= OURS => {
            let given = std::array::from_fn(|n| c.gpr[3 + n]);
            c.gpr[3] = crate::calls::waiting(cpu, || call(c));
            trace(c, name, given, true);
        }
        _ => report::stop(c, &format!("a call to {at:#x}, where no function is")),
    }
}
