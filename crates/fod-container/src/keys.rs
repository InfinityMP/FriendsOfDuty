//! The player's key file (docs/KEYS.md). A plain text file:
//!
//! ```text
//! # comment
//! [pkg]
//! key = <32 hex digits>
//! [self.npdrm.1]
//! erk = <64 hex digits>
//! riv = <32 hex digits>
//! ```

use crate::{Error, Result, bad};
use std::collections::BTreeMap;

pub type Key16 = [u8; 16];

/// The names a complete file has, and their length in bytes.
pub const NEEDED: [(&str, usize); 9] = [
    ("pkg.key", 16),
    ("rap.key", 16),
    ("rap.pbox", 16),
    ("rap.e1", 16),
    ("rap.e2", 16),
    ("npdrm.klic_key", 16),
    ("npdrm.klic_free", 16),
    ("self.npdrm.1.erk", 32),
    ("self.npdrm.1.riv", 16),
];

#[derive(Clone, Default)]
pub struct KeySet(BTreeMap<String, Vec<u8>>);

/// Never prints a key.
impl std::fmt::Debug for KeySet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "KeySet({} keys)", self.0.len())
    }
}

impl KeySet {
    pub fn parse(text: &str) -> Result<Self> {
        let mut keys = BTreeMap::new();
        let mut section = String::new();
        for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.split(['#', ';']).next().unwrap_or("").trim();
            let at = i + 1;
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name.trim().to_ascii_lowercase();
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                return bad(format!("line {at} of the key file is not `name = value`"));
            };
            let name = name.trim().to_ascii_lowercase();
            let full = if section.is_empty() { name } else { format!("{section}.{name}") };
            let Some(bytes) = unhex(value) else {
                return bad(format!("line {at} of the key file ({full}) is not hexadecimal"));
            };
            keys.insert(full, bytes);
        }
        Ok(Self(keys))
    }

    /// What is absent or has the wrong length.
    pub fn problems(&self) -> Vec<String> {
        NEEDED
            .iter()
            .filter_map(|&(name, len)| match self.0.get(name) {
                None => Some(format!("{name} is missing")),
                Some(k) if k.len() != len => Some(format!("{name} is {} bytes, not {len}", k.len())),
                Some(_) => None,
            })
            .collect()
    }

    pub fn get<const N: usize>(&self, name: &str) -> Result<[u8; N]> {
        self.0.get(name).and_then(|k| k.as_slice().try_into().ok()).ok_or_else(|| Error::MissingKey(name.to_string()))
    }

    pub fn insert(&mut self, name: &str, value: &[u8]) {
        self.0.insert(name.to_string(), value.to_vec());
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<u8> =
        text.chars().filter(|c| !c.is_whitespace()).map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
    if digits.is_empty() || !digits.len().is_multiple_of(2) {
        return None;
    }
    Some(digits.chunks(2).map(|p| p[0] << 4 | p[1]).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_and_comments() {
        let k =
            KeySet::parse("# mine\n[pkg]\nkey = 00112233445566778899AABBCCDDEEFF ; x\n\n[Self.NPDRM.1]\nriv=0011\n")
                .unwrap();
        assert_eq!(k.get::<16>("pkg.key").unwrap()[15], 0xFF);
        assert!(k.get::<16>("self.npdrm.1.riv").is_err());
        let p = k.problems();
        assert!(p.contains(&"self.npdrm.1.riv is 2 bytes, not 16".to_string()));
        assert!(p.contains(&"rap.key is missing".to_string()));
        assert_eq!(format!("{k:?}"), "KeySet(2 keys)");
    }

    #[test]
    fn mistakes_name_the_line_but_not_the_value() {
        let e = KeySet::parse("[pkg]\nkey = 12Z4").unwrap_err().to_string();
        assert!(e.contains("line 2") && !e.contains("12Z4"), "{e}");
        assert!(KeySet::parse("just words").is_err());
    }
}
