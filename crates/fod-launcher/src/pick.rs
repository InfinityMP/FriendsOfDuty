//! The system's own file picker, where the system has one.
//!
//! A Steam Deck in Game Mode has none: there is no desktop behind the game, and the portal there offers a
//! screenshot and a browser but no file chooser. On such a machine the launcher shows its own (`browse`).

use crate::pages::Slot;
use std::path::{Path, PathBuf};

/// What each slot is looking for: what to call it, and the names that fit.
fn wanted(slot: Slot) -> (&'static str, &'static [&'static str]) {
    match slot {
        Slot::Pkg => ("The game's package", &["*.pkg"]),
        Slot::Rap => ("Your licence", &["*.rap", "*.rif"]),
        Slot::Keys => ("The console keys", &["*.keys"]),
    }
}

/// Whether this system can show a picker of its own.
pub fn native() -> bool {
    #[cfg(windows)]
    {
        !in_game_mode()
    }
    #[cfg(not(windows))]
    {
        !in_game_mode() && way().is_some()
    }
}

/// Whether we are inside Steam's Game Mode, where there is no desktop to put a dialog on.
#[cfg(not(windows))]
pub fn in_game_mode() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_ascii_lowercase().contains("gamescope"))
}

#[cfg(windows)]
pub fn in_game_mode() -> bool {
    false
}

/// Asks the player for a file. `None` means they closed the picker without choosing.
///
/// This waits for them, as every file picker does; nothing else is going on while the Files page is up.
pub fn ask(slot: Slot, from: Option<&Path>) -> Result<Option<PathBuf>, String> {
    #[cfg(windows)]
    {
        windows_ask(slot, from)
    }
    #[cfg(not(windows))]
    {
        unix_ask(slot, from)
    }
}

// ---------------------------------------------------------------- the one Windows has

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    #[repr(C)]
    pub struct OpenFileName {
        pub size: u32,
        pub owner: *mut c_void,
        pub instance: *mut c_void,
        pub filter: *const u16,
        pub custom_filter: *mut u16,
        pub max_custom_filter: u32,
        pub filter_index: u32,
        pub file: *mut u16,
        pub max_file: u32,
        pub file_title: *mut u16,
        pub max_file_title: u32,
        pub initial_dir: *const u16,
        pub title: *const u16,
        pub flags: u32,
        pub file_offset: u16,
        pub file_extension: u16,
        pub default_ending: *const u16,
        pub ours: isize,
        pub hook: *mut c_void,
        pub template: *const u16,
        pub kept_pointer: *mut c_void,
        pub kept_word: u32,
        pub more_flags: u32,
    }

    unsafe extern "system" {
        #[link_name = "GetOpenFileNameW"]
        pub fn get_open_file_name(of: *mut OpenFileName) -> i32;
        #[link_name = "CommDlgExtendedError"]
        pub fn why() -> u32;
    }

    /// It draws the usual Explorer window, the file must be one that exists, and it leaves our own folder alone.
    pub const FLAGS: u32 = 0x0008_0000 | 0x0000_1000 | 0x0000_0800 | 0x0000_0008;
}

