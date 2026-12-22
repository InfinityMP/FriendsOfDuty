//! Looks for the player's own files, so that most people never have to type a path.

use crate::config::Sources;
use std::path::{Path, PathBuf};

/// A file the player dropped on the window, or one we found: where it belongs, if anywhere.
pub fn kind(path: &Path) -> Option<Kind> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let end = |e: &str| name.ends_with(e);
    if !path.is_file() {
        return None;
    }
    if end(".pkg") {
        // The small package that unlocks the game is a package too, but a tiny one.
        return Some(if path.metadata().is_ok_and(|m| m.len() > 64 << 20) { Kind::Pkg } else { Kind::Other });
    }
    if end(".rap") || end(".rif") {
        return Some(Kind::Rap);
    }
    if end(".keys") || name == "ps3keys" {
        return Some(Kind::Keys);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Pkg,
    Rap,
    Keys,
    /// Something of the right sort that is not what we need.
    Other,
}

/// Puts a file where it belongs. Gives whether it was wanted.
pub fn take(s: &mut Sources, path: &Path) -> bool {
    let Some(path) = path.canonicalize().ok().or_else(|| Some(path.to_path_buf())) else { return false };
    match kind(&path) {
        Some(Kind::Pkg) => s.pkg = Some(path),
        Some(Kind::Keys) => s.keys = Some(path),
        Some(Kind::Rap) => {
            if !s.raps.contains(&path) {
                s.raps.push(path);
            }
        }
        _ => return false,
    }
    true
}

/// The folder the launcher itself sits in. Inside an AppImage that is where the one file is, not the unpacked copy
/// of it, which is thrown away when it closes.
pub fn beside() -> Option<PathBuf> {
    let me = std::env::var_os("APPIMAGE").map_or_else(|| std::env::current_exe().ok(), |a| Some(PathBuf::from(a)))?;
    me.parent().map(Path::to_path_buf)
}

/// The folders worth a look: where downloads land, and wherever the launcher was started from.
fn places() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(here) = std::env::current_dir() {
        out.push(here);
    }
    if let Some(folder) = beside() {
        out.push(folder.join("source"));
        out.push(folder);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(home) = home {
        for name in ["Downloads", "Desktop", "Documents", "Games"] {
            out.push(home.join(name));
        }
        out.push(home);
    }
    out.dedup();
    out
}

/// The folder of the Recomp Launcher (such as the Infinity Launcher) that started us, where it sets the game up and
/// keeps it: the exporter's `--out={data}`.
pub fn launchers_data() -> Option<PathBuf> {
    std::env::var_os("RECOMPLAUNCHER_DATA").filter(|d| !d.is_empty()).map(PathBuf::from)
}

/// A game somebody has already made, when the settings name none: the one of the launcher that started us, beside
/// this launcher, or where we would put one.
pub fn a_game() -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = launchers_data().into_iter().collect();
    if let Some(folder) = beside() {
        places.push(folder.join("Game"));
        places.push(folder);
    }
    places.extend(crate::config::room().map(|r| r.join("Game")));
    places.into_iter().find(|p| crate::config::is_game(p))
}

/// Fills in whatever is missing, from the usual folders. Only files already named stay.
pub fn look(s: &mut Sources) {
    for folder in places() {
        if s.whole() {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        // In a settled order, so that two runs find the same thing.
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            match kind(&path) {
                Some(Kind::Pkg) if s.pkg.is_none() => s.pkg = Some(path),
                Some(Kind::Keys) if s.keys.is_none() => s.keys = Some(path),
                Some(Kind::Rap) if s.raps.is_empty() => s.raps.push(path),
                _ => {}
            }
        }
    }
}

/// Drops whatever is no longer on disk, so the launcher never offers to build from a file that is gone.
pub fn forget_what_is_gone(s: &mut Sources) {
    s.pkg.take_if(|p| !p.is_file());
    s.keys.take_if(|p| !p.is_file());
    s.raps.retain(|p| p.is_file());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(folder: &Path, name: &str, size: usize) -> PathBuf {
        let path = folder.join(name);
        std::fs::write(&path, vec![0u8; size]).expect("written");
        path
    }

    #[test]
    fn each_file_is_known_by_its_name() {
        let folder = tempfile::tempdir().expect("a folder");
        let at = folder.path();
        assert_eq!(kind(&file(at, "Call Of Duty US.pkg", 70 << 20)), Some(Kind::Pkg));
        assert_eq!(kind(&file(at, "unlock.pkg", 1024)), Some(Kind::Other), "the small one is not the game");
        assert_eq!(kind(&file(at, "UP0002-NPUB30065_00.rap", 16)), Some(Kind::Rap));
        assert_eq!(kind(&file(at, "ps3.keys", 500)), Some(Kind::Keys));
        assert_eq!(kind(&file(at, "notes.txt", 10)), None);
        assert_eq!(kind(&at.join("nothing.pkg")), None, "a name alone is not a file");
    }

    #[test]
    fn dropped_files_go_where_they_belong() {
        let folder = tempfile::tempdir().expect("a folder");
        let at = folder.path();
        let mut s = Sources::default();
        assert!(take(&mut s, &file(at, "game.pkg", 70 << 20)));
        assert!(take(&mut s, &file(at, "ps3.keys", 500)));
        assert!(!s.whole(), "still no licence");
        let rap = file(at, "one.rap", 16);
        assert!(take(&mut s, &rap) && s.whole());
        take(&mut s, &rap);
        assert_eq!(s.raps.len(), 1, "the same licence twice is still one");
        assert!(take(&mut s, &file(at, "two.rap", 16)) && s.raps.len() == 2);
        assert!(!take(&mut s, &file(at, "notes.txt", 4)));
    }

    #[test]
    fn a_file_that_is_gone_is_dropped() {
        let folder = tempfile::tempdir().expect("a folder");
        let at = folder.path();
        let rap = file(at, "one.rap", 16);
        let mut s = Sources { pkg: Some(at.join("gone.pkg")), raps: vec![rap.clone()], keys: None };
        forget_what_is_gone(&mut s);
        assert_eq!((s.pkg, s.raps), (None, vec![rap]));
    }
}
