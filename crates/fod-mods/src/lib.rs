//! Mods: finds the player's, loads them, and answers what their plugins ask of the game.
//!
//! What a plugin may use is in `fod-plugin`; docs/MODS.md tells how to write one. The launcher needs only what a mod says
//! about itself and what the player chose, and takes this without the part that is in the game (`host`).

pub mod choices;
pub mod manifest;

#[cfg(feature = "host")]
mod archives;
mod gamestate;
#[cfg(feature = "host")]
mod known;
#[cfg(feature = "host")]
pub mod load;
#[cfg(feature = "host")]
mod pack;
#[cfg(feature = "host")]
mod shape;
#[cfg(feature = "host")]
pub mod slots;
#[cfg(feature = "host")]
mod sources;
#[cfg(feature = "host")]
mod state;
#[cfg(feature = "host")]
mod tables;

#[cfg(feature = "host")]
pub use known::address;
