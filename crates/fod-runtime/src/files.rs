//! The console's file system. The game's own files are read from the exporter's folder and never changed: what the game
//! writes goes to the player's folder, and is found there first.

use crate::error::*;
use crate::guest::{bytes, give, read, text, write, write_text};
use crate::kernel::{lock, number};
use crate::machine::{Pack, machine};
use fod_ppu::cpu::Cpu;
use std::collections::{BTreeMap, HashMap};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

const TITLE_ROOT: &str = "dev_hdd0/game/NPUB30065";
/// Below it, where the game looks for its archives.
const MAIN: &str = "/usrdir/main";

enum Open {
    File { file: File, append: bool },
    Folder { entries: Vec<(String, bool)>, next: usize },
}

static OPEN: Mutex<Option<HashMap<u32, Arc<Mutex<Open>>>>> = Mutex::new(None);

fn keep(o: Open) -> u32 {
    let id = number();
    lock(&OPEN).get_or_insert_default().insert(id, Arc::new(Mutex::new(o)));
    id
}

fn opened(id: u32) -> Option<Arc<Mutex<Open>>> {
    lock(&OPEN).as_ref()?.get(&id).cloned()
}

/// Where a path of the console is here: the player's place for it, and the game's, if it is one of the game's.
pub struct Place {
    user: PathBuf,
    game: Option<PathBuf>,
}

/// `below` with each part found whatever its case, as Windows does by itself and Linux does not.
fn any_case(root: &Path, below: &str) -> PathBuf {
    let mut at = root.to_path_buf();
    for part in below.split('/').filter(|p| !p.is_empty()) {
        let exact = at.join(part);
        if cfg!(windows) || exact.exists() {
            at = exact;
            continue;
        }
        let found = std::fs::read_dir(&at).ok().and_then(|mut d| {
            d.find_map(|e| e.ok().filter(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(part)))
        });
        at = found.map_or(exact, |e| e.path());
    }
    at
}

/// The parts of a path of the console, without a leading slash. `None` if it could reach outside the game's folders.
fn clean(path: &str) -> Option<String> {
    let parts: Vec<_> = path.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    if parts.iter().any(|p| *p == ".." || p.contains(':')) {
        return None;
    }
    let whole = parts.join("/");
    Some(match whole.strip_prefix("app_home") {
        Some(below) => format!("{TITLE_ROOT}/USRDIR{below}"),
        None => whole,
    })
}

pub fn place(path: &str) -> Option<Place> {
    let clean = clean(path)?;
    let m = machine();
    let game = clean.strip_prefix(TITLE_ROOT).map(|below| match pack(&m.packs, below) {
        Some(p) => p.path.clone(),
        None => any_case(&m.game, below),
    });
    Some(Place { user: any_case(&m.user, &clean), game })
}

/// The pack that is shown at this place, if one is.
fn pack<'a>(packs: &'a [Pack], below: &str) -> Option<&'a Pack> {
    let below = below.to_ascii_lowercase();
    let name = below.strip_prefix(MAIN)?.strip_prefix('/')?;
    packs.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

impl Place {
    /// The file or folder to read.
    fn there(&self) -> Option<&Path> {
        if self.user.exists() {
            return Some(&self.user);
        }
        self.game.as_deref().filter(|g| g.exists())
    }
}

fn answer(e: &std::io::Error) -> u32 {
    match e.kind() {
        ErrorKind::NotFound => ENOENT,
        ErrorKind::AlreadyExists => EEXIST,
        ErrorKind::PermissionDenied => EPERM,
        ErrorKind::DirectoryNotEmpty => ENOTEMPTY,
        ErrorKind::NotADirectory => ENOTDIR,
        _ => EIO,
    }
}

fn done(r: std::io::Result<()>) -> u64 {
    r.map_or_else(|e| answer(&e), |()| OK).into()
}

fn path(c: &Cpu, r: usize) -> Result<Place, u64> {
    place(&text(c.gpr[r] as u32)).ok_or(EPERM.into())
}

macro_rules! or_return {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(e) => return e,
        }
    };
}

