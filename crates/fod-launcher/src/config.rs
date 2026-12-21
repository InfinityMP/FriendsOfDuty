//! The settings file. Ours is one reader of it; any other launcher may read and write it instead, so its shape is
//! part of what we promise (docs/CONFIG.md).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where the file lives, unless someone names another.
pub fn usual() -> Option<PathBuf> {
    let folder = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else if let Some(x) = std::env::var_os("XDG_CONFIG_HOME").filter(|x| !x.is_empty()) {
        PathBuf::from(x)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".config")
    };
    Some(folder.join("friends-of-duty").join("launcher.json"))
}

/// Where a game belongs when the player does not say: it is near a gigabyte, so not among the settings.
pub fn room() -> Option<PathBuf> {
    let folder = if cfg!(windows) {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
    } else if let Some(x) = std::env::var_os("XDG_DATA_HOME").filter(|x| !x.is_empty()) {
        PathBuf::from(x)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join(".local").join("share")
    };
    Some(folder.join("friends-of-duty"))
}

/// What the player's copy is made from. Their own files, which we only ever read.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    /// The game's package.
    pub pkg: Option<PathBuf>,
    /// Licence files, one or more.
    pub raps: Vec<PathBuf>,
    /// The console keys.
    pub keys: Option<PathBuf>,
}

impl Sources {
    /// All three are there.
    pub fn whole(&self) -> bool {
        self.pkg.is_some() && !self.raps.is_empty() && self.keys.is_some()
    }
}

/// One mod, as a folder or a single file. What a mod may do is settled with the plugin ABI; until then this only
/// records what the player has, so that nothing is lost when it arrives.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Mod {
    pub path: PathBuf,
    pub on: bool,
}

impl Default for Mod {
    fn default() -> Self {
        Self { path: PathBuf::new(), on: true }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The shape of this file. 1 today; a reader that finds a larger number should say so instead of guessing.
    pub v: u32,
    /// The folder the exporter made, which the game is played from. The game's own options live in `user` inside it.
    pub game: Option<PathBuf>,
    pub sources: Sources,
    pub mods: Vec<Mod>,
}

impl Default for Config {
    fn default() -> Self {
        Self { v: 1, game: None, sources: Sources::default(), mods: Vec::new() }
    }
}

impl Config {
    /// Reads it, or gives an empty one when there is none. A file that cannot be read is said to be in the way.
    pub fn read(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
        }
    }

    /// Writes it whole or not at all, so that a reader never sees half of it.
    pub fn write(&self, path: &Path) -> Result<(), String> {
        let fail = |e: std::io::Error| format!("{}: {e}", path.display());
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(fail)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())? + "\n";
        let aside = path.with_extension("new");
        std::fs::write(&aside, text).map_err(fail)?;
        std::fs::rename(&aside, path).map_err(fail)
    }

    /// Whether the folder it names holds a game that can be played.
    pub fn ready(&self) -> bool {
        self.game.as_deref().is_some_and(is_game)
    }
}

/// A folder the exporter has finished.
pub fn is_game(folder: &Path) -> bool {
    folder.join("game").join("mp.fodimg").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("deep").join("launcher.json");
        assert_eq!(Config::read(&path).expect("no file is not a fault"), Config::default());
        let c = Config {
            v: 1,
            game: Some("/games/fod".into()),
            sources: Sources {
                pkg: Some("/d/game.pkg".into()),
                raps: vec!["/d/a.rap".into(), "/d/b.rap".into()],
                keys: Some("/d/ps3.keys".into()),
            },
            mods: vec![Mod { path: "/d/mods/voices".into(), on: false }],
        };
        c.write(&path).expect("it is written");
        assert_eq!(Config::read(&path).expect("it is read"), c);
        assert!(c.sources.whole() && !Config::default().sources.whole());
    }

    #[test]
    fn a_file_we_cannot_make_sense_of_is_not_thrown_away() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("launcher.json");
        std::fs::write(&path, "{ this is not json").expect("written");
        assert!(Config::read(&path).is_err());
    }

    #[test]
    fn what_is_missing_from_the_file_has_a_usual_value() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("launcher.json");
        std::fs::write(&path, r#"{"game": "/games/fod"}"#).expect("written");
        let c = Config::read(&path).expect("it is read");
        assert_eq!((c.v, c.game, c.mods.len()), (1, Some("/games/fod".into()), 0));
    }
}
