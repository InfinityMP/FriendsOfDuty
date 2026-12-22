//! What the player chose about mods: `mods.json` in their own folder (docs/MODS.md).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const FILE: &str = "mods.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    /// The id of a mod that is a mode. None, or `classic`: the game as it was.
    pub mode: Option<String>,
    /// By id.
    pub mods: BTreeMap<String, One>,
    /// What a newer version wrote, which this one keeps.
    #[serde(flatten)]
    pub rest: BTreeMap<String, Value>,
}

/// What was chosen for one mod.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct One {
    pub on: bool,
    /// By the option's id.
    pub options: BTreeMap<String, Value>,
}

impl Choices {
    pub fn path(user: &Path) -> PathBuf {
        user.join(FILE)
    }

    /// What is in the file. Nothing is chosen if there is none, or it cannot be read.
    pub fn read(user: &Path) -> Self {
        let text = std::fs::read_to_string(Self::path(user)).unwrap_or_default();
        serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default()
    }

    pub fn write(&self, user: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(user)?;
        let part = user.join(FILE).with_extension("part");
        std::fs::write(&part, serde_json::to_string_pretty(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(part, Self::path(user))
    }

    pub fn is_on(&self, id: &str) -> bool {
        self.mods.get(id).is_some_and(|m| m.on)
    }

    pub fn option(&self, id: &str, option: &str) -> Option<&Value> {
        self.mods.get(id)?.options.get(option)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn there_and_back() {
        let folder = tempfile::tempdir().unwrap();
        let user = folder.path().join("user");
        assert_eq!(Choices::read(&user), Choices::default());
        let v = json!({"mode": "uo", "later": 1, "mods": {"sprint": {"on": true, "options": {"speed": 1.5}}}});
        let c: Choices = serde_json::from_value(v).unwrap();
        c.write(&user).unwrap();
        let back = Choices::read(&user);
        assert_eq!(back, c);
        assert!(back.is_on("sprint") && !back.is_on("other"));
        assert_eq!(back.option("sprint", "speed"), Some(&json!(1.5)));
        assert_eq!(back.rest["later"], json!(1));
        std::fs::write(Choices::path(&user), "{ broken").unwrap();
        assert_eq!(Choices::read(&user), Choices::default());
    }
}
