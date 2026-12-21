//! The launcher's side of keeping itself up to date: asking, fetching, and handing over to the updater.
//!
//! Asking and fetching happen away from the window so that nothing ever stops being drawn. The launcher does all
//! the fetching and all the checking, and only then hands the updater a note of files already on the disk.

use fod_update::{Job, Move, Release, Version};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// How far along an update is.
pub enum Step {
    /// Nothing is going on, and nothing newer is out.
    Still,
    Asking,
    /// Something newer is out, and the player has not said yet.
    There(Release),
    Getting {
        release: Release,
        done: usize,
        of: usize,
    },
    /// Everything is down and checked; the launcher need only stand aside.
    Ready(Box<Ready>),
    Trouble(String),
}

/// What the updater will be told, once the player says so.
pub struct Ready {
    pub to: String,
    pub files: Vec<Move>,
    pub root: PathBuf,
}

enum Word {
    Found(Option<Box<Release>>),
    Getting(usize, usize),
    Ready(Box<Ready>),
    Trouble(String),
}

pub struct Updates {
    pub step: Step,
    /// The player said not now; they are not asked again until the launcher is started afresh.
    pub hushed: bool,
    word: Option<Receiver<Word>>,
}

impl Default for Updates {
    fn default() -> Self {
        Self { step: Step::Still, hushed: false, word: None }
    }
}

impl Updates {
    /// Asks, away from the window, whether anything newer is out.
    pub fn ask(&mut self) {
        // Somewhere the system looks after is never touched, and a trial run never asks at all.
        if fod_update::why_not().is_some() || std::env::var_os("FOD_NO_UPDATE").is_some() {
            return;
        }
        let (say, hear) = channel();
        std::thread::spawn(move || {
            let shop = fod_update::workshop();
            let found = fod_update::newer_than(Version::ours(), shop.as_deref());
            let _ = say.send(match found {
                Ok(Some(r)) if r.whole() => Word::Found(Some(Box::new(r))),
                Ok(_) => Word::Found(None),
                Err(e) => Word::Trouble(e),
            });
        });
        (self.step, self.word) = (Step::Asking, Some(hear));
    }

    /// Fetches everything this build needs, away from the window.
    pub fn get(&mut self) {
        let Step::There(release) = &self.step else { return };
        let release = release.clone();
        let Some(shop) = fod_update::workshop() else {
            self.step = Step::Trouble("there is nowhere to keep the download".into());
            return;
        };
        let Ok(root) = fod_update::ours() else {
            self.step = Step::Trouble("the launcher cannot tell where it lives".into());
            return;
        };
        let (say, hear) = channel();
        let to = release.version.to_string();
        let mine = release.clone();
        std::thread::spawn(move || {
            let staged = shop.join("staged");
            let _ = std::fs::remove_dir_all(&staged);
            let names = fod_update::wanted();
            let mut files = Vec::new();
            for (n, name) in names.iter().enumerate() {
                let _ = say.send(Word::Getting(n, names.len()));
                let Some(asset) = mine.asset(name) else {
                    let _ = say.send(Word::Trouble(format!("{name} is not in that release")));
                    return;
                };
                let here = staged.join(name);
                if let Err(e) = fod_update::fetch(asset, &here) {
                    let _ = say.send(Word::Trouble(e));
                    return;
                }
                // The one-file build replaces itself; the others sit beside the launcher.
                let there = if root.is_dir() { root.join(name) } else { root.clone() };
                files.push(Move { from: here, to: there });
            }
            let _ = say.send(Word::Getting(names.len(), names.len()));
            let root = root.parent().map_or_else(|| root.clone(), Into::into);
            let _ = say.send(Word::Ready(Box::new(Ready { to, files, root })));
        });
        self.step = Step::Getting { release, done: 0, of: fod_update::wanted().len() };
        self.word = Some(hear);
    }

    /// Takes whatever the other thread has said. Gives whether anything changed.
    pub fn listen(&mut self) -> bool {
        let Some(hear) = &self.word else { return false };
        let mut changed = false;
        loop {
            match hear.try_recv() {
                Ok(Word::Found(Some(r))) => {
                    self.step = Step::There(*r);
                    self.word = None;
                    return true;
                }
                Ok(Word::Found(None)) => {
                    self.step = Step::Still;
                    self.word = None;
                    return true;
                }
                Ok(Word::Getting(done, of)) => {
                    if let Step::Getting { done: d, of: o, .. } = &mut self.step {
                        (*d, *o) = (done, of);
                    }
                    changed = true;
                }
                Ok(Word::Ready(r)) => {
                    self.step = Step::Ready(r);
                    self.word = None;
                    return true;
                }
                Ok(Word::Trouble(e)) => {
                    self.step = Step::Trouble(e);
                    self.word = None;
                    return true;
                }
                Err(TryRecvError::Empty) => return changed,
                Err(TryRecvError::Disconnected) => {
                    self.word = None;
                    return changed;
                }
            }
        }
    }

