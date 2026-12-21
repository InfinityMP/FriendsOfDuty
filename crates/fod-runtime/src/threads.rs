//! The game's threads, each a thread of this computer.

use crate::error::*;
use crate::guest::{self, write};
use crate::kernel::{Wait, lock, number};
use crate::machine::{self, STACKS, SYSTEM, describe, machine};
use crate::report;
use fod_container::image::Tls;
use fod_ppu::cpu::Cpu;
use std::cell::{Cell, OnceCell};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

/// Room for the native frames of the game's functions, which are a little larger than the console's.
const NATIVE_STACK: usize = 32 << 20;

pub struct Thread {
    pub id: u32,
    pub name: String,
    pub stack: (u32, u32),
    pub priority: AtomicU32,
    pub last: AtomicU32,
    pub joinable: bool,
    /// Its registers, for reports: they are read while it runs, so they may be half old.
    cpu: AtomicPtr<Cpu>,
    /// What it ended with.
    pub ended: Wait<Option<u64>>,
}

static THREADS: Mutex<BTreeMap<u32, Arc<Thread>>> = Mutex::new(BTreeMap::new());
static TLS: OnceLock<Tls> = OnceLock::new();

thread_local! {
    static ME: OnceCell<Arc<Thread>> = const { OnceCell::new() };
    static CPU: Cell<*const Cpu> = const { Cell::new(std::ptr::null()) };
}

fn with<R>(f: impl FnOnce(&Arc<Thread>) -> R) -> Option<R> {
    ME.try_with(|m| m.get().map(f)).ok().flatten()
}

pub fn me() -> u32 {
    with(|t| t.id).unwrap_or(0)
}

pub fn name() -> String {
    with(|t| t.name.clone()).unwrap_or("host".into())
}

pub fn current() -> Option<&'static Cpu> {
    // SAFETY: set to a block that lives as long as the thread (`cpu`).
    CPU.try_with(|c| unsafe { c.get().as_ref() }).ok().flatten()
}

/// See [`machine::describe`].
pub fn last() -> &'static AtomicU32 {
    static NONE: AtomicU32 = AtomicU32::new(u32::MAX);
    // SAFETY: a thread's record is kept in `THREADS` for good or until it is joined after its end.
    with(|t| unsafe { &*std::ptr::from_ref(&t.last) }).unwrap_or(&NONE)
}

pub fn find(id: u32) -> Option<Arc<Thread>> {
    lock(&THREADS).get(&id).cloned()
}

