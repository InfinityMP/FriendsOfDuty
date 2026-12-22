//! Another network for the game's rooms, in Rust: what a mod for playing online is made of (`abi::Provider`).
//!
//! ```ignore
//! struct Online;
//! impl fod_plugin::rooms::Provider for Online { /* … */ }
//!
//! fn load(game: Game) -> Result<(), String> {
//!     game.provide(Online, 20_000).then_some(()).ok_or("another mod carries the rooms already".into())
//! }
//! ```

use crate::abi;
use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};

pub use abi::{Address, ROOM_CLOSED, ROOM_FULL, ROOM_HIDDEN};

/// A room as those outside it see it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Room {
    /// Made up by the one who keeps it.
    pub id: u64,
    /// The name of whoever keeps it.
    pub owner: String,
    pub players: u32,
    pub max: u32,
    pub flags: u32,
    /// The rest of what the game wrote about it for those outside, to carry as it is.
    pub rest: Vec<u8>,
}

/// What becomes of a datagram that came to the game's socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inbound {
    /// The game reads it as it is.
    Pass,
    /// It is the provider's: the game never sees it.
    Taken,
    /// The game reads this one in its place, as from this address.
    Give(Vec<u8>, Address),
}

/// A network of a mod's own. The game calls these on its network's thread and on its main thread: they must be quick,
/// and may use only [`Network`] of the game.
pub trait Provider: Send + Sync + 'static {
    /// The game's socket is ready, at `port`. First of all, and once.
    fn start(&self, port: u16) {
        let _ = port;
    }

    /// A datagram came to the game's socket.
    fn inbound(&self, data: &[u8], from: Address) -> Inbound;

    /// The game sends a datagram. True if the provider sent it, its own way.
    fn outbound(&self, data: &[u8], to: Address) -> bool;

    /// Every few milliseconds, on the network's thread.
    fn tick(&self) {}

    /// The game looks for rooms: the answer goes to [`Network::found`]. False: the local network is searched instead.
    fn search(&self, request: u32) -> bool;

    /// The room this computer keeps, each time what others see of it changes; `None` when it keeps none any more.
    fn keeping(&self, room: Option<Room>);

    /// Whether the one at `from` may come into this computer's room by this name.
    fn admit(&self, from: Address, name: &str) -> bool {
        let _ = (from, name);
        true
    }

    /// The line to the one at `from` ended: a guest of this computer's, or the one whose room it was in. What the game
    /// still sends them, a goodbye, is to go out. `kicked`: this computer put them out.
    fn gone(&self, from: Address, kicked: bool) {
        let _ = (from, kicked);
    }

    /// The player asks to invite friends into the room they are in. True if the provider shows a way of its own (a
    /// menu, for example); false, and the game is told nobody can be invited.
    fn invite(&self) -> bool {
        false
    }

    /// The player's friends, by name. `None`: there is no list of friends, as on a console that is signed out.
    fn friends(&self) -> Option<Vec<String>> {
        None
    }

    /// A request for the game's leaderboards: a ticket for [`Provider::scored`], or `None` if the provider keeps
    /// none.
    fn score(&self, ask: ScoreAsk) -> Option<u32> {
        let _ = ask;
        None
    }

    /// The answer for a ticket of [`Provider::score`], once there is one. It is asked for until it is given, and is
    /// given once.
    fn scored(&self, ticket: u32) -> Option<ScoreAnswer> {
        let _ = ticket;
        None
    }
}

