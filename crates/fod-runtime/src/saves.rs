//! Saved data. The game does not open its save files itself: it calls one function, which asks it back what to do, file
//! by file. A save is a folder of small files; ours is `saves/<name>` in the player's folder.

use crate::guest::{bytes, read, text, write, write_text};
use crate::kernel::lock;
use crate::machine::{self, Call, machine, small};
use crate::report;
use crate::syscalls::a;
use fod_ppu::cpu::Cpu;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

pub const LIST: &[(&str, Call)] = &[
    ("cellSaveDataAutoLoad2", |c| {
        let ask = Ask { buffer: a(c, 3), stat: a(c, 4), file: a(c, 5), own: a(c, 7) };
        let name = text(a(c, 1));
        talk(c, &name, ask, false)
    }),
    ("cellSaveDataListAutoLoad", |c| from_list(c, false)),
    ("cellSaveDataListAutoSave", |c| from_list(c, true)),
];

const CALLER_SAID_NO: u64 = 0x8002_B401;
const NO_ACCESS: u64 = 0x8002_B402;
const BAD: u64 = 0x8002_B404;
const FAILURE: u64 = 0x8002_B407;

/// Title, subtitle and so on, as the game gives and gets them.
const ABOUT_SIZE: usize = 0x610;
/// Where we keep that: a name no file of the game's can have.
const ABOUT: &str = "about.fod-save";
/// How many files and folders are described at most.
const MOST: usize = 128;

/// What the game passes: its buffer, its functions and a word of its own.
#[derive(Clone, Copy)]
struct Ask {
    buffer: u32,
    stat: u32,
    file: u32,
    own: u32,
}

/// Room for the structures of one conversation. One at a time, as on the console.
#[derive(Clone, Copy)]
struct Room {
    result: u32,
    get: u32,
    set: u32,
    list: u32,
}
static ROOM: Mutex<Option<Room>> = Mutex::new(None);

fn room() -> Room {
    *lock(&ROOM).get_or_insert_with(|| Room {
        result: small(0x20),
        get: small(0x700),
        set: small(0x40),
        list: small(MOST as u32 * 56),
    })
}

/// A name the game may use for a folder or file here, and nothing that leads elsewhere.
fn good_name(name: &str) -> bool {
    let fine = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    !name.is_empty() && name.len() < 32 && !name.starts_with('.') && name.bytes().all(fine)
}

fn folder(name: &str) -> PathBuf {
    machine().user.join("saves").join(name)
}

fn answer(room: Room) -> i32 {
    read(room.result)
}

/// Clears what both sides fill in and calls one of the game's functions.
fn ask(c: &mut Cpu, f: u32, own: u32, room: Room) -> i32 {
    bytes(room.result, 16).fill(0);
    write(room.result + 16, own);
    machine::call(c, f, &[room.result.into(), room.get.into(), room.set.into()]);
    answer(room)
}

/// Lets the game choose among the saves whose names begin as it says, then goes on with that one.
fn from_list(c: &mut Cpu, saving: bool) -> u64 {
    let (list, buffer, choose) = (a(c, 2), a(c, 3), a(c, 4));
    let (stat, file) = (a(c, 5), a(c, 6));
    let own = read::<u64>(c.gpr[1] as u32 + 0x70) as u32; // the ninth argument
    let prefixes = text(read(list + 8));
    let mut names: Vec<_> = std::fs::read_dir(folder(""))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| good_name(n) && prefixes.split('|').any(|p| n.starts_with(p)))
        .collect();
    names.sort();
    let r = room();
    let most = MOST.min(read::<u32>(buffer) as usize);
    names.truncate(most.max(names.len().min(MOST)));
    bytes(r.get, 76).fill(0);
    bytes(r.set, 0x40).fill(0);
    write(r.get, names.len() as u32);
    write(r.get + 4, names.len().min(most) as u32);
    write(r.get + 8, r.list);
    for (name, at) in names.iter().take(most).zip((r.list..).step_by(48)) {
        bytes(at, 48).fill(0);
        write_text(at, 32, name);
        if let Ok(about) = std::fs::read(folder(name).join(ABOUT))
            && about.len() == ABOUT_SIZE
        {
            bytes(at + 32, 8).copy_from_slice(&about[0x508..0x510]);
        }
    }
    match ask(c, choose, own, r) {
        0 => {}
        1 | 2 => return 0,
        _ => return CALLER_SAID_NO,
    }
    let name = text(read(r.set));
    talk(c, &name, Ask { buffer, stat, file, own }, saving)
}

