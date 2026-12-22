//! Words between a plugin on the host and the same one on a player's computer, inside the commands the game itself sends
//! both ways: they arrive, in order. Their bytes are written as letters, which is all such a command can hold.

use super::host::send;
use crate::known::{game, main as program};
use crate::shape::{hosting, player, watching};
use crate::sources::{Given, WORD, command, hook};
use crate::state::{Ear, User, asked, live, who};
use fod_plugin::abi::{Entity, MessageCallback, Mod, NOBODY, Net};
use fod_runtime::calls;
use std::ffi::c_void;

pub static NET: Net = Net { size: size_of::<Net>() as u32, on, to_player, to_host };

const MOST: u32 = 400;

unsafe extern "C" fn on(me: *mut Mod, callback: MessageCallback, user: *mut c_void) -> i32 {
    let Some(m) = who(me) else { return 0 };
    asked(|a| a.ears.push(Ear { id: m.id.clone(), callback, user: User::new(user) })).is_some().into()
}

/// The command that carries these bytes.
fn wrap(id: &str, data: &[u8]) -> String {
    let mut out = format!("{WORD} {id} ");
    data.iter().for_each(|b| out += &format!("{b:02x}"));
    out
}

/// Whom it is for, and the bytes.
fn unwrap(line: &str) -> Option<(&str, Vec<u8>)> {
    let mut words = line.split_ascii_whitespace().skip(1);
    let (id, hex) = (words.next()?, words.next().unwrap_or_default());
    let digit = |b: u8| (b as char).to_digit(16);
    let one = |pair: &[u8]| Some((digit(pair[0])? << 4 | digit(*pair.get(1)?)?) as u8);
    let data: Option<Vec<u8>> = hex.as_bytes().chunks(2).map(one).collect();
    data.filter(|d| d.len() <= MOST as usize).map(|d| (id, d))
}

unsafe fn message(me: *mut Mod, data: *const u8, length: u32) -> Option<String> {
    if length > MOST || (length > 0 && data.is_null()) {
        return None;
    }
    // SAFETY: `length` bytes, by the ABI.
    let data = if length == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(data, length as usize) } };
    Some(wrap(&who(me)?.id, data))
}

unsafe extern "C" fn to_player(me: *mut Mod, to: Entity, data: *const u8, length: u32) -> i32 {
    // SAFETY: the caller's bytes.
    let Some(line) = (unsafe { message(me, data, length) }) else { return 0 };
    let there = if to == NOBODY { hosting() } else { player(to).is_some() };
    (there && send(to, true, &line)).into()
}

unsafe extern "C" fn to_host(me: *mut Mod, data: *const u8, length: u32) -> i32 {
    // SAFETY: the caller's bytes.
    let Some(line) = (unsafe { message(me, data, length) }).filter(|_| watching()) else { return 0 };
    let done = calls::with(|f| {
        let line = f.text(&line);
        f.call(program::CL_AddReliableCommand, &[line.into()])
    });
    done.is_some().into()
}

/// Gives a message to those it is for.
pub fn arrived(from: Entity, line: &str) {
    let Some((id, data)) = unwrap(line) else { return };
    for e in live().iter().flat_map(|l| &l.ears).filter(|e| e.id == id) {
        // SAFETY: the plugin's callback, on the game's main thread, with bytes that stay until it returns.
        unsafe { (e.callback)(from, data.as_ptr(), data.len() as u32, e.user.get()) };
    }
}

/// On the host: what players' computers send arrives as commands of theirs.
pub fn host_hook() -> fod_runtime::hooks::Request {
    // Before anybody is told of commands: this is none to them.
    hook(game::ClientCommand, i32::MAX, |c| {
        let from = c.int(0);
        let (first, line) = command();
        if first == WORD { arrived(from, &line) } else { c.next() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let data: Vec<u8> = (0..=255).collect();
        let line = wrap("sprint", &data);
        assert_eq!(unwrap(&line), Some(("sprint", data)));
        assert_eq!(unwrap(&wrap("a-b", &[])), Some(("a-b", Vec::new())));
        // The game cuts what is longer than 1023 letters.
        assert!(wrap(&"x".repeat(48), &[0; MOST as usize]).len() < 1000);
    }

    #[test]
    fn nonsense_is_no_message() {
        for line in ["Zfod", "Zfod a 1", "Zfod a zz", "Zfod a +1", &format!("Zfod a {}", "00".repeat(401))] {
            assert_eq!(unwrap(line).map(|u| u.1), None, "{line}");
        }
    }
}
