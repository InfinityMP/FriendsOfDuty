//! Another network for the game's rooms, as a plugin brings it (`abi::Provider`), and what any thread may ask of ours.

use crate::state::{self, given};
use fod_net::Handle;
use fod_net::provider::{Inbound, Provider as NetProvider, ScoreAnswer, ScoreAsk, ScoreRow};
use fod_net::room::Listing;
use fod_plugin::abi::{self, Address, FoundRoom, Mod, Provider, RoomInfo, Rooms};
use std::cell::RefCell;
use std::ffi::{CString, c_char};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub static ROOMS: Rooms =
    Rooms { size: size_of::<Rooms>() as u32, provide, set_name, send, found, unreachable, chosen };

/// What the provider holds of our network, once it started.
static HANDLE: OnceLock<Handle> = OnceLock::new();

/// The longest datagram there is.
const DATAGRAM: usize = 65536;

fn address(a: SocketAddr) -> Address {
    match a {
        SocketAddr::V4(v4) => Address { ip: v4.ip().octets(), port: v4.port() },
        // Our socket is of IPv4 alone.
        SocketAddr::V6(_) => Address::default(),
    }
}

fn socket(a: Address) -> SocketAddr {
    (Ipv4Addr::from(a.ip), a.port).into()
}

/// A plugin's provider, as our network sees it.
struct Plugin(Provider);

// SAFETY: by the ABI, a provider's functions may be called from any thread, with its `user`.
unsafe impl Send for Plugin {}
// SAFETY: as above.
unsafe impl Sync for Plugin {}

// SAFETY, for every block below: the plugin's own functions, with its `user`, and texts, bytes and places that live
// until they return.
#[allow(clippy::undocumented_unsafe_blocks)]
impl NetProvider for Plugin {
    fn start(&self, handle: Handle) {
        let port = handle.port();
        let _ = HANDLE.set(handle);
        unsafe { (self.0.start)(self.0.user, port.into()) }
    }

    fn inbound(&self, data: &[u8], from: SocketAddr) -> Inbound {
        thread_local! {
            static OUT: RefCell<Vec<u8>> = RefCell::new(vec![0; DATAGRAM]);
        }
        OUT.with_borrow_mut(|out| {
            let (mut at, mut length) = (address(from), 0u32);
            let what = unsafe {
                let (size, p) = (data.len() as u32, out.as_mut_ptr());
                (self.0.inbound)(self.0.user, data.as_ptr(), size, &mut at, p, DATAGRAM as u32, &mut length)
            };
            match what {
                x if x == abi::Inbound::Pass as u32 => Inbound::Pass,
                x if x == abi::Inbound::Give as u32 && length as usize <= DATAGRAM => {
                    Inbound::Give(out[..length as usize].to_vec(), socket(at))
                }
                _ => Inbound::Taken,
            }
        })
    }

    fn outbound(&self, data: &[u8], to: SocketAddr) -> bool {
        unsafe { (self.0.outbound)(self.0.user, data.as_ptr(), data.len() as u32, address(to)) != 0 }
    }

    fn tick(&self) {
        unsafe { (self.0.tick)(self.0.user) }
    }

    fn search(&self, request: u32) -> bool {
        unsafe { (self.0.search)(self.0.user, request) != 0 }
    }

    fn keeping(&self, room: Option<&Listing>) {
        let Some(l) = room else { return unsafe { (self.0.keeping)(self.0.user, std::ptr::null()) } };
        let (owner, rest) = (CString::new(l.owner.clone()).unwrap_or_default(), l.rest());
        let info = RoomInfo {
            id: l.id,
            owner: owner.as_ptr(),
            players: l.players.into(),
            max: l.max,
            flags: l.flags,
            rest: rest.as_ptr(),
            rest_length: rest.len() as u32,
        };
        unsafe { (self.0.keeping)(self.0.user, &info) }
    }

    fn admit(&self, from: SocketAddr, name: &str) -> bool {
        let name = CString::new(name).unwrap_or_default();
        unsafe { (self.0.admit)(self.0.user, address(from), name.as_ptr()) != 0 }
    }

    fn gone(&self, from: SocketAddr, kicked: bool) {
        unsafe { (self.0.gone)(self.0.user, address(from), kicked.into()) }
    }

    fn patience(&self) -> Duration {
        match self.0.patience {
            0 => fod_net::ENTER,
            ms => Duration::from_millis(ms.into()),
        }
    }

    fn invite(&self) -> bool {
        unsafe { (self.0.invite)(self.0.user) != 0 }
    }

    fn friends(&self) -> Option<Vec<String>> {
        let mut out = vec![0u8; FRIENDS * 49];
        let count = unsafe { (self.0.friends)(self.0.user, out.as_mut_ptr().cast(), out.len() as u32) };
        let count = usize::try_from(count).ok()?;
        let names = out.split(|b| *b == 0).take(count.min(FRIENDS));
        Some(names.map(|n| String::from_utf8_lossy(n).into_owned()).filter(|n| !n.is_empty()).collect())
    }

