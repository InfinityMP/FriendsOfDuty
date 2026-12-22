//! Watching and changing the game's own functions while they run.
//!
//! Any number of handlers may stand before one function. Each is given the call as it is and decides when the rest of
//! them, and in the end the function itself, get their turn (`Call::next`): so it can look, change what goes in, change
//! what comes out, or leave the function out.
//!
//! The game leaves many functions at once with `longjmp`: what a handler does after `next` may then never run, so it
//! must not hold a lock across it. A function of the game may also run on another of its threads.

use crate::calls;
use crate::machine::machine;
use fod_codegen::hook::Hook;
use fod_codegen::run::Loaded;
use fod_ppu::cpu::Cpu;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub type Handler = Box<dyn Fn(&mut Call) + Send + Sync>;

/// A handler somebody asked for, before the game starts.
pub struct Request {
    /// The address of the game's function.
    pub function: u32,
    /// Those with a higher number are asked first, and so have the last word on what comes out.
    pub priority: i32,
    pub handler: Handler,
}

struct Site {
    hook: Hook,
    handlers: Vec<Handler>,
}

static SITES: OnceLock<Vec<Site>> = OnceLock::new();

/// One call of a function of the game's, seen by one handler.
pub struct Call {
    cpu: *mut Cpu,
    site: &'static Site,
    next: usize,
    caller: u32,
}

impl Call {
    /// The registers: arguments in `gpr[3..]` and `fpr[1..]` before `next`, the answer in `gpr[3]` or `fpr[1]` after it.
    pub fn cpu(&mut self) -> &mut Cpu {
        // SAFETY: generated code passes its own thread's registers, and waits.
        unsafe { &mut *self.cpu }
    }

    pub fn function(&self) -> u32 {
        self.site.hook.guest
    }

    /// Where the function was called from: the address the call comes back to, just after the instruction that made
    /// it. The same before and after `next`.
    pub fn caller(&self) -> u32 {
        self.caller
    }

    /// Runs the other handlers and then the function itself. Without it they are left out, and `gpr[3]` is the answer as
    /// it stands. More than once runs them again.
    pub fn next(&mut self) {
        let mut rest = Self { next: self.next + 1, ..*self };
        match self.site.handlers.get(self.next) {
            Some(handler) => handler(&mut rest),
            // SAFETY: inside the hook, with the registers the function was to get.
            None => unsafe { machine().loaded.call_original(&mut *self.cpu, &self.site.hook) },
        }
        // The game may have been left by `longjmp` and entered again since.
        calls::set_waiting(self.cpu);
    }
}

extern "sysv64" fn arrive(cpu: *mut Cpu, _: *mut u8, hook: &'static Hook) {
    let site = &SITES.get().expect("set before the game runs")[hook.number as usize];
    // SAFETY: generated code passes its own thread's registers, and waits. Every call writes where it comes back to
    // before it goes, and nothing has run since.
    let caller = unsafe { (*cpu).lr } as u32;
    calls::waiting(cpu, || Call { cpu, site, next: 0, caller }.next());
}

/// Puts the handlers before the game's functions. Only before the game runs: its threads must not be in the middle of
/// what is written over.
pub(crate) fn install(loaded: &mut Loaded, requests: Vec<Request>) -> Result<(), fod_codegen::Error> {
    let mut all: BTreeMap<u32, Vec<Request>> = BTreeMap::new();
    requests.into_iter().for_each(|r| all.entry(r.function).or_default().push(r));
    let site = |(n, (function, mut requests)): (usize, (u32, Vec<Request>))| {
        // Those that are equal keep the order they came in.
        requests.sort_by_key(|r| std::cmp::Reverse(r.priority));
        let handlers = requests.into_iter().map(|r| r.handler).collect();
        Site { hook: Hook::new(function, arrive, n as u32), handlers }
    };
    let sites = SITES.get_or_init(|| all.into_iter().enumerate().map(site).collect());
    sites.iter().try_for_each(|s| loaded.hook(s.hook.guest, &s.hook))
}
