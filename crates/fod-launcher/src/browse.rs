//! The launcher's own file picker, for machines with no desktop to put a dialog on.
//!
//! It is made for a handheld held in two hands: everything is reached by moving up and down a list, and nothing
//! has to be typed. The places worth starting from are offered by name, the memory card among them.

use crate::pages::Slot;
use std::path::{Path, PathBuf};

/// How many rows of a folder are shown at once.
pub const SHOWN: usize = 9;

/// One thing in the folder being looked at.
pub struct Row {
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    /// It is the kind of file this slot is asking for.
    pub fits: bool,
    pub size: Option<u64>,
}

/// A folder offered by name, so nobody has to walk there from the top.
pub struct Place {
    pub name: String,
    pub path: PathBuf,
}

/// Whether a name is the kind of file a slot wants. Only the name is read, so a folder of thousands stays quick.
pub fn fits(slot: Slot, name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    match slot {
        Slot::Pkg => n.ends_with(".pkg"),
        Slot::Rap => n.ends_with(".rap") || n.ends_with(".rif"),
        Slot::Keys => n.ends_with(".keys") || n == "ps3keys",
    }
}

/// The folders worth offering by name: where things are kept, and whatever is plugged in.
pub fn places() -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    let mut add = |name: &str, path: PathBuf| {
        if path.is_dir() && !out.iter().any(|p| p.path == path) {
            out.push(Place { name: name.to_uppercase(), path });
        }
    };
    if let Some(folder) = crate::find::beside() {
        add("BESIDE THE LAUNCHER", folder);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if let Some(home) = home {
        for name in ["Downloads", "Desktop", "Documents", "Games"] {
            add(name, home.join(name));
        }
        add("HOME", home);
    }
    // Whatever is plugged in: on a Steam Deck the memory card and anything in the port show up here.
    #[cfg(not(windows))]
    {
        let user = std::env::var("USER").unwrap_or_else(|_| "deck".into());
        for under in [PathBuf::from("/run/media").join(&user), PathBuf::from("/media").join(&user), "/run/media".into()]
        {
            if let Ok(entries) = std::fs::read_dir(&under) {
                let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
                found.sort();
                for path in found {
                    let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
                    add(&name, path);
                }
            }
        }
        add("THE WHOLE DISK", PathBuf::from("/"));
    }
    #[cfg(windows)]
    {
        for letter in 'A'..='Z' {
            add(&format!("{letter}:"), PathBuf::from(format!("{letter}:\\")));
        }
    }
    out
}

/// Which of the two columns the player is moving through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Places,
    List,
}

/// Walking the disk to find one file.
pub struct Browse {
    pub slot: Slot,
    pub at: PathBuf,
    pub rows: Vec<Row>,
    /// Which row is under the player's thumb.
    pub chosen: usize,
    /// The first row shown, so a long folder can be moved through.
    pub top: usize,
    /// Show every file, not only the ones that fit.
    pub all: bool,
    pub places: Vec<Place>,
    /// Which place is under the thumb, while the thumb is on that column.
    pub place: usize,
    pub side: Side,
    pub trouble: Option<String>,
}

impl Browse {
    /// Opens on the folder a file was last taken from, else the first place we know.
    pub fn new(slot: Slot, from: Option<&Path>) -> Self {
        let places = places();
        let at = from
            .and_then(|f| if f.is_dir() { Some(f.to_path_buf()) } else { f.parent().map(Path::to_path_buf) })
            .filter(|f| f.is_dir())
            .or_else(|| places.first().map(|p| p.path.clone()))
            .unwrap_or_else(|| PathBuf::from("."));
        let mut out = Self {
            slot,
            at,
            rows: Vec::new(),
            chosen: 0,
            top: 0,
            all: false,
            places,
            place: 0,
            side: Side::List,
            trouble: None,
        };
        out.read();
        out
    }

