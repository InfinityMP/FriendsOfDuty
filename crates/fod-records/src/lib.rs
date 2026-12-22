//! Friends of Duty's leaderboards on the Infinity network: each player's kills and deaths, as the game's own
//! leaderboards keep them, in one SQLite file, and the boards over HTTP, for the game and for the Infinity Launcher.
//! A program of its own, never part of the game.
//!
//! A ranked match counts when its players agree on it: each player's game reports the whole final scoreboard, and a
//! player's line is added to their career only when more than half of the other players give the same numbers
//! ([`matches`]).
//!
//! Adapted from Overbright's `ob-records` (GPL-3.0-or-later).
//!
//! Built on NobodyPlaysLonelyNow by anarqz, https://github.com/InfinityMP/NobodyPlaysLonelyNow

pub mod http;
pub mod matches;
pub mod store;

pub use http::{App, serve};
