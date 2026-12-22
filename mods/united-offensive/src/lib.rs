//! United Offensive as a mode: what the console's game lacks of it, built on the plugin ABI alone (docs/MODS.md).
//!
//! Its files come from the player's own copy of the game, which the exporter adds; nothing of it is here.

mod animations;
mod effects;
mod gametypes;
mod menus;
mod scripts;
mod sounds;
mod sprint;
mod variables;
mod weapons;

use fod_plugin::Game;

fn load(game: Game) -> Result<(), String> {
    weapons::words(game)?;
    sounds::choose(game)?;
    sprint::add(game)?;
    animations::adapt(game)?;
    effects::adapt(game)?;
    menus::adapt(game)?;
    gametypes::adapt(game)?;
    scripts::add(game)?;
    variables::add(game)
}

fod_plugin::plugin!(load);
