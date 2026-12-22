//! What a new map needs that the console's makers prepared for their own maps only.
//!
//! Before the client connects to the match this computer hosts, it starts with the match's config strings, the models,
//! sounds, weapons and rules, read from a file made for each map and way to play: `maps/mp/cache/<map>.<type>.gamestate`.
//! Everything those name is registered then, once; after connecting the client only reads them again. A map from a mod
//! has no such file, and the client would start with none, so they are taken from the server, as it would send them.

use crate::known::{main as program, places};
use crate::shape::hosting;
use crate::tables::file;
use fod_runtime::calls;
use fod_runtime::guest::{self, bytes, read};
use fod_runtime::hooks::Request;

/// How many config strings there are.
const COUNT: usize = 0x800;
/// Where the texts begin: after where each config string begins.
const TEXTS: usize = COUNT * 4;
/// Room for the texts, each with a zero after it.
const ROOM: usize = 16_000;
/// The whole: then how much of the room is used.
const SIZE: usize = TEXTS + ROOM + 4;
/// The client's first start, before it has connected to anybody.
const FIRST: i32 = 1;

pub fn hooks() -> Vec<Request> {
    vec![crate::sources::hook(program::CL_InitCGame, 0, |c| {
        if read::<i32>(places::cls_state) == FIRST && hosting() && !ready_made() {
            fill();
        }
        c.next();
    })]
}

/// Whether the console's makers wrote the config strings of this map, played this way.
fn ready_made() -> bool {
    file(&path(), 0).is_some()
}

/// Where they would have written them.
fn path() -> String {
    let named = |name: &str| {
        let at = calls::with(|f| {
            let name = f.text(name);
            f.call(program::Cvar_VariableString, &[name.into()]) as u32
        });
        at.map(guest::text).unwrap_or_default()
    };
    format!("maps/mp/cache/{}.{}.gamestate", named("mapname"), named("g_gametype"))
}

/// The server's config strings.
fn served() -> Vec<(usize, &'static [u8])> {
    let text = |at: u32| {
        let all = bytes(at, ROOM);
        &all[..all.iter().position(|&b| b == 0).unwrap_or(ROOM)]
    };
    let at = |n: usize| read::<u32>(places::sv_configstrings + n as u32 * 4);
    (0..COUNT).filter(|&n| at(n) != 0).map(|n| (n, text(at(n)))).collect()
}

fn fill() {
    let (whole, left_out) = gamestate(&served());
    if let Some(n) = left_out {
        fod_runtime::report::log(&format!(
            "config string {n} and those after it do not fit in what a client keeps of them"
        ));
    }
    bytes(places::cl_gameState, SIZE).copy_from_slice(&whole);
}

/// The client's config strings, as it keeps them, and the first that did not fit. Its first byte is the empty text,
/// at which every empty one points.
fn gamestate(strings: &[(usize, &[u8])]) -> (Vec<u8>, Option<usize>) {
    let mut out = vec![0; SIZE];
    let mut used = 1;
    for &(n, text) in strings.iter().filter(|(n, text)| *n < COUNT && !text.is_empty()) {
        if used + text.len() + 1 > ROOM {
            out[TEXTS + ROOM..].copy_from_slice(&(used as u32).to_be_bytes());
            return (out, Some(n));
        }
        out[n * 4..][..4].copy_from_slice(&(used as u32).to_be_bytes());
        out[TEXTS + used..][..text.len()].copy_from_slice(text);
        used += text.len() + 1;
    }
    out[TEXTS + ROOM..].copy_from_slice(&(used as u32).to_be_bytes());
    (out, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(whole: &[u8], n: usize) -> u32 {
        u32::from_be_bytes(whole[n..][..4].try_into().unwrap())
    }

    #[test]
    fn as_the_client_keeps_them() {
        let (whole, left_out) = gamestate(&[(0, b"\\mapname\\mp_sicily"), (1, b""), (2, b"cod"), (0x7FF, b"x")]);
        assert_eq!((whole.len(), left_out), (0x5E84, None));
        assert_eq!([at(&whole, 0), at(&whole, 4), at(&whole, 8), at(&whole, 0x7FF * 4)], [1, 0, 20, 24]);
        assert_eq!(&whole[TEXTS..TEXTS + 26], b"\0\\mapname\\mp_sicily\0cod\0x\0");
        assert_eq!(at(&whole, TEXTS + ROOM), 26);
    }

    #[test]
    fn what_does_not_fit_is_told() {
        let long = vec![b'a'; 9_000];
        let (whole, left_out) = gamestate(&[(3, &long), (4, &long), (5, b"b")]);
        assert_eq!(left_out, Some(4));
        assert_eq!([at(&whole, 12), at(&whole, 16), at(&whole, 20)], [1, 0, 0]);
        assert_eq!(at(&whole, TEXTS + ROOM), 9_002);
    }
}