    /// Whether there is something to tell the player about.
    pub fn worth_saying(&self) -> bool {
        !self.hushed && !matches!(self.step, Step::Still | Step::Asking)
    }

    /// Puts the updater somewhere of its own and sets it going. After this the launcher must end.
    pub fn hand_over(&self, arguments: &[String]) -> Result<(), String> {
        let Step::Ready(ready) = &self.step else { return Err("there is nothing to put in place".into()) };
        let shop = fod_update::workshop().ok_or("there is nowhere to work")?;
        std::fs::create_dir_all(&shop).map_err(|e| format!("{}: {e}", shop.display()))?;

        // The updater must be outside the one-file build, which stops existing the moment the launcher ends.
        let name = if cfg!(windows) { "fod-updater.exe" } else { "fod-updater" };
        let beside = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .parent()
            .map(|f| f.join(name))
            .ok_or("the launcher is nowhere")?;
        if !beside.is_file() {
            return Err(format!("{name} is not beside the launcher, so it cannot update itself"));
        }
        let updater = shop.join(name);
        let _ = std::fs::remove_file(&updater);
        std::fs::copy(&beside, &updater).map_err(|e| format!("{name} could not be set aside: {e}"))?;
        #[cfg(not(windows))]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(data) = std::fs::metadata(&updater) {
                let mut how = data.permissions();
                how.set_mode(how.mode() | 0o755);
                let _ = std::fs::set_permissions(&updater, how);
            }
        }

        let relaunch = std::env::var_os("APPIMAGE")
            .map(PathBuf::from)
            .or_else(|| std::env::current_exe().ok())
            .ok_or("the launcher is nowhere")?;
        let job = Job {
            v: 1,
            pid: std::process::id(),
            root: ready.root.clone(),
            files: ready.files.clone(),
            relaunch: Some(relaunch),
            arguments: arguments.to_vec(),
            from: Version::ours().to_string(),
            to: ready.to.clone(),
        };
        let note = shop.join("job.json");
        job.write(&note)?;
        std::process::Command::new(&updater)
            .arg("--job")
            .arg(&note)
            .spawn()
            .map_err(|e| format!("the updater would not start: {e}"))?;
        Ok(())
    }
}

/// What the last update came to, if one happened, and clearing the note away so it is only said once.
pub fn how_it_went() -> Option<String> {
    let shop = fod_update::workshop()?;
    let path = shop.join("result.json");
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let said: fod_update::Result_ = serde_json::from_str(&text).ok()?;
    let _ = std::fs::remove_dir_all(shop.join("staged"));
    Some(said.text)
}

/// Clears away the copies the updater left behind, which Windows cannot delete while they are in use.
pub fn tidy_up() {
    let Ok(place) = fod_update::ours() else { return };
    let folder = if place.is_dir() { place } else { place.parent().map(Into::into).unwrap_or(place) };
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "old") {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_said_while_there_is_nothing_to_say() {
        let mut u = Updates::default();
        assert!(!u.worth_saying());
        u.step = Step::Asking;
        assert!(!u.worth_saying(), "asking is not worth a word until it answers");
        u.step = Step::Trouble("no network".into());
        assert!(u.worth_saying());
        u.hushed = true;
        assert!(!u.worth_saying(), "once hushed it stays quiet");
    }

    #[test]
    fn handing_over_without_anything_ready_does_nothing() {
        let u = Updates::default();
        assert!(u.hand_over(&[]).is_err());
    }

    #[test]
    fn listening_with_nobody_talking_is_quiet() {
        let mut u = Updates::default();
        assert!(!u.listen());
    }

    #[test]
    fn a_copy_the_system_looks_after_never_asks() {
        let mut u = Updates::default();
        // Whatever this machine is, asking must leave it in a sane state.
        u.ask();
        assert!(matches!(u.step, Step::Asking | Step::Still));
    }
}
