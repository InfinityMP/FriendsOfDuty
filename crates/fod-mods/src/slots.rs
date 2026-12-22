//! The number keys take up the weapon in a slot, as they do in the game on a computer: 1 the first gun, 2 the second, 3
//! the pistol, 4 the grenade and 5 the smoke grenade. The console's own `weaponslot` only goes on to another weapon, as a
//! controller has no number keys, and the controllers keep it as it is.

use crate::known::{client, main as program, places};
use crate::shape::{ask, state, watching};
use fod_runtime::guest::{self, read};
use fod_runtime::{calls, machine};

/// The command the number keys are bound to, followed by the name of a slot.
pub const COMMAND: &str = "fod_weaponslot";

/// The slots by their names, in the game's order: the first is numbered 1.
const SLOTS: [&str; 5] = ["primary", "primaryb", "pistol", "grenade", "smokegrenade"];

/// In a player's state: the weapon in each slot, a byte for each, by the slot's number.
const IN_SLOT: u32 = 0x338;
/// In `state::MOVE_FLAGS`: while this is set, the console's own command changes no weapon.
const NO_CHANGE: u32 = 0x4000;
/// Where the last snapshot has the player's `state::MOVE_FLAGS`, and the bit without which the console's own command
/// changes no weapon.
const SNAPSHOT_MOVE_FLAGS: u32 = 0x18;
const MAY_CHANGE: u32 = 0x2_0000;

/// Tells the game's console of the command. Once, when the game runs.
pub fn add() {
    calls::with(|f| {
        let name = f.text(COMMAND);
        let does = machine::own_function("a weapon's slot", |_| {
            choose();
            0
        });
        f.call(program::Cmd_AddCommand, &[name.into(), does.into()]);
    });
}

/// Takes up the weapon in the slot the command names, if there is one and it has ammunition: the console's own command
/// passes over those that have none.
fn choose() {
    let word = calls::with(|f| guest::text(f.call(program::Cmd_Argv, &[1u32.into()]) as u32)).unwrap_or_default();
    let Some(weapon) = number(&word).and_then(in_slot) else { return };
    // As the console's own command does before it changes the weapon.
    calls::with(|f| {
        let (name, value) = (f.text("reloadOverride"), f.text("0"));
        f.call(program::Cvar_Set, &[name.into(), value.into()])
    });
    ask(client::CG_SelectWeaponIndex, &[weapon.into()]);
}

/// A slot's number, by its name.
fn number(name: &str) -> Option<u32> {
    SLOTS.iter().position(|s| s.eq_ignore_ascii_case(name)).map(|n| n as u32 + 1)
}

/// The weapon in this slot, if the player may take it up now.
fn in_slot(slot: u32) -> Option<i32> {
    if !watching() {
        return None;
    }
    let player = places::cg_predicted_state;
    let snapshot: u32 = read(places::cg_snap);
    let held_back = read::<u32>(player + state::MOVE_FLAGS) & NO_CHANGE != 0;
    if held_back || read::<u32>(snapshot + SNAPSHOT_MOVE_FLAGS) & MAY_CHANGE == 0 {
        return None;
    }
    let weapon = i32::from(read::<u8>(player + IN_SLOT + slot));
    let loaded = || ask(client::BG_WeaponAmmo, &[player.into(), weapon.into()]) as i32 != 0;
    (weapon != 0 && loaded()).then_some(weapon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_numbered_from_one() {
        assert_eq!(["primary", "PrimaryB", "pistol", "grenade", "smokegrenade"].map(number), [1, 2, 3, 4, 5].map(Some));
        assert_eq!(["", "binocular", "primary "].map(number), [None; 3]);
    }
}