#[cfg(windows)]
fn windows_ask(slot: Slot, from: Option<&Path>) -> Result<Option<PathBuf>, String> {
    use std::os::windows::ffi::OsStrExt;
    let (name, endings) = wanted(slot);
    // Pairs of words, each ending in 0, and a 0 to close the list.
    let mut filter: Vec<u16> = Vec::new();
    for (shown, pattern) in [(name, endings.join(";")), ("Every file", "*.*".to_string())] {
        filter.extend(shown.encode_utf16().chain([0]));
        filter.extend(pattern.encode_utf16().chain([0]));
    }
    filter.push(0);
    let title: Vec<u16> = format!("Friends of Duty: {name}").encode_utf16().chain([0]).collect();
    let start: Option<Vec<u16>> = from
        .and_then(|f| if f.is_dir() { Some(f.to_path_buf()) } else { f.parent().map(Path::to_path_buf) })
        .map(|f| f.as_os_str().encode_wide().chain([0]).collect());
    let mut chosen = vec![0u16; 1 << 15];

    let mut of = win::OpenFileName {
        size: u32::try_from(size_of::<win::OpenFileName>()).map_err(|e| e.to_string())?,
        owner: std::ptr::null_mut(),
        instance: std::ptr::null_mut(),
        filter: filter.as_ptr(),
        custom_filter: std::ptr::null_mut(),
        max_custom_filter: 0,
        filter_index: 1,
        file: chosen.as_mut_ptr(),
        max_file: u32::try_from(chosen.len()).map_err(|e| e.to_string())?,
        file_title: std::ptr::null_mut(),
        max_file_title: 0,
        initial_dir: start.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
        title: title.as_ptr(),
        flags: win::FLAGS,
        file_offset: 0,
        file_extension: 0,
        default_ending: std::ptr::null(),
        ours: 0,
        hook: std::ptr::null_mut(),
        template: std::ptr::null_mut(),
        kept_pointer: std::ptr::null_mut(),
        kept_word: 0,
        more_flags: 0,
    };
    // SAFETY: every pointer above is to something that outlives this call, and `file` has room for `max_file`.
    let said = unsafe { win::get_open_file_name(&raw mut of) };
    if said == 0 {
        // SAFETY: asking why the last one in this thread gave nothing.
        let why = unsafe { win::why() };
        return if why == 0 { Ok(None) } else { Err(format!("the file picker would not open ({why:#x})")) };
    }
    let end = chosen.iter().position(|c| *c == 0).unwrap_or(chosen.len());
    let name = String::from_utf16_lossy(&chosen[..end]);
    Ok(Some(PathBuf::from(name)))
}

// ---------------------------------------------------------------- the one a Linux desktop has

/// The program that shows a file picker here: the one that belongs to this desktop, if we can tell.
#[cfg(not(windows))]
fn way() -> Option<&'static str> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_ascii_uppercase();
    let there = |p: &str| {
        std::env::var_os("PATH")
            .iter()
            .flat_map(|path| std::env::split_paths(path).collect::<Vec<_>>())
            .any(|d| d.join(p).is_file())
    };
    let order = if desktop.contains("KDE") { ["kdialog", "zenity"] } else { ["zenity", "kdialog"] };
    order.into_iter().find(|p| there(p))
}

#[cfg(not(windows))]
fn unix_ask(slot: Slot, from: Option<&Path>) -> Result<Option<PathBuf>, String> {
    use std::process::Command;
    let (name, endings) = wanted(slot);
    let way = way().ok_or("this system has no file picker of its own")?;
    let start = from
        .and_then(|f| if f.is_dir() { Some(f.to_path_buf()) } else { f.parent().map(Path::to_path_buf) })
        .unwrap_or_else(|| std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from));
    let title = format!("Friends of Duty: {name}");

    let mut c = Command::new(way);
    if way == "kdialog" {
        c.arg("--title").arg(&title).arg("--getopenfilename").arg(&start).arg(format!("{} (*)", endings.join(" ")));
    } else {
        c.arg("--file-selection").arg(format!("--title={title}"));
        c.arg(format!("--filename={}/", start.display()));
        c.arg(format!("--file-filter={name} | {}", endings.join(" ")));
        c.arg("--file-filter=Every file | *");
    }
    let out = c.output().map_err(|e| format!("{way}: {e}"))?;
    if !out.status.success() {
        // One means they closed it; anything else is a fault worth saying.
        return match out.status.code() {
            Some(1) => Ok(None),
            _ => Err(format!("{way}: {}", String::from_utf8_lossy(&out.stderr).trim())),
        };
    }
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok((!said.is_empty()).then(|| PathBuf::from(said)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_slot_knows_what_it_is_looking_for() {
        assert_eq!(wanted(Slot::Pkg).1, &["*.pkg"]);
        assert!(wanted(Slot::Rap).1.contains(&"*.rif"), "a licence may be written either way");
        for slot in Slot::ALL {
            let (name, endings) = wanted(slot);
            assert!(!name.is_empty() && !endings.is_empty());
            assert!(endings.iter().all(|e| e.starts_with("*.")), "{slot:?}");
        }
    }

    #[test]
    fn game_mode_is_known_by_what_started_us() {
        // Only meaningful away from Windows, where there is always a picker.
        if cfg!(windows) {
            assert!(!in_game_mode() && native());
        }
    }
}
