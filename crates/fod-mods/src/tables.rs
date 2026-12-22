//! What the game offers its plugins: every table of the ABI, and the functions in it.
//!
//! None of them trusts what it is given: a number that means nothing gives 0, and so does everything that needs the game
//! while it does not run yet or on a thread that is not its own.

mod base;
mod host;
pub mod net;
mod rooms;
mod scripts;
mod show;

use fod_plugin::abi::{ABI, Api};
use std::ffi::CStr;

pub use base::{add_commands, file, run_later};

/// Hooks for what these tables themselves need, whatever the plugins want to be told of.
pub fn hooks() -> Vec<fod_runtime::hooks::Request> {
    let mut out = vec![crate::sources::held::hook(), net::host_hook()];
    out.extend(crate::sources::named_weapon());
    out.extend(host::hooks());
    out.extend(scripts::hooks());
    out.extend(show::hooks());
    out
}

const VERSION: &CStr = match CStr::from_bytes_with_nul(concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes()) {
    Ok(v) => v,
    Err(_) => panic!("a version has no zero in it"),
};

struct Shared(Api);
// SAFETY: it points to tables and a text that never change.
unsafe impl Sync for Shared {}

static API: Shared = Shared(Api {
    size: size_of::<Api>() as u32,
    abi: ABI,
    version: VERSION.as_ptr(),
    core: &base::CORE,
    memory: &base::MEMORY,
    hooks: &base::HOOKS,
    events: &base::EVENTS,
    entities: &host::ENTITIES_TABLE,
    players: &host::PLAYERS_TABLE,
    weapons: &host::WEAPONS_TABLE,
    world: &host::WORLD_TABLE,
    scripts: &scripts::SCRIPTS,
    screen: &show::SCREEN,
    scene: &show::SCENE,
    menus: &show::MENUS,
    console: &base::CONSOLE,
    files: &base::FILES,
    net: &net::NET,
    rooms: &rooms::ROOMS,
});

pub fn api() -> *const Api {
    &API.0
}
