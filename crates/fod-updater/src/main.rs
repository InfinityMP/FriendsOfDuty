//! Puts a downloaded Friends of Duty in place, once the launcher has let go of its own files.
//!
//! It is handed a note naming files that are already on the disk and already checked, so it never reaches the
//! network and has nothing to decide. Every file is moved aside before the new one takes its place, which is also
//! the only way Windows lets a running program be replaced; if any of it fails, all of it is put back.

#![cfg_attr(windows, windows_subsystem = "windows")]

use fod_update::{Job, Move, Result_};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long we wait for the launcher to go before giving up on it.
const PATIENCE: Duration = Duration::from_secs(30);

fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let note = match (args.next().as_deref(), args.next()) {
        (Some("--job"), Some(path)) => PathBuf::from(path),
        _ => {
            say("usage: fod-updater --job <note>");
            return std::process::ExitCode::FAILURE;
        }
    };
    match run(&note) {
        Ok(relaunch) => {
            if let Some((program, arguments)) = relaunch {
                start(&program, &arguments);
            }
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            say(&format!("it did not work: {e}"));
            std::process::ExitCode::FAILURE
        }
    }
}

/// Writes a line where somebody can find it afterwards. There is no console to say it in.
fn say(text: &str) {
    eprintln!("{text}");
    let Some(folder) = fod_update::workshop() else { return };
    let _ = std::fs::create_dir_all(&folder);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("updater.log")) {
        use std::io::Write;
        let _ = writeln!(f, "{text}");
    }
}

fn run(note: &Path) -> Result<Option<(PathBuf, Vec<String>)>, String> {
    let job = Job::read(note)?;
    say(&format!("putting {} in place of {}", job.to, job.from));
    waited_for(job.pid);

    let outcome = put_them_all(&job.files);
    let done = Result_ {
        ok: outcome.is_ok(),
        to: if outcome.is_ok() { job.to.clone() } else { job.from.clone() },
        text: match &outcome {
            Ok(()) => format!("Friends of Duty is now {}", job.to),
            Err(e) => format!("the update did not work, so {} is back: {e}", job.from),
        },
    };
    if let Some(folder) = fod_update::workshop()
        && let Ok(text) = serde_json::to_string(&done)
    {
        let _ = std::fs::create_dir_all(&folder);
        let _ = std::fs::write(folder.join("result.json"), text);
    }
    say(&done.text);
    let _ = std::fs::remove_file(note);
    outcome?;
    Ok(job.relaunch.map(|p| (p, job.arguments)))
}

/// Waits for the launcher to finish, so that nothing is being held open when it is replaced.
fn waited_for(pid: u32) {
    let until = Instant::now() + PATIENCE;
    while Instant::now() < until {
        if !alive(pid) {
            // A moment more, so that whatever it had open is really let go.
            std::thread::sleep(Duration::from_millis(250));
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    say("the launcher is still running; carrying on anyway");
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: asking about a process by its number; a handle we open is closed again here.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut how = 0u32;
        let asked = GetExitCodeProcess(handle, &raw mut how);
        CloseHandle(handle);
        asked != 0 && how == STILL_ACTIVE as u32
    }
}

#[cfg(not(windows))]
fn alive(pid: u32) -> bool {
    // SAFETY: nought asks whether it is there without touching it.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Puts every file in place, or puts them all back.
fn put_them_all(files: &[Move]) -> Result<(), String> {
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for m in files {
        match put(m) {
            Ok(aside) => done.push((m.to.clone(), aside)),
            Err(e) => {
                undo(&done);
                return Err(e);
            }
        }
    }
    // Only once every one of them is in place is the old copy thrown away.
    for (_, aside) in &done {
        if let Some(aside) = aside {
            let _ = std::fs::remove_file(aside);
        }
    }
    Ok(())
}

/// Moves one file into place, giving where the old one went.
fn put(m: &Move) -> Result<Option<PathBuf>, String> {
    if !m.from.is_file() {
        return Err(format!("{} is not there to put in place", m.from.display()));
    }
    let mut aside = None;
    if m.to.exists() {
        let old = m.to.with_file_name(format!("{}.old", m.to.file_name().unwrap_or_default().to_string_lossy()));
        let _ = std::fs::remove_file(&old);
        // Windows will not let a running program be written over, but it will let it be renamed.
        std::fs::rename(&m.to, &old).map_err(|e| format!("{} could not be moved aside: {e}", m.to.display()))?;
        aside = Some(old);
    }
    if let Err(e) = carry(&m.from, &m.to) {
        // Put the old one back before telling anyone.
        if let Some(old) = &aside {
            let _ = std::fs::rename(old, &m.to);
        }
        return Err(e);
    }
    keep_it_runnable(&m.to);
    Ok(aside)
}

/// A move that also works when the two are on different disks.
fn carry(from: &Path, to: &Path) -> Result<(), String> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to).map_err(|e| format!("{} could not be put in place: {e}", to.display()))?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

/// A program that cannot be run is no use; copying does not always carry that across.
fn keep_it_runnable(path: &Path) {
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(data) = std::fs::metadata(path) {
            let mut how = data.permissions();
            how.set_mode(how.mode() | 0o755);
            let _ = std::fs::set_permissions(path, how);
        }
    }
    #[cfg(windows)]
    {
        let _ = path;
    }
}