/// A provider the plugin keeps a hold of too.
impl<P: Provider> Provider for std::sync::Arc<P> {
    fn start(&self, port: u16) {
        (**self).start(port)
    }
    fn inbound(&self, data: &[u8], from: Address) -> Inbound {
        (**self).inbound(data, from)
    }
    fn outbound(&self, data: &[u8], to: Address) -> bool {
        (**self).outbound(data, to)
    }
    fn tick(&self) {
        (**self).tick()
    }
    fn search(&self, request: u32) -> bool {
        (**self).search(request)
    }
    fn keeping(&self, room: Option<Room>) {
        (**self).keeping(room)
    }
    fn admit(&self, from: Address, name: &str) -> bool {
        (**self).admit(from, name)
    }
    fn gone(&self, from: Address, kicked: bool) {
        (**self).gone(from, kicked)
    }
    fn invite(&self) -> bool {
        (**self).invite()
    }
    fn friends(&self) -> Option<Vec<String>> {
        (**self).friends()
    }
    fn score(&self, ask: ScoreAsk) -> Option<u32> {
        (**self).score(ask)
    }
    fn scored(&self, ticket: u32) -> Option<ScoreAnswer> {
        (**self).scored(ticket)
    }
}

/// What the game asks of a leaderboard (`abi::ScoreAsk`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScoreAsk {
    /// The player's score on `board`, and what the game keeps beside it.
    Record { board: u32, score: i64, info: Vec<u8> },
    /// `count` rows from the place `first` (1 is the best).
    Range { board: u32, first: u32, count: u32 },
    /// These players' rows.
    Players { board: u32, names: Vec<String> },
}

/// A row of a leaderboard.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScoreRow {
    pub name: String,
    /// Its place in the list, one after another, and its rank, which equal scores share.
    pub place: u32,
    pub rank: u32,
    pub score: i64,
    /// What the game keeps beside the score: at most 64 bytes.
    pub info: Vec<u8>,
    /// When it was recorded, in milliseconds since 1970.
    pub at: u64,
}

/// The answer to a [`ScoreAsk`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScoreAnswer {
    /// The score is kept; the player's rank with it.
    Recorded { rank: u32 },
    /// Rows, and how many players the board has. For [`ScoreAsk::Players`], one for each name in that order: `None`
    /// for a player with no score.
    Rows { rows: Vec<Option<ScoreRow>>, total: u32 },
    /// It could not be had.
    Failed,
}

