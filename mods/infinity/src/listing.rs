//! A room as Beholder lists it. A listing carries a name, a version, players and places, and at most eight short texts
//! (`meta`): the host's key for the encrypted line (`key`), the room's code (`code`), by which a friend or the Infinity
//! Launcher finds it, and what the game says about the room, compressed (`r0` to `r5`).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use fod_plugin::rooms::Room;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// The texts for the room, and the longest each may be.
const PIECES: usize = 6;
const PIECE: usize = 48;
/// The most bytes they carry.
pub const MOST: usize = PIECES * PIECE / 4 * 3;
/// The shape of what they carry: 2 is the game's mode, the room's number, its flags, and the rest deflated.
const FORM: u8 = 2;
/// The longest rest taken from a listing: the game's own limit is lower.
const REST: usize = 16 * 1024;
/// The letters of a room's code: no I, L, O or U, which are read as others.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const CODE: usize = 8;

/// The game's modes.
pub const CLASSIC: u8 = 0;
pub const UNITED_OFFENSIVE: u8 = 1;

/// What a listing of ours says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub key: [u8; 32],
    pub mode: u8,
    pub id: u64,
    pub flags: u32,
    pub rest: Vec<u8>,
}

/// The code of the room whose host has this key: 8 letters and digits, the same wherever it is worked out.
pub fn code(key: &[u8; 32]) -> String {
    let h = Sha256::new().chain_update(b"friends-of-duty/code\n").chain_update(key).finalize();
    let bits = u64::from_be_bytes(h[..8].try_into().unwrap_or_default());
    (0..CODE).map(|n| LETTERS[(bits >> (59 - 5 * n) & 31) as usize] as char).collect()
}

/// A code as a player may type it: in either case, with `O` for 0 and `I` or `L` for 1.
pub fn read_code(text: &str) -> Option<String> {
    let code: String = text
        .trim()
        .chars()
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    (code.len() == CODE && code.bytes().all(|b| LETTERS.contains(&b))).then_some(code)
}

/// The texts of a room's listing. None if what the game says about it is too long even compressed. Without `code`
/// while Beholder does not take one.
pub fn meta(key: &[u8; 32], mode: u8, room: &Room, with_code: bool) -> Option<Value> {
    let mut bytes = vec![FORM, mode];
    bytes.extend(room.id.to_be_bytes());
    bytes.extend(room.flags.to_be_bytes());
    bytes.extend(miniz_oxide::deflate::compress_to_vec(&room.rest, 10));
    if bytes.len() > MOST {
        return None;
    }
    let text = B64.encode(&bytes);
    let mut m = Map::new();
    m.insert("key".into(), B64.encode(key).into());
    if with_code {
        m.insert("code".into(), code(key).into());
    }
    for (n, piece) in text.as_bytes().chunks(PIECE).enumerate() {
        m.insert(format!("r{n}"), String::from_utf8_lossy(piece).into());
    }
    Some(m.into())
}

/// How long what the game says about the room is, compressed: for the log.
pub fn size(room: &Room) -> usize {
    14 + miniz_oxide::deflate::compress_to_vec(&room.rest, 10).len()
}

/// What a listing says. None for a listing that is not one of ours.
pub fn read(meta: &Value) -> Option<Listed> {
    let key: [u8; 32] = B64.decode(meta["key"].as_str()?).ok()?.try_into().ok()?;
    let mut text = String::new();
    for n in 0..PIECES {
        match meta[format!("r{n}")].as_str() {
            Some(piece) if piece.len() <= PIECE => text.push_str(piece),
            Some(_) => return None,
            None => break,
        }
    }
    let bytes = B64.decode(text).ok()?;
    let (&[FORM, mode], rest) = bytes.split_first_chunk::<2>()? else { return None };
    let (id, rest) = rest.split_first_chunk::<8>()?;
    let (flags, rest) = rest.split_first_chunk::<4>()?;
    let rest = miniz_oxide::inflate::decompress_to_vec_with_limit(rest, REST).ok()?;
    Some(Listed { key, mode, id: u64::from_be_bytes(*id), flags: u32::from_be_bytes(*flags), rest })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(rest: Vec<u8>) -> Room {
        Room { id: 0x0123_4567_89AB_CDEF, owner: "Ann".into(), players: 3, max: 16, flags: 5, rest }
    }

    #[test]
    fn a_room_goes_through_a_listing() {
        // As the game writes them: short texts in places much longer than they are.
        let mut rest = vec![0; 600];
        rest[..18].copy_from_slice(b"mp_carentan\0dm\0Ann");
        rest[300..305].copy_from_slice(b"\x01\x02\x03\x04\x05");
        let m = meta(&[9; 32], UNITED_OFFENSIVE, &room(rest.clone()), true).unwrap();
        let o = m.as_object().unwrap();
        assert!(o.len() <= 8 && o.iter().all(|(k, v)| k.len() <= 24 && v.as_str().unwrap().len() <= PIECE), "{m}");
        let listed = Listed { key: [9; 32], mode: UNITED_OFFENSIVE, id: 0x0123_4567_89AB_CDEF, flags: 5, rest };
        assert_eq!(read(&m), Some(listed));
        assert_eq!(m["code"].as_str(), Some(code(&[9; 32]).as_str()));
        assert!(meta(&[9; 32], CLASSIC, &room(vec![0; 600]), false).unwrap().get("code").is_none());
        assert!(size(&room(vec![0; 600])) < MOST);
    }

    #[test]
    fn codes_are_short_and_forgiving() {
        let c = code(&[1; 32]);
        assert_eq!(c.len(), CODE);
        assert_ne!(c, code(&[2; 32]));
        // The launcher's rule: letters, digits and '-', not starting with '-'.
        assert!(c.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()));
        assert_eq!(read_code(&format!(" {} ", c.to_lowercase())), Some(c.clone()));
        assert_eq!(read_code("O1LI2345"), Some("01112345".into()));
        assert_eq!(read_code("ABC"), None);
        assert_eq!(read_code("ABCDEFG!"), None);
    }

    #[test]
    fn too_much_is_not_listed_and_others_are_not_read() {
        let noise: Vec<u8> = (0..400u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        assert!(meta(&[1; 32], CLASSIC, &room(noise), true).is_none());
        assert!(read(&serde_json::json!({"code": "R7KQ"})).is_none());
        let m = meta(&[1; 32], CLASSIC, &room(vec![7; 10]), true).unwrap();
        let mut bad = m.clone();
        bad["r0"] = "x".repeat(PIECE + 1).into();
        assert!(read(&bad).is_none());
        let mut bad = m.clone();
        bad["key"] = "AAAA".into();
        assert!(read(&bad).is_none());
    }
}