    fn score(&self, ask: ScoreAsk) -> Option<u32> {
        let (mut texts, mut info) = (Vec::new(), Vec::new());
        let mut a = abi::ScoreAsk {
            kind: abi::SCORE_RECORD,
            board: 0,
            score: 0,
            info: std::ptr::null(),
            info_length: 0,
            first: 0,
            count: 0,
            names: std::ptr::null(),
        };
        match ask {
            ScoreAsk::Record { board, score, info: kept } => {
                info = kept;
                (a.board, a.score, a.info, a.info_length) = (board, score, info.as_ptr(), info.len() as u32);
            }
            ScoreAsk::Range { board, first, count } => {
                (a.kind, a.board, a.first, a.count) = (abi::SCORE_RANGE, board, first, count.min(ROWS as u32));
            }
            ScoreAsk::Players { board, names } => {
                texts = names.iter().take(ROWS).map(|n| CString::new(n.as_str()).unwrap_or_default()).collect();
                (a.kind, a.board, a.count) = (abi::SCORE_PLAYERS, board, texts.len() as u32);
            }
        }
        let pointers: Vec<*const c_char> = texts.iter().map(|t| t.as_ptr()).collect();
        a.names = pointers.as_ptr();
        let ticket = unsafe { (self.0.score)(self.0.user, &a) };
        drop(info);
        (ticket != 0).then_some(ticket)
    }

    fn scored(&self, ticket: u32) -> Option<ScoreAnswer> {
        let mut answer = abi::ScoreAnswer::default();
        let mut rows: Vec<abi::ScoreRow> = Vec::with_capacity(ROWS);
        let given = unsafe { (self.0.scored)(self.0.user, ticket, &mut answer, rows.as_mut_ptr(), ROWS as u32) };
        if given == 0 {
            return None;
        }
        // SAFETY: the plugin wrote that many rows, at most `ROWS`.
        unsafe { rows.set_len((answer.rows as usize).min(ROWS)) };
        Some(match answer.kind {
            abi::SCORE_RECORDED => ScoreAnswer::Recorded { rank: answer.number },
            abi::SCORE_ROWS => {
                let rows = rows.iter().map(|r| (r.has != 0).then(|| row(r))).collect();
                ScoreAnswer::Rows { rows, total: answer.number }
            }
            _ => ScoreAnswer::Failed,
        })
    }
}

/// The most friends and leaderboard rows the game is given at once.
const FRIENDS: usize = 100;
const ROWS: usize = 100;

fn row(r: &abi::ScoreRow) -> ScoreRow {
    let end = r.name.iter().position(|b| *b == 0).unwrap_or(r.name.len());
    ScoreRow {
        name: String::from_utf8_lossy(&r.name[..end]).into_owned(),
        place: r.place,
        rank: r.rank,
        score: r.score,
        info: r.info[..(r.info_length as usize).min(r.info.len())].to_vec(),
        at: r.at,
    }
}

unsafe extern "C" fn provide(me: *mut Mod, provider: *const Provider) -> i32 {
    let Some(m) = state::who(me) else { return 0 };
    // SAFETY: null, or the plugin's table, which begins with its size.
    let Some(p) = (unsafe { provider.as_ref() }) else { return 0 };
    if (p.size as usize) < size_of::<Provider>() {
        return 0;
    }
    state::provide(&m.id, Arc::new(Plugin(*p))).into()
}

unsafe extern "C" fn set_name(me: *mut Mod, name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let good = state::who(me).is_some() && fod_net::room::name(&name).is_some();
    (good && state::asked(|a| a.name = Some(name)).is_some()).into()
}

unsafe extern "C" fn send(data: *const u8, length: u32, to: Address) -> i32 {
    let Some(handle) = HANDLE.get() else { return 0 };
    if data.is_null() || length as usize > DATAGRAM {
        return 0;
    }
    // SAFETY: `length` bytes, by the ABI.
    let data = unsafe { std::slice::from_raw_parts(data, length as usize) };
    handle.send(data, socket(to)).into()
}

unsafe extern "C" fn found(request: u32, rooms: *const FoundRoom, count: u32) -> i32 {
    let Some(handle) = HANDLE.get() else { return 0 };
    if rooms.is_null() && count > 0 {
        return 0;
    }
    // SAFETY: `count` rooms, by the ABI.
    let rooms = if count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(rooms, count as usize) } };
    handle.found(request, rooms.iter().filter_map(listing).collect());
    1
}

/// A room as the plugin gives it.
fn listing(f: &FoundRoom) -> Option<(Listing, SocketAddr)> {
    let r = &f.room;
    // SAFETY: the room's text and bytes, by the ABI.
    let (owner, rest) = unsafe {
        let rest = if r.rest.is_null() { &[][..] } else { std::slice::from_raw_parts(r.rest, r.rest_length as usize) };
        (given(r.owner), rest)
    };
    let players = u16::try_from(r.players).ok()?;
    Some((Listing::with_rest(r.id, &owner, r.max, r.flags, players, rest)?, socket(f.at)))
}

unsafe extern "C" fn chosen(request: u32, room: *const FoundRoom) -> i32 {
    let Some(handle) = HANDLE.get() else { return 0 };
    // SAFETY: null, or a room, by the ABI.
    let Some((room, at)) = (unsafe { room.as_ref() }).and_then(listing) else { return 0 };
    handle.chosen(request, room, at);
    1
}

unsafe extern "C" fn unreachable(at: Address, refused: i32) -> i32 {
    let Some(handle) = HANDLE.get() else { return 0 };
    handle.unreachable(socket(at), refused != 0);
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_the_same_both_ways() {
        let a = Address { ip: [100, 64, 1, 2], port: 28960 };
        assert_eq!(socket(a).to_string(), "100.64.1.2:28960");
        assert_eq!(address(socket(a)), a);
        assert_eq!(address("[::1]:5".parse().unwrap()), Address::default());
    }
}