/// What any thread may ask of the game's network.
#[derive(Clone, Copy)]
pub struct Network(pub(crate) &'static abi::Rooms);

// SAFETY: the two functions used through it may be called from any thread, by the ABI.
unsafe impl Send for Network {}
// SAFETY: as above.
unsafe impl Sync for Network {}

impl Network {
    /// Sends a datagram from the game's socket, as it is.
    pub fn send(&self, data: &[u8], to: Address) -> bool {
        // SAFETY: the game's function, with bytes that live until it returns.
        unsafe { (self.0.send)(data.as_ptr(), data.len() as u32, to) != 0 }
    }

    /// Answers [`Provider::search`].
    pub fn found(&self, request: u32, rooms: &[(Room, Address)]) -> bool {
        let owners: Vec<CString> = rooms.iter().map(|r| crate::c(&r.0.owner)).collect();
        let found: Vec<abi::FoundRoom> = rooms
            .iter()
            .zip(&owners)
            .map(|((r, at), owner)| abi::FoundRoom { room: info(r, owner), at: *at })
            .collect();
        // SAFETY: as above; the texts and bytes the rooms point to live until it returns.
        unsafe { (self.0.found)(request, found.as_ptr(), found.len() as u32) != 0 }
    }

    /// The keeper of the room the game wants into, at `at`, cannot be reached (`refused`: it would not have us).
    pub fn unreachable(&self, at: Address, refused: bool) -> bool {
        // SAFETY: as above.
        unsafe { (self.0.unreachable)(at, refused.into()) != 0 }
    }

    /// Answers [`Provider::search`] with the one room the player chose: the game is shown it whatever it asked for.
    /// False on a game older than this.
    pub fn chosen(&self, request: u32, room: &Room, at: Address) -> bool {
        if (self.0.size as usize) < std::mem::offset_of!(abi::Rooms, chosen) + size_of::<usize>() {
            return false;
        }
        let owner = crate::c(&room.owner);
        let found = abi::FoundRoom { room: info(room, &owner), at };
        // SAFETY: as above.
        unsafe { (self.0.chosen)(request, &found) != 0 }
    }
}

fn info(r: &Room, owner: &CStr) -> abi::RoomInfo {
    abi::RoomInfo {
        id: r.id,
        owner: owner.as_ptr(),
        players: r.players,
        max: r.max,
        flags: r.flags,
        rest: r.rest.as_ptr(),
        rest_length: r.rest.len() as u32,
    }
}

/// # Safety
/// `data` is null with `length` 0, or has `length` bytes that live while the slice does.
unsafe fn bytes<'a>(data: *const u8, length: u32) -> &'a [u8] {
    if data.is_null() || length == 0 {
        return &[];
    }
    // SAFETY: the caller's promise.
    unsafe { std::slice::from_raw_parts(data, length as usize) }
}

/// A panic must not cross into the game: what panicked does as if it had not been asked.
fn quietly<T>(otherwise: T, work: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(otherwise)
}

/// # Safety
/// `user` is the `P` that `table` made it from.
unsafe fn provider<'a, P>(user: *mut c_void) -> &'a P {
    // SAFETY: the caller's promise; the provider is kept for as long as the program runs.
    unsafe { &*user.cast::<P>() }
}

unsafe extern "C" fn start<P: Provider>(user: *mut c_void, port: u32) {
    // SAFETY: the game gives back what `table` gave it.
    quietly((), || unsafe { provider::<P>(user) }.start(port as u16));
}

unsafe extern "C" fn inbound<P: Provider>(
    user: *mut c_void,
    data: *const u8,
    length: u32,
    from: *mut Address,
    out: *mut u8,
    out_size: u32,
    out_length: *mut u32,
) -> u32 {
    quietly(abi::Inbound::Taken as u32, || {
        // SAFETY: the game's bytes and places, as the ABI says.
        let (p, data, came) = unsafe { (provider::<P>(user), bytes(data, length), *from) };
        match p.inbound(data, came) {
            Inbound::Pass => abi::Inbound::Pass as u32,
            Inbound::Taken => abi::Inbound::Taken as u32,
            Inbound::Give(given, _) if given.len() > out_size as usize => abi::Inbound::Taken as u32,
            Inbound::Give(given, at) => {
                // SAFETY: `out` has room for `out_size` bytes, and the two places are the game's.
                unsafe {
                    out.copy_from_nonoverlapping(given.as_ptr(), given.len());
                    out_length.write(given.len() as u32);
                    from.write(at);
                }
                abi::Inbound::Give as u32
            }
        }
    })
}

unsafe extern "C" fn outbound<P: Provider>(user: *mut c_void, data: *const u8, length: u32, to: Address) -> i32 {
    // SAFETY: as above.
    quietly(1, || unsafe { provider::<P>(user).outbound(bytes(data, length), to) }.into())
}

unsafe extern "C" fn tick<P: Provider>(user: *mut c_void) {
    // SAFETY: as above.
    quietly((), || unsafe { provider::<P>(user) }.tick());
}

unsafe extern "C" fn search<P: Provider>(user: *mut c_void, request: u32) -> i32 {
    // SAFETY: as above.
    quietly(0, || unsafe { provider::<P>(user) }.search(request).into())
}

unsafe extern "C" fn keeping<P: Provider>(user: *mut c_void, room: *const abi::RoomInfo) {
    quietly((), || {
        // SAFETY: null, or the game's room with its text and bytes, as the ABI says.
        let room = unsafe { room.as_ref() }.map(|r| Room {
            id: r.id,
            // SAFETY: as above.
            owner: unsafe { crate::text(r.owner) }.into_owned(),
            players: r.players,
            max: r.max,
            flags: r.flags,
            // SAFETY: as above.
            rest: unsafe { bytes(r.rest, r.rest_length) }.to_vec(),
        });
        // SAFETY: as above.
        unsafe { provider::<P>(user) }.keeping(room);
    });
}

unsafe extern "C" fn admit<P: Provider>(user: *mut c_void, from: Address, name: *const c_char) -> i32 {
    // SAFETY: as above.
    quietly(0, || unsafe { provider::<P>(user).admit(from, &crate::text(name)) }.into())
}

unsafe extern "C" fn gone<P: Provider>(user: *mut c_void, from: Address, kicked: i32) {
    // SAFETY: as above.
    quietly((), || unsafe { provider::<P>(user) }.gone(from, kicked != 0));
}

unsafe extern "C" fn invite<P: Provider>(user: *mut c_void) -> i32 {
    // SAFETY: as above.
    quietly(0, || unsafe { provider::<P>(user) }.invite().into())
}

unsafe extern "C" fn friends<P: Provider>(user: *mut c_void, out: *mut c_char, size: u32) -> i32 {
    quietly(-1, || {
        // SAFETY: as above.
        let Some(names) = unsafe { provider::<P>(user) }.friends() else { return -1 };
        let mut written = 0usize;
        let mut count = 0;
        for name in names.iter().filter(|n| !n.is_empty() && !n.contains('\0')) {
            let end = written + name.len() + 1;
            if out.is_null() || end > size as usize {
                break;
            }
            // SAFETY: `out` has room for `size` bytes, and this name and its end fit.
            unsafe {
                out.add(written).cast::<u8>().copy_from_nonoverlapping(name.as_ptr(), name.len());
                out.add(end - 1).write(0);
            }
            written = end;
            count += 1;
        }
        count
    })
}

unsafe extern "C" fn score<P: Provider>(user: *mut c_void, ask: *const abi::ScoreAsk) -> u32 {
    quietly(0, || {
        // SAFETY: the game's request, as the ABI says.
        let Some(a) = (unsafe { ask.as_ref() }) else { return 0 };
        let ask = match a.kind {
            // SAFETY: as above.
            abi::SCORE_RECORD => ScoreAsk::Record {
                board: a.board,
                score: a.score,
                info: unsafe { bytes(a.info, a.info_length) }.to_vec(),
            },
            abi::SCORE_RANGE => ScoreAsk::Range { board: a.board, first: a.first, count: a.count },
            abi::SCORE_PLAYERS if !a.names.is_null() => {
                // SAFETY: `count` texts, as above.
                let names = unsafe { std::slice::from_raw_parts(a.names, a.count as usize) };
                // SAFETY: as above.
                let names = names.iter().map(|n| unsafe { crate::text(*n) }.into_owned()).collect();
                ScoreAsk::Players { board: a.board, names }
            }
            _ => return 0,
        };
        // SAFETY: as above.
        unsafe { provider::<P>(user) }.score(ask).unwrap_or(0)
    })
}

fn row(r: &ScoreRow) -> abi::ScoreRow {
    let mut out = abi::ScoreRow {
        has: 1,
        place: r.place,
        rank: r.rank,
        info_length: 0,
        score: r.score,
        at: r.at,
        name: [0; 48],
        info: [0; 64],
    };
    let name = r.name.as_bytes();
    let n = name.len().min(47);
    out.name[..n].copy_from_slice(&name[..n]);
    let k = r.info.len().min(64);
    out.info[..k].copy_from_slice(&r.info[..k]);
    out.info_length = k as u32;
    out
}

unsafe extern "C" fn scored<P: Provider>(
    user: *mut c_void,
    ticket: u32,
    answer: *mut abi::ScoreAnswer,
    rows: *mut abi::ScoreRow,
    room: u32,
) -> i32 {
    quietly(0, || {
        // SAFETY: as above.
        let Some(given) = unsafe { provider::<P>(user) }.scored(ticket) else { return 0 };
        let mut out = abi::ScoreAnswer::default();
        match given {
            ScoreAnswer::Recorded { rank } => (out.kind, out.number) = (abi::SCORE_RECORDED, rank),
            ScoreAnswer::Failed => out.kind = abi::SCORE_FAILED,
            ScoreAnswer::Rows { rows: list, total } => {
                (out.kind, out.number) = (abi::SCORE_ROWS, total);
                let none = abi::ScoreRow {
                    has: 0,
                    place: 0,
                    rank: 0,
                    info_length: 0,
                    score: 0,
                    at: 0,
                    name: [0; 48],
                    info: [0; 64],
                };
                for (n, r) in list.iter().take(if rows.is_null() { 0 } else { room as usize }).enumerate() {
                    // SAFETY: `rows` has room for `room` rows.
                    unsafe { rows.add(n).write(r.as_ref().map_or(none, row)) };
                    out.rows += 1;
                }
            }
        }
        // SAFETY: the game's place for the answer.
        if let Some(a) = unsafe { answer.as_mut() } {
            *a = out;
        }
        1
    })
}

/// The table of `provider`, which is kept for as long as the program runs.
pub(crate) fn table<P: Provider>(provider: P, patience: u32) -> abi::Provider {
    abi::Provider {
        size: size_of::<abi::Provider>() as u32,
        user: Box::into_raw(Box::new(provider)).cast(),
        start: start::<P>,
        inbound: inbound::<P>,
        outbound: outbound::<P>,
        tick: tick::<P>,
        search: search::<P>,
        keeping: keeping::<P>,
        admit: admit::<P>,
        gone: gone::<P>,
        patience,
        invite: invite::<P>,
        friends: friends::<P>,
        score: score::<P>,
        scored: scored::<P>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Echo(Mutex<Vec<String>>);

    impl Provider for Echo {
        fn inbound(&self, data: &[u8], from: Address) -> Inbound {
            match data {
                b"mine" => Inbound::Taken,
                b"big" => Inbound::Give(vec![7; 9], from),
                [] => panic!("a mistake of the mod's"),
                _ => Inbound::Give(data.iter().rev().copied().collect(), Address { ip: [100, 64, 0, 1], port: 9 }),
            }
        }
        fn outbound(&self, _: &[u8], _: Address) -> bool {
            false
        }
        fn search(&self, _: u32) -> bool {
            true
        }
        fn keeping(&self, room: Option<Room>) {
            self.0.lock().unwrap().push(format!("{room:?}"));
        }
        fn admit(&self, _: Address, name: &str) -> bool {
            name == "Ann"
        }
    }

    #[test]
    fn the_game_reaches_the_provider_through_the_table() {
        let t = table(Echo::default(), 5);
        let came = Address { ip: [1, 2, 3, 4], port: 5 };
        // What the game's network does with a datagram: what the provider said, and what it gave.
        let take = |data: &[u8]| {
            let (mut from, mut out, mut length) = (came, [0u8; 8], 0u32);
            // SAFETY: the table's own function, with places of the right sizes.
            let what = unsafe {
                (t.inbound)(t.user, data.as_ptr(), data.len() as u32, &mut from, out.as_mut_ptr(), 8, &mut length)
            };
            (what, out[..length as usize].to_vec(), from)
        };
        assert_eq!(take(b"mine").0, abi::Inbound::Taken as u32);
        let given = (abi::Inbound::Give as u32, b"cba".to_vec(), Address { ip: [100, 64, 0, 1], port: 9 });
        assert_eq!(take(b"abc"), given);
        assert_eq!(take(b"big").0, abi::Inbound::Taken as u32, "what does not fit is not given");
        assert_eq!(take(b"").0, abi::Inbound::Taken as u32, "a panic stays in the mod");
        let ann = crate::c("Ann");
        let rest = [1, 2];
        let room = abi::RoomInfo {
            id: 9,
            owner: ann.as_ptr(),
            players: 1,
            max: 4,
            flags: 0,
            rest: rest.as_ptr(),
            rest_length: 2,
        };
        // SAFETY: as above.
        unsafe {
            assert_eq!((t.admit)(t.user, came, ann.as_ptr()), 1);
            assert_eq!((t.admit)(t.user, came, crate::c("Bob").as_ptr()), 0);
            (t.keeping)(t.user, &room);
            (t.keeping)(t.user, std::ptr::null());
            let echo = provider::<Echo>(t.user);
            let said = echo.0.lock().unwrap();
            assert!(said[0].contains("owner: \"Ann\"") && said[0].contains("rest: [1, 2]") && said[1] == "None");
        }
    }
}