pub fn open(c: &mut Cpu) -> u64 {
    let (flags, fd) = (c.gpr[4] as u32, c.gpr[5] as u32);
    let p = or_return!(path(c, 3));
    if crate::machine::TRACE.load(std::sync::atomic::Ordering::Relaxed) > 0 {
        let found = if p.there().is_some() { "" } else { ", which is not there" };
        crate::report::log(&format!("opens {}{found}", text(c.gpr[3] as u32)));
    }
    let writes = flags & 3 != 0;
    let mut o = OpenOptions::new();
    o.read(flags & 3 != 1).write(writes);
    let target = if writes {
        // The first change makes the player's own copy.
        if let Some(from) = p.game.as_ref().filter(|g| g.is_file() && !p.user.exists() && flags & 0x200 == 0) {
            let folder = p.user.parent().map_or(Ok(()), std::fs::create_dir_all);
            if let Err(e) = folder.and_then(|()| std::fs::copy(from, &p.user)) {
                return answer(&e).into();
            }
        }
        if flags & 0x40 != 0 {
            o.create(true).create_new(flags & 0x80 != 0);
            if let Some(folder) = p.user.parent() {
                or_return!(std::fs::create_dir_all(folder).map_err(|e| u64::from(answer(&e))));
            }
        }
        o.truncate(flags & 0x200 != 0);
        p.user.as_path()
    } else {
        match p.there() {
            Some(t) if t.is_dir() => return EISDIR.into(),
            Some(t) => t,
            None => return ENOENT.into(),
        }
    };
    match o.open(target) {
        Ok(file) => {
            write(fd, keep(Open::File { file, append: flags & 0x400 != 0 }));
            OK.into()
        }
        Err(e) => answer(&e).into(),
    }
}

fn with_file(id: u32, f: impl FnOnce(&mut File, bool) -> std::io::Result<()>) -> u64 {
    let Some(o) = opened(id) else { return EBADF.into() };
    match &mut *lock(&o) {
        Open::File { file, append } => done(f(file, *append)),
        Open::Folder { .. } => EBADF.into(),
    }
}