/// The conversation about one save: what there is, then file by file.
fn talk(c: &mut Cpu, name: &str, with: Ask, saving: bool) -> u64 {
    if !good_name(name) {
        return BAD;
    }
    let place = folder(name);
    let there = place.is_dir();
    report::log(&format!("{} {name}{}", if saving { "saving" } else { "loading" }, if there { "" } else { " (new)" }));
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut times = BTreeMap::new();
    for e in std::fs::read_dir(&place).into_iter().flatten().flatten() {
        let Ok(content) = std::fs::read(e.path()) else { return NO_ACCESS };
        let time = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let file = e.file_name().to_string_lossy().into_owned();
        times.insert(file.clone(), time.map_or(0, |t| t.as_secs()));
        files.insert(file, content);
    }
    let mut about = files.remove(ABOUT).filter(|a| a.len() == ABOUT_SIZE);

    // What there is.
    let r = room();
    bytes(r.get, 0x6A8).fill(0);
    bytes(r.set, 0x40).fill(0);
    let latest = times.values().copied().max().unwrap_or(0);
    let size: usize = files.values().map(|f| f.len().div_ceil(1024)).sum();
    let listed = files.len().min(MOST).min(read::<u32>(with.buffer + 4) as usize);
    write(r.get, 40 << 20);
    write(r.get + 4, u32::from(!there));
    (0..3).for_each(|n| write(r.get + 8 + n * 8, latest));
    write_text(r.get + 32, 32, name);
    if let Some(about) = &about {
        bytes(r.get + 64, ABOUT_SIZE).copy_from_slice(about);
    }
    write(r.get + 1620, if there { size as u32 + 35 } else { 0 });
    write(r.get + 1624, 35u32);
    write(r.get + 1628, files.len() as u32);
    write(r.get + 1632, listed as u32);
    write(r.get + 1636, r.list);
    for ((name, content), at) in files.iter().take(listed).zip((r.list..).step_by(56)) {
        bytes(at, 56).fill(0);
        let kind = CONTENT.iter().position(|c| c == name).map_or(0, |n| n as u32 + 2);
        write(at, kind);
        write(at + 8, content.len() as u64);
        (0..3).for_each(|n| write(at + 16 + n * 8, times[name]));
        write_text(at + 40, 13, name);
    }
    match ask(c, with.stat, with.own, r) {
        0 => {}
        1 => return 0,
        _ => return CALLER_SAID_NO,
    }
    let mut changed = false;
    match read::<u32>(r.set) {
        0 if !there => return BAD,
        0 => {}
        at => {
            about = Some(bytes(at, ABOUT_SIZE).to_vec());
            changed = true;
        }
    }
    if matches!(read::<u32>(r.set + 4) & 0xFFFE_FFFF, 2 | 3) {
        files.clear();
        changed = true;
    }

    if with.file == 0 {
        return BAD;
    }

    // File by file, until the game says it is done.
    write(r.get, 0u32);
    let mut outcome = 0;
    loop {
        bytes(r.get + 4, 64).fill(0);
        bytes(r.set, 48).fill(0);
        match ask(c, with.file, with.own, r) {
            0 => {}
            1 | 2 => break,
            _ => {
                outcome = CALLER_SAID_NO;
                break;
            }
        }
        let word = |n: u32| read::<u32>(r.set + n);
        let (what, kind, offset, size) = (word(0), word(8), word(32) as usize, word(36) as usize);
        let file = match kind {
            0 | 1 => text(word(28)),
            2..=5 => CONTENT[kind as usize - 2].into(),
            _ => return BAD,
        };
        if !good_name(&file) || word(40) < word(36) && what != 2 {
            return BAD;
        }
        report::log(&format!(
            "  {} {file}: {size} bytes at {offset}",
            ["read", "write", "delete", "change"][what as usize & 3]
        ));
        let done = match what {
            0 => {
                let Some(content) = files.get(&file).and_then(|f| f.get(offset..)).filter(|f| !f.is_empty()) else {
                    return FAILURE;
                };
                let n = size.min(content.len());
                bytes(word(44), n).copy_from_slice(&content[..n]);
                n
            }
            1 | 3 => {
                let content = files.entry(file).or_default();
                let end = offset + size;
                if content.len() < end || what == 1 {
                    content.resize(end, 0);
                }
                content[offset..end].copy_from_slice(bytes(word(44), size));
                changed = true;
                size
            }
            2 => {
                if files.remove(&file).is_none() {
                    return FAILURE;
                }
                changed = true;
                0
            }
            _ => return BAD,
        };
        write(r.get, done as u32);
    }
    if saving && changed && outcome == 0 {
        if let Some(about) = about {
            files.insert(ABOUT.into(), about);
        }
        if let Err(e) = keep(name, &files) {
            report::log(&format!("the save {name} could not be written: {e}"));
            return NO_ACCESS;
        }
    }
    outcome
}

const CONTENT: [&str; 4] = ["ICON0.PNG", "ICON1.PAM", "PIC1.PNG", "SND0.AT3"];

/// Writes a save as a whole: the old one stays until the new one is complete.
fn keep(name: &str, files: &BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
    let (place, new, old) = (folder(name), folder(&format!(".{name}.new")), folder(&format!(".{name}.old")));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new)?;
    for (file, content) in files {
        std::fs::write(new.join(file), content)?;
    }
    if place.exists() {
        let _ = std::fs::remove_dir_all(&old);
        std::fs::rename(&place, &old)?;
    }
    std::fs::rename(&new, &place)?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::good_name;

    #[test]
    fn names_stay_in_the_folder() {
        assert!(good_name("NPUB30065-SETTINGS") && good_name("ICON0.PNG"));
        for bad in ["", "..", ".x", "a/b", "a\\b", "c:", &"x".repeat(33)] {
            assert!(!good_name(bad), "{bad}");
        }
    }
}