pub fn list() -> Vec<String> {
    let all = THREADS.try_lock().map(|t| t.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
    all.iter()
        .map(|t| {
            // SAFETY: a thread's registers are given back only after `finish` cleared this.
            let calls = unsafe { t.cpu.load(Ordering::Acquire).as_ref() }.map(|c| t.calls(c)).unwrap_or_default();
            let last = describe(t.last.load(Ordering::Relaxed));
            format!("{:#x} {}: last asked {last}, in {}", t.id, t.name, report::places(&calls))
        })
        .collect()
}

/// The calls that led the calling thread here, from the game's own stack.
pub fn calls(c: &Cpu) -> Vec<u32> {
    with(|t| t.calls(c)).unwrap_or_default()
}

impl Thread {
    fn calls(&self, c: &Cpu) -> Vec<u32> {
        let mine = |at: u32| at.is_multiple_of(8) && at >= self.stack.0 && at < self.stack.0 + self.stack.1 - 32;
        let mut out = vec![c.lr as u32];
        let mut sp = c.gpr[1] as u32;
        while out.len() < 24 && mine(sp) {
            let next = guest::read::<u64>(sp) as u32;
            if next <= sp || !mine(next) {
                break;
            }
            out.push(guest::read::<u64>(next + 16) as u32);
            sp = next;
        }
        out
    }
}

/// The registers a thread begins with, and its own copy of the program's thread data.
fn cpu(t: &Thread) -> Box<Cpu> {
    let mut c = Box::new(Cpu { memory: guest::start(), ..Default::default() });
    c.host = std::ptr::from_ref(&machine().host).cast();
    c.gpr[1] = u64::from(t.stack.0 + t.stack.1 - 0x200);
    c.gpr[13] = TLS.get().map_or(0, |t| thread_data(*t)).into();
    c
}

fn thread_data(t: Tls) -> u32 {
    let at = SYSTEM.take(t.size + 0x100, 0x1_0000).expect("room for a thread's data");
    guest::bytes(at + 0x30, t.file_size as usize).copy_from_slice(guest::bytes(t.address, t.file_size as usize));
    // The register points into the middle, by the processor's own rules.
    at + 0x30 + 0x7000
}

fn enter(t: Arc<Thread>, c: &Cpu) {
    t.cpu.store(std::ptr::from_ref(c).cast_mut(), Ordering::Release);
    lock(&THREADS).insert(t.id, t.clone());
    ME.with(|m| drop(m.set(t)));
    CPU.with(|m| m.set(c));
}

fn new(name: &str, priority: u32, stack: u32, joinable: bool) -> Option<Thread> {
    // Exactly what was asked for: the game finds its own record of a thread by the stack it runs on.
    let size = stack.max(0x4000).next_multiple_of(0x1000);
    let at = STACKS.take(size, 0x1_0000)?;
    Some(Thread {
        id: 0x0100_0000 + number(),
        name: name.into(),
        stack: (at, size),
        priority: AtomicU32::new(priority),
        last: AtomicU32::new(u32::MAX),
        joinable,
        cpu: AtomicPtr::default(),
        ended: Wait::new(None),
    })
}

/// Makes the calling thread the game's first.
pub fn first(tls: Option<Tls>) -> Box<Cpu> {
    if let Some(t) = tls {
        TLS.get_or_init(|| t);
    }
    let t = Arc::new(new("main", 1001, 0x10_0000, false).expect("a first stack"));
    let c = cpu(&t);
    enter(t, &c);
    c
}

/// Starts a function of the game on a thread of its own.
pub fn create(function: u32, argument: u64, priority: u32, stack: u32, joinable: bool, name: &str) -> Result<u32, u32> {
    let t = Arc::new(new(name, priority, stack, joinable).ok_or(ENOMEM)?);
    let id = t.id;
    lock(&THREADS).insert(id, t.clone());
    let started = std::thread::Builder::new().name(name.into()).stack_size(NATIVE_STACK).spawn(move || {
        let mut c = cpu(&t);
        enter(t, &c);
        let code = machine::call(&mut c, function, &[argument]);
        finish(code);
    });
    started.map(|_| id).map_err(|_| EAGAIN)
}

/// A thread of ours that can call the game's functions, for as long as the game runs.
pub fn serve(name: &'static str, f: fn(&mut Cpu)) {
    let t = Arc::new(new(name, 0, 0x2_0000, false).expect("a stack"));
    let started = std::thread::Builder::new().name(name.into()).stack_size(NATIVE_STACK).spawn(move || {
        let mut c = cpu(&t);
        enter(t, &c);
        f(&mut c);
    });
    started.expect("a thread");
}

fn finish(code: u64) {
    if let Some(t) = with(Arc::clone) {
        t.cpu.store(std::ptr::null_mut(), Ordering::Release);
        STACKS.free(t.stack.0);
        t.ended.change(|e| *e = Some(code));
        if !t.joinable {
            lock(&THREADS).remove(&t.id);
        }
    }
}

/// For a thread of ours that does next to nothing, but has to do it on time.
pub fn hurry() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
        };
        // SAFETY: about the calling thread only. If it is refused, all goes on as it was.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    }
}

/// Ends the calling thread, from however deep inside the game's functions.
pub fn exit(code: u64) -> ! {
    finish(code);
    #[cfg(windows)]
    // SAFETY: nothing on this thread's stack is needed any more; what it holds is lost, a few words per thread.
    unsafe {
        windows_sys::Win32::System::Threading::ExitThread(0)
    }
    #[cfg(unix)]
    loop {
        // SAFETY: as above. The kernel ends this one thread.
        unsafe { libc::syscall(libc::SYS_exit, 0) };
    }
}

pub fn join(id: u32, status: u32) -> u32 {
    let Some(t) = find(id) else { return ESRCH };
    if id == me() {
        return EDEADLK;
    }
    if !t.joinable {
        return EINVAL;
    }
    let code = t.ended.until(0, |e| *e).unwrap_or(0);
    lock(&THREADS).remove(&id);
    if status != 0 {
        write(status, code);
    }
    OK
}