/// Puts back everything that had been moved, newest first.
fn undo(done: &[(PathBuf, Option<PathBuf>)]) {
    for (to, aside) in done.iter().rev() {
        let _ = std::fs::remove_file(to);
        if let Some(old) = aside {
            let _ = std::fs::rename(old, to);
        }
    }
    say("it was put back the way it was");
}

/// Starts the launcher again and lets go of it.
fn start(program: &Path, arguments: &[String]) {
    let mut c = std::process::Command::new(program);
    c.args(arguments);
    if let Some(folder) = program.parent() {
        c.current_dir(folder);
    }
    match c.spawn() {
        Ok(_) => say("the launcher is on its way"),
        Err(e) => say(&format!("the launcher would not start: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(at: &Path, name: &str, what: &[u8]) -> PathBuf {
        let path = at.join(name);
        std::fs::write(&path, what).expect("written");
        path
    }

    #[test]
    fn a_file_takes_the_place_of_the_one_that_was_there() {
        let d = tempfile::tempdir().expect("a folder");
        let at = d.path();
        let old = file(at, "fod-launcher", b"the old one");
        let new = file(at, "staged", b"the new one");
        put_them_all(&[Move { from: new.clone(), to: old.clone() }]).expect("put in place");
        assert_eq!(std::fs::read(&old).expect("read"), b"the new one");
        assert!(!new.exists(), "what was staged has moved");
        assert!(!at.join("fod-launcher.old").exists(), "the old one is cleared away");
    }

    #[test]
    fn a_file_that_was_not_there_before_is_simply_added() {
        let d = tempfile::tempdir().expect("a folder");
        let at = d.path();
        let new = file(at, "staged", b"new");
        put_them_all(&[Move { from: new, to: at.join("fod-updater") }]).expect("put in place");
        assert_eq!(std::fs::read(at.join("fod-updater")).expect("read"), b"new");
    }

    #[test]
    fn if_one_of_them_cannot_be_put_in_place_they_all_go_back() {
        let d = tempfile::tempdir().expect("a folder");
        let at = d.path();
        let one = file(at, "one", b"old one");
        let two = file(at, "two", b"old two");
        let staged = file(at, "staged-one", b"new one");
        let said = put_them_all(&[
            Move { from: staged, to: one.clone() },
            // Nothing was ever staged for this one, so the whole lot must go back.
            Move { from: at.join("never-staged"), to: two.clone() },
        ])
        .expect_err("it must not go through");
        assert!(said.contains("never-staged"), "{said}");
        assert_eq!(std::fs::read(&one).expect("read"), b"old one", "the first one was put back");
        assert_eq!(std::fs::read(&two).expect("read"), b"old two");
        assert!(!at.join("one.old").exists(), "nothing is left lying about");
    }

    #[test]
    fn a_process_that_is_not_running_is_not_waited_for() {
        // Nothing is ever this, and asking must not hang or panic.
        assert!(!alive(0x7FFF_FFFF));
        let start = Instant::now();
        waited_for(0x7FFF_FFFF);
        assert!(start.elapsed() < Duration::from_secs(5), "it waited for a process that was never there");
    }

    #[test]
    fn our_own_process_is_running() {
        assert!(alive(std::process::id()));
    }
}
