//! Another network than the local one, which a plugin brings: playing online, for example.
//!
//! Rooms ([`crate::room`]) and lines ([`crate::link`]) stay ours. A provider answers searches, hears of the room this
//! computer keeps and says who may come into it. It also carries every datagram, both ways: it may change them on the
//! way (to encrypt them) and send them by another path. It tells players apart by addresses it makes up, and those are
//! all we ever see of them.

use crate::room::Listing;
use std::net::SocketAddr;
use std::time::Duration;

/// What becomes of a datagram that came to our socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inbound {
    /// It is ours, as it is.
    Pass,
    /// It is the provider's: we never see it.
    Taken,
    /// Another one in its place, from an address the provider made up.
    Give(Vec<u8>, SocketAddr),
}

/// A network for the rooms. Its functions are called on the network's own thread and on the game's: they must be quick,
/// and they must not call back into [`crate::Net`]. The [`Handle`](crate::Handle) is for that, and it may be used from
/// any thread.
pub trait Provider: Send + Sync {
    /// Our socket is ready. First of all, and once.
    fn start(&self, handle: crate::Handle);

    /// A datagram came to our socket.
    fn inbound(&self, data: &[u8], from: SocketAddr) -> Inbound;

    /// We send a datagram. True if the provider sent it, its own way; false to have it go as it is.
    fn outbound(&self, data: &[u8], to: SocketAddr) -> bool;

    /// Every few milliseconds, on the network's thread.
    fn tick(&self) {}

    /// The game looks for rooms. The answer goes to [`crate::Handle::found`], with the same `request`. False: the
    /// local network is searched instead.
    fn search(&self, request: u32) -> bool;

    /// The room we keep, each time what others see of it changes; `None` when we keep none any more.
    fn keeping(&self, room: Option<&Listing>);

    /// Whether the one at `from` may come into our room by this name.
    fn admit(&self, from: SocketAddr, name: &str) -> bool {
        let _ = (from, name);
        true
    }

    /// Our line to the one at `from` ended: a guest of ours, or the one whose room we were in. What we still send them, a
    /// goodbye, is to go out. `kicked`: we put them out.
    fn gone(&self, from: SocketAddr, kicked: bool) {
        let _ = (from, kicked);
    }

    /// How long to wait for the answer to a join: finding a path can take a while.
    fn patience(&self) -> Duration {
        crate::ENTER
    }

    /// The player asks to invite friends into the room they are in: on the console, its own screen for it. True if
    /// the provider shows one of its own; false, and the game is told nobody can be invited.
    fn invite(&self) -> bool {
        false
    }

    /// The player's friends, by name, as the provider knows them now. `None`: there is no list of friends, as on a
    /// console that is signed out.
    fn friends(&self) -> Option<Vec<String>> {
        None
    }

    /// Starts work for the console's leaderboards. A ticket, by which [`Provider::scored`] gives the answer; `None`
    /// if the provider keeps no leaderboards (the game is then told the player is signed out).
    fn score(&self, ask: ScoreAsk) -> Option<u32> {
        let _ = ask;
        None
    }

    /// The answer for a ticket of [`Provider::score`], once there is one. It is given once.
    fn scored(&self, ticket: u32) -> Option<ScoreAnswer> {
        let _ = ticket;
        None
    }
}

/// What the game asks of a leaderboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScoreAsk {
    /// The player's score on `board`, and what the game keeps beside it (at most [`GAME_INFO`] bytes).
    Record { board: u32, score: i64, info: Vec<u8> },
    /// `count` rows from the place `first` (1 is the best).
    Range { board: u32, first: u32, count: u32 },
    /// These players' rows.
    Players { board: u32, names: Vec<String> },
}

/// The most bytes the game keeps beside a score.
pub const GAME_INFO: usize = 64;

/// A row of a leaderboard.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScoreRow {
    pub name: String,
    /// Its place in the list, one after another, and its rank, which equal scores share.
    pub place: u32,
    pub rank: u32,
    pub score: i64,
    /// What the game keeps beside the score.
    pub info: Vec<u8>,
    /// When it was recorded, in milliseconds since 1970.
    pub at: u64,
}

/// The answer to a [`ScoreAsk`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScoreAnswer {
    /// The score is kept; the player's rank with it.
    Recorded { rank: u32 },
    /// Rows, and how many players the board has. For [`ScoreAsk::Players`], one for each name asked, in that order:
    /// `None` for a player with no score.
    Rows { rows: Vec<Option<ScoreRow>>, total: u32 },
    /// It could not be had: the leaderboards cannot be reached, or the player is not signed in.
    Failed,
}
