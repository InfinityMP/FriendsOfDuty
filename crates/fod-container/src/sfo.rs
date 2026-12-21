//! `PARAM.SFO`: the game's title, ID and version. Unlike the rest, little-endian.

use crate::{Error, Result, bad, be};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(u32),
}

#[derive(Clone, Debug, Default)]
pub struct Sfo(pub BTreeMap<String, Value>);

impl Sfo {
    pub fn parse(b: &[u8]) -> Result<Self> {
        let le32 = |off| be::array(b, off, "PARAM.SFO").map(u32::from_le_bytes);
        let le16 = |off| be::array(b, off, "PARAM.SFO").map(u16::from_le_bytes);
        if be::slice(b, 0, 4, "PARAM.SFO")? != b"\0PSF" {
            return bad("PARAM.SFO is not a PSF file");
        }
        let (names, data, count) = (le32(8)? as usize, le32(12)? as usize, le32(16)? as usize);
        if count > 256 {
            return bad("PARAM.SFO has too many entries");
        }
        let mut out = BTreeMap::new();
        for i in 0..count {
            let e = 0x14 + i * 0x10;
            let at = |base: usize, off: usize| base.checked_add(off).ok_or(Error::Truncated("PARAM.SFO"));
            let name = be::cstr(b, at(names, le16(e)? as usize)?, 64, "PARAM.SFO name")?;
            let value = be::slice(b, at(data, le32(e + 12)? as usize)?, le32(e + 4)? as usize, "PARAM.SFO value")?;
            let value = match le16(e + 2)? {
                0x0404 => Value::Number(u32::from_le_bytes(be::array(value, 0, "PARAM.SFO number")?)),
                _ => Value::Text(String::from_utf8_lossy(value).trim_end_matches('\0').to_string()),
            };
            out.insert(name, value);
        }
        Ok(Self(out))
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.0.get(name) {
            Some(Value::Text(t)) => Some(t),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_text_and_numbers() {
        let mut b = b"\0PSF\x01\x01\0\0".to_vec();
        for v in [0x34u32, 0x40, 2] {
            b.extend(v.to_le_bytes());
        }
        for (name, kind, len, off) in [(0u16, 0x0204u16, 4u32, 0u32), (6, 0x0404, 4, 4)] {
            b.extend(name.to_le_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(len.to_le_bytes());
            b.extend(len.to_le_bytes());
            b.extend(off.to_le_bytes());
        }
        assert_eq!(b.len(), 0x34);
        b.extend(b"TITLE\0LEVEL\0");
        b.extend(b"abc\0\x05\0\0\0");
        let s = Sfo::parse(&b).unwrap();
        assert_eq!(s.text("TITLE"), Some("abc"));
        assert_eq!(s.0["LEVEL"], Value::Number(5));
        assert!(Sfo::parse(&b[..0x42]).is_err());
    }
}