    /// Reads the folder being looked at, folders first and then files, each by name.
    pub fn read(&mut self) {
        self.rows.clear();
        (self.chosen, self.top) = (0, 0);
        let entries = match std::fs::read_dir(&self.at) {
            Ok(e) => e,
            Err(e) => {
                self.trouble = Some(format!("{}: {e}", self.at.display()));
                return;
            }
        };
        self.trouble = None;
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            // What the system hides stays hidden until the player asks for everything.
            if !self.all && name.starts_with('.') {
                continue;
            }
            let folder = entry.file_type().is_ok_and(|t| t.is_dir());
            let fits = !folder && fits(self.slot, &name);
            if !folder && !fits && !self.all {
                continue;
            }
            let size = entry.metadata().ok().filter(|_| !folder).map(|m| m.len());
            self.rows.push(Row { path, name, folder, fits, size });
        }
        self.rows.sort_by(|a, b| {
            b.folder.cmp(&a.folder).then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
        });
    }

    /// Goes into a folder.
    pub fn go(&mut self, to: PathBuf) {
        self.at = to;
        self.read();
    }

    /// Goes to the folder above, if there is one.
    pub fn up(&mut self) {
        if let Some(over) = self.at.parent().map(Path::to_path_buf) {
            self.go(over);
        }
    }

    /// Shows everything, or only what fits.
    pub fn show_all(&mut self, all: bool) {
        self.all = all;
        self.read();
    }

    /// Moves the thumb, keeping what is chosen on the screen.
    pub fn step(&mut self, by: isize) {
        if self.rows.is_empty() {
            (self.chosen, self.top) = (0, 0);
            return;
        }
        let many = self.rows.len() as isize;
        self.chosen = (self.chosen as isize + by).rem_euclid(many) as usize;
        self.top = self.top.min(self.chosen).max((self.chosen + 1).saturating_sub(SHOWN));
        self.top = self.top.min(self.rows.len().saturating_sub(SHOWN));
    }

    /// Moves the thumb down the column of places.
    pub fn step_place(&mut self, by: isize) {
        if !self.places.is_empty() {
            self.place = (self.place as isize + by).rem_euclid(self.places.len() as isize) as usize;
        }
    }

    /// The row the thumb is on.
    pub fn here(&self) -> Option<&Row> {
        self.rows.get(self.chosen)
    }

    /// The rows on the screen now, with the number of each.
    pub fn shown(&self) -> impl Iterator<Item = (usize, &Row)> {
        self.rows.iter().enumerate().skip(self.top).take(SHOWN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> tempfile::TempDir {
        let d = tempfile::tempdir().expect("a folder");
        let at = d.path();
        std::fs::write(at.join("Call Of Duty US.pkg"), b"x").expect("written");
        std::fs::write(at.join("notes.txt"), b"x").expect("written");
        std::fs::write(at.join("ps3.keys"), b"x").expect("written");
        std::fs::create_dir(at.join("exdata")).expect("made");
        d
    }

    #[test]
    fn only_what_fits_is_shown_until_everything_is_asked_for() {
        let d = folder();
        let mut b = Browse::new(Slot::Pkg, Some(d.path()));
        let names: Vec<&str> = b.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, vec!["exdata", "Call Of Duty US.pkg"], "folders first, then what fits");
        b.show_all(true);
        assert!(b.rows.iter().any(|r| r.name == "notes.txt"), "everything means everything");
    }

    #[test]
    fn each_slot_sees_its_own_files() {
        let d = folder();
        let keys = Browse::new(Slot::Keys, Some(d.path()));
        assert!(keys.rows.iter().any(|r| r.name == "ps3.keys"));
        assert!(!keys.rows.iter().any(|r| r.name.ends_with(".pkg")), "a package is not a key file");
        assert!(fits(Slot::Rap, "UP0002-NPUB30065_00.RAP"), "however it is written");
    }

    #[test]
    fn the_thumb_stays_on_the_screen() {
        let d = tempfile::tempdir().expect("a folder");
        for n in 0..30 {
            std::fs::create_dir(d.path().join(format!("folder{n:02}"))).expect("made");
        }
        let mut b = Browse::new(Slot::Pkg, Some(d.path()));
        assert_eq!((b.chosen, b.top), (0, 0));
        for _ in 0..12 {
            b.step(1);
        }
        assert_eq!(b.chosen, 12);
        assert!(b.chosen >= b.top && b.chosen < b.top + SHOWN, "chosen {} top {}", b.chosen, b.top);
        b.step(-1);
        assert!(b.chosen >= b.top && b.chosen < b.top + SHOWN);
        b.step(-100);
        assert!(b.chosen < b.rows.len() && b.chosen >= b.top, "it wraps round and stays in view");
    }

    #[test]
    fn the_two_columns_each_keep_their_own_place() {
        let d = folder();
        let mut b = Browse::new(Slot::Pkg, Some(d.path()));
        assert_eq!(b.side, Side::List, "it opens on the folder, where the files are");
        b.step(1);
        b.side = Side::Places;
        b.step_place(1);
        assert_eq!(b.chosen, 1, "moving the places left the list where it was");
        if !b.places.is_empty() {
            assert!(b.place < b.places.len());
            b.step_place(-5);
            assert!(b.place < b.places.len(), "it wraps round");
        }
    }

    #[test]
    fn going_in_and_back_out_again() {
        let d = folder();
        let mut b = Browse::new(Slot::Pkg, Some(d.path()));
        let into = b.rows.iter().find(|r| r.folder).expect("a folder").path.clone();
        b.go(into);
        assert!(b.rows.is_empty() && b.trouble.is_none(), "an empty folder is not a fault");
        b.up();
        assert!(b.rows.iter().any(|r| r.name.ends_with(".pkg")), "back where we were");
    }

    #[test]
    fn a_folder_we_cannot_read_says_so_rather_than_emptying_the_screen() {
        let mut b = Browse::new(Slot::Pkg, None);
        b.go(PathBuf::from("/nowhere-at-all/not-here"));
        assert!(b.trouble.is_some() && b.rows.is_empty());
    }
}
