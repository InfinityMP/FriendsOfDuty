//! What we tell when something goes wrong, and the log.

use crate::guest;
use crate::kernel::lock;
use crate::machine::{TRACE, describe, machine, try_machine};
use crate::threads;
use fod_ppu::cpu::Cpu;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

fn since() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Everything that is told also goes to this file, which the next run starts anew.
static KEPT: OnceLock<Mutex<File>> = OnceLock::new();
/// What the file does not have yet. The disk may take its time, and the game must not wait for that.
static WAITING: Mutex<Vec<u8>> = Mutex::new(Vec::new());

pub fn keep(file: File) {
    let _ = KEPT.set(Mutex::new(file));
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            write_out();
        }
    });
}

fn write_out() {
    if let Some(f) = KEPT.get() {
        let mut f = lock(f);
        let text = std::mem::take(&mut *lock(&WAITING));
        // Without the file the lines are still shown; there is nobody else to tell.
        let _ = f.write_all(&text);
    }
}

fn line(text: &str, shown: bool) {
    let line = format!("[{:9.4} {}] {text}\n", since(), threads::name());
    if KEPT.get().is_some() {
        lock(&WAITING).extend_from_slice(line.as_bytes());
    }
    if shown {
        eprint!("{line}");
    }
}

pub fn log(text: &str) {
    line(text, true);
    write_out();
}

/// What the game itself writes, thousands of lines: shown to developers only.
pub(crate) fn game(text: &str) {
    if !repeats(text) {
        line(&format!("| {text}"), TRACE.load(Relaxed) > 0);
    }
}

/// Whether the game says again that one of its settings is what it already was. It does so dozens of times for each
/// picture.
fn repeats(text: &str) -> bool {
    static SAID: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let Some((name, value)) = text.trim_start().strip_prefix("cvar set ").and_then(|t| t.split_once(' ')) else {
        return false;
    };
    let mut said = lock(&SAID);
    match said.get_mut(name) {
        Some(v) if v == value => true,
        Some(v) => {
            *v = value.into();
            false
        }
        None => {
            said.insert(name.into(), value.into());
            false
        }
    }
}

/// The function of the game an address of the game's code is in.
fn function(at: u32) -> u32 {
    machine().loaded.function_of(at)
}

/// Addresses in the game's code, each with the function it is in.
pub fn places(calls: &[u32]) -> String {
    calls.iter().map(|&a| format!("{a:#x} (in {:#x})", function(a))).collect::<Vec<_>>().join(", ")
}

fn tell(what: &str, c: &Cpu) {
    log(&format!("STOPPED: {what}"));
    eprintln!("  called from: {}", places(&threads::calls(c)));
    let registers: Vec<_> = (0..32).map(|n| format!("r{n}={:x}", c.gpr[n])).collect();
    eprintln!("  {} ctr={:x}", registers.join(" "), c.ctr);
    threads::list().iter().for_each(|t| eprintln!("  thread {}", t));
}

pub fn stop(c: &Cpu, what: &str) -> ! {
    tell(what, c);
    std::process::exit(3)
}

pub fn missing(c: &Cpu, name: &str) -> ! {
    stop(c, &format!("the game asks for {name}, which we do not have yet"))
}

pub fn end(code: i32) -> ! {
    log(&format!("the game ended with {code}"));
    crate::rooms::goodbye();
    std::process::exit(code)
}

/// A fault in native code: which function of the game it was, and the ones that called it.
fn fault(kind: &str, address: usize, at: usize, mut frame: usize) {
    let Some(m) = try_machine() else { return };
    let start = guest::start() as usize;
    let place = |a: usize| m.loaded.guest_of(a).map(|(f, n)| format!("{f:#x}+{n:#x}n"));
    let guest_address = address.checked_sub(start).filter(|&a| a < 1 << 32);
    let mut calls = vec![place(at).unwrap_or_else(|| format!("our code {at:#x}"))];
    // Generated code keeps a chain of frames; ours may not, so the walk ends at the first of them.
    while calls.len() < 24 && place(at).is_some() && frame.is_multiple_of(8) && frame > 0x1_0000 {
        // SAFETY: a frame pointer generated code set up: two words of this thread's stack.
        let (next, back) = unsafe { *(frame as *const (usize, usize)) };
        let Some(p) = place(back) else { break };
        calls.push(p);
        if next <= frame {
            break;
        }
        frame = next;
    }
    let what = format!(
        "{kind} at {} by {}",
        guest_address.map_or(format!("our {address:#x}"), |a| format!("{a:#x}")),
        calls.join(" < ")
    );
    match threads::current() {
        Some(c) => tell(&what, c),
        None => log(&what),
    }
    eprintln!("  last asked: {}", describe(threads::last().load(std::sync::atomic::Ordering::Relaxed)));
}

#[cfg(windows)]
pub fn watch_for_faults() {
    use windows_sys::Win32::System::Diagnostics::Debug::{AddVectoredExceptionHandler, EXCEPTION_POINTERS};
    unsafe extern "system" fn handle(e: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: Windows gives a whole record.
        let (record, context) = unsafe { (&*(*e).ExceptionRecord, &*(*e).ContextRecord) };
        let write = record.ExceptionCode as u32 == 0xC000_0005 && record.ExceptionInformation[0] == 1;
        if write && crate::watch::fault(record.ExceptionInformation[1]) {
            // A watched page, open now: the write goes on.
            return -1;
        }
        let kind = match record.ExceptionCode as u32 {
            0xC000_0005 if record.ExceptionInformation[0] == 0 => "a read",
            0xC000_0005 => "a write",
            0xC000_001D => "an illegal instruction",
            0xC000_00FD => "a stack overflow",
            0xC000_0094 => "a division by zero",
            0x8000_0003 => "a breakpoint",
            _ => return 0,
        };
        fault(kind, record.ExceptionInformation[1], context.Rip as usize, context.Rbp as usize);
        std::process::exit(4)
    }
    // SAFETY: a handler of the right type, for good.
    unsafe { AddVectoredExceptionHandler(1, Some(handle)) };
}

#[cfg(unix)]
pub fn watch_for_faults() {
    extern "C" fn handle(signal: i32, info: *mut libc::siginfo_t, context: *mut libc::c_void) {
        // SAFETY: the kernel gives whole records of these types for SA_SIGINFO.
        let (address, registers) =
            unsafe { ((*info).si_addr(), &(*context.cast::<libc::ucontext_t>()).uc_mcontext.gregs) };
        if signal == libc::SIGSEGV && crate::watch::fault(address as usize) {
            // A watched page, open now: the write goes on.
            return;
        }
        let kind = if signal == libc::SIGILL { "an illegal instruction" } else { "an access" };
        let (at, frame) = (registers[libc::REG_RIP as usize], registers[libc::REG_RBP as usize]);
        fault(kind, address as usize, at as usize, frame as usize);
        std::process::exit(4)
    }
    for signal in [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE] {
        // SAFETY: a handler of the right type, on the thread's own stack.
        unsafe {
            let mut a: libc::sigaction = std::mem::zeroed();
            a.sa_sigaction = handle as *const () as usize;
            a.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
            libc::sigaction(signal, &a, std::ptr::null_mut());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::repeats;

    #[test]
    fn a_setting_is_told_when_it_changes() {
        let told: Vec<_> =
            ["      cvar set a 0", "      cvar set b 0", "      cvar set a 0", "      cvar set a 1", "a 1", "a 1"]
                .into_iter()
                .map(|t| !repeats(t))
                .collect();
        assert_eq!(told, [true, true, false, true, true, true]);
    }
}
