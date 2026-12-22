//! Friends of Duty's leaderboards on the Infinity network: each player's kills and deaths, as the game's own
//! leaderboards keep them, in one SQLite file, and the boards over HTTP, for the game and for the Infinity Launcher.
//! A program of its own, never part of the game.
//!
//! Adapted from Overbright's `ob-records` (GPL-3.0-or-later).
//!
//! Built on NobodyPlaysLonelyNow by anarqz, https://github.com/InfinityMP/NobodyPlaysLonelyNow

pub mod http;
pub mod store;

pub use http::{App, serve};
