//! `mod.json`: what a mod says about itself (docs/MODS.md).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const FILE: &str = "mod.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    /// The shape of this file. 1 today.
    pub v: u32,
    /// Its name for programs: small letters, digits and hyphens. Two mods with one name cannot both be used.
    pub id: String,
    pub name: String,
    pub version: String,
    pub authors: Vec<String>,
    pub about: String,
    /// It turns the game into another one. The player chooses one of these, or the classic game.
    pub mode: bool,
    /// Its library, without `lib` before it or `.dll` or `.so` after it. A mod of files alone has none.
    pub plugin: Option<String>,
    /// The folder of files the game is to find before its own, laid out as in the game's archives.
    pub files: Option<String>,
    /// Archives of such files.
    pub packs: Vec<String>,
    /// What the player must have added with the exporter: `uo` is United Offensive.
    pub needs: Vec<String>,
    /// Settings the player may change.
    pub options: Vec<Choice>,
}

/// One setting of a mod.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(flatten)]
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Kind {
    Switch {
        default: bool,
    },
    Number {
        default: f64,
        min: f64,
        max: f64,
    },
    Text {
        default: String,
    },
    /// One of a few words.
    One {
        default: String,
        of: Vec<String>,
    },
}

impl Kind {
    pub fn default(&self) -> Value {
        match self {
            Self::Switch { default } => (*default).into(),
            Self::Number { default, .. } => (*default).into(),
            Self::Text { default } | Self::One { default, .. } => default.clone().into(),
        }
    }

    /// The value if it fits, else the usual one: a file written by hand must not reach a plugin as it is.
    pub fn fit(&self, given: Option<&Value>) -> Value {
        let fits = match (self, given) {
            (Self::Switch { .. }, Some(v)) => v.is_boolean(),
            (Self::Number { min, max, .. }, Some(v)) => v.as_f64().is_some_and(|v| (*min..=*max).contains(&v)),
            (Self::Text { .. }, Some(v)) => v.is_string(),
            (Self::One { of, .. }, Some(v)) => v.as_str().is_some_and(|v| of.iter().any(|o| o == v)),
            (_, None) => false,
        };
        given.filter(|_| fits).cloned().unwrap_or_else(|| self.default())
    }
}

/// A mod in its folder.
#[derive(Clone, Debug)]
pub struct Mod {
    pub folder: PathBuf,
    pub manifest: Manifest,
}

/// A name of a file or folder inside the mod's own folder, and nowhere else.
fn inside(name: &str) -> bool {
    let path = Path::new(name);
    !name.is_empty()
        && !name.contains(':')
        && path.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
}

impl Mod {
    pub fn read(folder: &Path) -> Result<Self, String> {
        let path = folder.join(FILE);
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let wrong = |what: &str| format!("{}: {what}", path.display());
        // Some editors put a mark before the text.
        let manifest: Manifest =
            serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| wrong(&e.to_string()))?;
        let m = &manifest;
        if m.v != 1 {
            return Err(wrong(&format!("it is of a kind ({}) this version does not know", m.v)));
        }
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if m.id.is_empty() || m.id.len() > 48 || !m.id.chars().all(plain) {
            return Err(wrong("its id may have small letters, digits and hyphens only"));
        }
        if let Some(bad) = m.plugin.iter().chain(&m.files).chain(&m.packs).find(|n| !inside(n)) {
            return Err(wrong(&format!("{bad} is not in the mod's own folder")));
        }
        if let Some(bad) = m.needs.iter().find(|n| *n != "uo") {
            return Err(wrong(&format!("it needs {bad}, which this version does not know")));
        }
        Ok(Self { folder: folder.to_path_buf(), manifest })
    }

    /// Where its library is, for this system: in its folder, or for the mods that come with the game, beside that.
    pub fn library(&self, beside: &Path) -> Option<Result<PathBuf, String>> {
        let name = self.manifest.plugin.as_ref()?;
        let file = format!("{}{name}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        let places = [self.folder.join(&file), beside.join(&file)];
        Some(
            places
                .iter()
                .find(|p| p.is_file())
                .cloned()
                .ok_or_else(|| format!("{} has no {file}: it was not made for this system", self.folder.display())),
        )
    }
}

/// The mods in a folder of mods, by name.
pub fn all_in(folder: &Path) -> Vec<Result<Mod, String>> {
    let mut folders: Vec<PathBuf> =
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    folders.sort();
    folders.iter().filter(|f| f.join(FILE).is_file()).map(|f| Mod::read(f)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(v: &Value) -> Result<Mod, String> {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(FILE), format!("\u{feff}{v}")).unwrap();
        Mod::read(folder.path())
    }

    #[test]
    fn a_manifest() {
        let options = json!([
            {"id": "speed", "name": "Speed", "type": "number", "default": 1.5, "min": 1, "max": 3},
            {"id": "who", "name": "Who", "type": "one", "default": "all", "of": ["all", "none"]},
        ]);
        let m = read(&json!({"v": 1, "id": "sprint", "name": "Sprint", "plugin": "sprint", "options": options}));
        let m = m.unwrap().manifest;
        assert_eq!((m.id.as_str(), m.mode, m.options.len()), ("sprint", false, 2));
        let speed = &m.options[0].kind;
        assert_eq!(speed.fit(Some(&json!(2))), json!(2));
        for bad in [json!(9), json!("fast"), Value::Null] {
            assert_eq!(speed.fit(Some(&bad)), json!(1.5));
        }
        assert_eq!(m.options[1].kind.fit(Some(&json!("some"))), json!("all"));
        assert_eq!(m.options[1].kind.fit(Some(&json!("none"))), json!("none"));
    }

    #[test]
    fn what_is_wrong_is_told() {
        for (v, says) in [
            (json!({"v": 2, "id": "a"}), "kind (2)"),
            (json!({"v": 1, "id": "A b"}), "small letters"),
            (json!({"v": 1, "id": "a", "plugin": "../x"}), "own folder"),
            (json!({"v": 1, "id": "a", "files": "C:\\x"}), "own folder"),
            (json!({"v": 1, "id": "a", "packs": ["/etc/x"]}), "own folder"),
            (json!({"v": 1, "id": "a", "needs": ["cod2"]}), "needs cod2"),
        ] {
            let e = read(&v).unwrap_err();
            assert!(e.contains(says), "{v}: {e}");
        }
    }
}