pub fn read_file(c: &mut Cpu) -> u64 {
    let (at, len, count) = (c.gpr[4] as u32, c.gpr[5] as usize, c.gpr[6] as u32);
    give(count, 0u64);
    with_file(c.gpr[3] as u32, |file, _| {
        // The system writes this for us, and would fail on a watched page instead of stopping.
        crate::watch::open(at, u32::try_from(len).unwrap_or(u32::MAX));
        let to = bytes(at, len);
        let mut n = 0;
        while n < len {
            match file.read(&mut to[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        give(count, n as u64);
        Ok(())
    })
}

pub fn write_file(c: &mut Cpu) -> u64 {
    let (at, len, count) = (c.gpr[4] as u32, c.gpr[5] as usize, c.gpr[6] as u32);
    give(count, 0u64);
    with_file(c.gpr[3] as u32, |file, append| {
        if append {
            file.seek(SeekFrom::End(0))?;
        }
        file.write_all(bytes(at, len))?;
        give(count, len as u64);
        Ok(())
    })
}

pub fn close(c: &mut Cpu) -> u64 {
    let gone = lock(&OPEN).get_or_insert_default().remove(&(c.gpr[3] as u32));
    if gone.is_some() { OK.into() } else { EBADF.into() }
}

pub fn seek(c: &mut Cpu) -> u64 {
    let (offset, whence, to) = (c.gpr[4] as i64, c.gpr[5], c.gpr[6] as u32);
    let from = match whence {
        0 if offset >= 0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        2 => SeekFrom::End(offset),
        _ => return EINVAL.into(),
    };
    with_file(c.gpr[3] as u32, |file, _| {
        write(to, file.seek(from)?);
        Ok(())
    })
}

fn describe(at: u32, m: &Metadata) {
    let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    write(at, if m.is_dir() { 0o040_777u32 } else { 0o100_666 });
    write(at + 4, 0u64);
    (0..3).for_each(|n| write(at + 12 + n * 8, time));
    write(at + 36, if m.is_dir() { 0 } else { m.len() });
    write(at + 44, 512u64);
}

pub fn stat(c: &mut Cpu) -> u64 {
    let p = or_return!(path(c, 3));
    match p.there().map(std::fs::metadata) {
        Some(Ok(m)) => {
            describe(c.gpr[4] as u32, &m);
            OK.into()
        }
        _ => ENOENT.into(),
    }
}

pub fn stat_open(c: &mut Cpu) -> u64 {
    let to = c.gpr[4] as u32;
    with_file(c.gpr[3] as u32, |file, _| {
        describe(to, &file.metadata()?);
        Ok(())
    })
}

pub fn make_folder(c: &mut Cpu) -> u64 {
    let p = or_return!(path(c, 3));
    if p.there().is_some() {
        return EEXIST.into();
    }
    done(std::fs::create_dir_all(&p.user))
}

pub fn remove_folder(c: &mut Cpu) -> u64 {
    done(std::fs::remove_dir(or_return!(path(c, 3)).user))
}

pub fn remove(c: &mut Cpu) -> u64 {
    done(std::fs::remove_file(or_return!(path(c, 3)).user))
}

pub fn rename(c: &mut Cpu) -> u64 {
    let (from, to) = (or_return!(path(c, 3)), or_return!(path(c, 4)));
    if to.there().is_some() {
        return EEXIST.into();
    }
    done(to.user.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::rename(from.user, to.user)))
}

pub fn truncate(c: &mut Cpu) -> u64 {
    let p = or_return!(path(c, 3));
    done(OpenOptions::new().write(true).open(p.user).and_then(|f| f.set_len(c.gpr[4])))
}

pub fn truncate_open(c: &mut Cpu) -> u64 {
    let size = c.gpr[4];
    with_file(c.gpr[3] as u32, |file, _| file.set_len(size))
}

pub fn open_folder(c: &mut Cpu) -> u64 {
    let asked = clean(&text(c.gpr[3] as u32)).unwrap_or_default();
    let p = or_return!(path(c, 3));
    let mut names = BTreeMap::from([(".".to_string(), true), ("..".into(), true)]);
    let mut any = false;
    for folder in [p.game.as_ref(), Some(&p.user)].into_iter().flatten() {
        let Ok(list) = std::fs::read_dir(folder) else { continue };
        any = true;
        for e in list.flatten() {
            names.insert(e.file_name().to_string_lossy().into_owned(), e.path().is_dir());
        }
    }
    if !any {
        return ENOENT.into();
    }
    if asked.strip_prefix(TITLE_ROOT).is_some_and(|below| below.eq_ignore_ascii_case(MAIN)) {
        names.extend(machine().packs.iter().map(|p| (p.name.clone(), false)));
    }
    write(c.gpr[4] as u32, keep(Open::Folder { entries: names.into_iter().collect(), next: 0 }));
    OK.into()
}

pub fn read_folder(c: &mut Cpu) -> u64 {
    let (to, count) = (c.gpr[4] as u32, c.gpr[5] as u32);
    let Some(o) = opened(c.gpr[3] as u32) else { return EBADF.into() };
    let Open::Folder { entries, next } = &mut *lock(&o) else { return EBADF.into() };
    bytes(to, 258).fill(0);
    let entry = entries.get(*next);
    if let Some((name, folder)) = entry {
        write(to, if *folder { 1u8 } else { 2 });
        write(to + 1, name.len().min(255) as u8);
        write_text(to + 2, 256, name);
        *next += 1;
    }
    write(count, if entry.is_some() { 258u64 } else { 0 });
    OK.into()
}

/// Not ours yet: what the game wants with it is written down, and it is told so.
pub fn control(c: &mut Cpu) -> u64 {
    crate::report::log(&format!("fcntl {:#x} is not ours yet: {:#x}", c.gpr[4], read::<u32>(c.gpr[5] as u32)));
    EINVAL.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_are_in_the_main_folder_only() {
        let packs = [Pack { name: "zz_mod.pk3".into(), path: "/mods/a.pk3".into() }];
        assert!(pack(&packs, "/USRDIR/main/ZZ_mod.pk3").is_some());
        for no in ["/USRDIR/zz_mod.pk3", "/USRDIR/main/pak.pk3", "/USRDIR/main", "/USRDIR/main/x/zz_mod.pk3"] {
            assert!(pack(&packs, no).is_none(), "{no}");
        }
    }

    #[test]
    fn paths_stay_inside() {
        assert_eq!(clean("/dev_hdd0//game/./x").as_deref(), Some("dev_hdd0/game/x"));
        assert_eq!(clean("/app_home/main/a.cfg").as_deref(), Some("dev_hdd0/game/NPUB30065/USRDIR/main/a.cfg"));
        for bad in ["/dev_hdd0/../../x", "..\\x", "C:/Windows", "/a/c:x"] {
            assert_eq!(clean(bad), None, "{bad}");
        }
    }
}
