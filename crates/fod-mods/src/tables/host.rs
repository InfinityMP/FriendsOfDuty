//! The match: things in the world, players, weapons and what happens. Mostly on the computer that hosts it.
//!
//! The game stops the whole match with an error when it is given something it does not know. So everything is looked up
//! before the game is asked.

use super::base;
use crate::known::{client as own, game, places};
use crate::shape::{
    ENTITIES, NONE, PLAYERS, TRACE, ask, axis, client, controls, ent, entity, from_steps, hosting, level, number,
    or_nobody, player, put_steps, put_vec3, script_text, stance, state, trace, used, vec3, watching,
};
use crate::sources::{muzzle, name_weapon, set_speed};
use crate::state::{give, give_text, given, lock};
use fod_plugin::abi::{
    Ammo, Controls, Entities, Entity, EntityField, Hurt, MessagePlace, NOBODY, Players, StateField, Trace, Vec3, WORLD,
    Weapon, Weapons, World,
};
use fod_runtime::calls;
use fod_runtime::guest::{self, read, write};
use fod_runtime::hooks::Request;
use std::ffi::c_char;
use std::sync::Mutex;

pub static ENTITIES_TABLE: Entities = Entities {
    size: size_of::<Entities>() as u32,
    count,
    exists,
    address,
    get_int,
    set_int,
    get_vec3,
    set_vec3,
    get_text,
    set_text,
    spawn,
    remove,
    link,
    find,
};

/// The players and their bodies have the first places for good.
const KEPT: i32 = 2 * PLAYERS;

fn count_of() -> i32 {
    if hosting() { read::<i32>(level::COUNT).clamp(0, ENTITIES) } else { 0 }
}

unsafe extern "C" fn count() -> i32 {
    count_of()
}
unsafe extern "C" fn exists(n: Entity) -> i32 {
    used(n).is_some().into()
}
unsafe extern "C" fn address(n: Entity) -> u32 {
    entity(n).unwrap_or(0)
}

unsafe extern "C" fn get_int(n: Entity, field: u32, out: *mut i32) -> i32 {
    use EntityField as F;
    let get = |e: u32| {
        Some(match field {
            f if f == F::Health as u32 => read(e + ent::HEALTH),
            f if f == F::CanBeHurt as u32 => read::<u8>(e + ent::CAN_BE_HURT).into(),
            f if f == F::Contents as u32 => read(e + ent::CONTENTS),
            f if f == F::Owner as u32 => or_nobody(read(e + ent::OWNER)),
            f if f == F::Type as u32 => read(e + ent::TYPE),
            f if f == F::NextThink as u32 => read(e + ent::NEXT_THINK),
            f if f == F::SpawnFlags as u32 => read(e + ent::SPAWN_FLAGS),
            f if f == F::Flags as u32 => read(e + ent::FLAGS),
            _ => return None,
        })
    };
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, used(n).and_then(get)) }
}

unsafe extern "C" fn set_int(n: Entity, field: u32, value: i32) -> i32 {
    use EntityField as F;
    let Some(e) = used(n) else { return 0 };
    match field {
        f if f == F::Health as u32 => {
            write(e + ent::HEALTH, value);
            let c: u32 = read(e + ent::CLIENT);
            if c != 0 {
                write(c + state::HEALTH, value);
            }
        }
        f if f == F::CanBeHurt as u32 => write(e + ent::CAN_BE_HURT, u8::from(value != 0)),
        f if f == F::Contents as u32 => write(e + ent::CONTENTS, value),
        f if f == F::Owner as u32 => {
            write(e + ent::OWNER, if (0..ENTITIES).contains(&value) { value as u32 } else { NONE });
        }
        f if f == F::Type as u32 => write(e + ent::TYPE, value),
        f if f == F::NextThink as u32 => write(e + ent::NEXT_THINK, value),
        f if f == F::SpawnFlags as u32 => write(e + ent::SPAWN_FLAGS, value),
        f if f == F::Flags as u32 => write(e + ent::FLAGS, value),
        _ => return 0,
    }
    1
}

unsafe extern "C" fn get_vec3(n: Entity, field: u32, out: *mut Vec3) -> i32 {
    use EntityField as F;
    let get = |e: u32| {
        let at = match field {
            f if f == F::Origin as u32 => ent::ORIGIN,
            f if f == F::Angles as u32 => ent::ANGLES,
            f if f == F::Mins as u32 => ent::MINS,
            f if f == F::Maxs as u32 => ent::MAXS,
            _ => return None,
        };
        Some(vec3(e + at))
    };
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, used(n).and_then(get)) }
}

unsafe extern "C" fn set_vec3(n: Entity, field: u32, value: Vec3) -> i32 {
    use EntityField as F;
    let Some(e) = used(n) else { return 0 };
    let person = player(n).is_some();
    match field {
        f if f == F::Origin as u32 && person => return put_player(n, value).into(),
        f if f == F::Origin as u32 => with_vector(game::G_SetOrigin, e, value),
        f if f == F::Angles as u32 && person => with_vector(game::SetClientViewAngle, e, value),
        f if f == F::Angles as u32 => with_vector(game::G_SetAngle, e, value),
        f if f == F::Mins as u32 => put_vec3(e + ent::MINS, value),
        f if f == F::Maxs as u32 => put_vec3(e + ent::MAXS, value),
        _ => return 0,
    }
    1
}

/// Calls a function that takes a thing and a vector.
fn with_vector(function: u32, e: u32, v: Vec3) {
    calls::with(|f| {
        let v = f.vector([v.x, v.y, v.z]);
        f.call(function, &[e.into(), v.into()])
    });
}

unsafe extern "C" fn get_text(n: Entity, field: u32, out: *mut c_char, size: u32) -> u32 {
    use EntityField as F;
    let Some(e) = used(n) else {
        // SAFETY: room for `size` bytes, by the ABI.
        return unsafe { give_text(b"", out, size) };
    };
    let at = match field {
        f if f == F::ClassName as u32 => script_text(read(e + ent::CLASS_NAME)),
        f if f == F::TargetName as u32 => script_text(read(e + ent::TARGET_NAME)),
        f if f == F::Target as u32 => script_text(read(e + ent::TARGET)),
        f if f == F::Model as u32 => match read::<u8>(e + ent::MODEL) {
            0 => 0,
            n => ask(game::G_ModelName, &[u32::from(n).into()]) as u32,
        },
        _ => 0,
    };
    let text = if at == 0 { String::new() } else { guest::text(at) };
    // SAFETY: as above.
    unsafe { give_text(text.as_bytes(), out, size) }
}

unsafe extern "C" fn set_text(n: Entity, field: u32, value: *const c_char) -> i32 {
    use EntityField as F;
    // SAFETY: a text, by the ABI.
    let value = unsafe { given(value) };
    let Some(e) = used(n) else { return 0 };
    let at = match field {
        f if f == F::ClassName as u32 => ent::CLASS_NAME,
        f if f == F::TargetName as u32 => ent::TARGET_NAME,
        f if f == F::Target as u32 => ent::TARGET,
        f if f == F::Model as u32 => {
            if !value.is_empty() && MODELS.find(&value).is_none() {
                return 0;
            }
            calls::with(|f| {
                let name = f.text(&value);
                f.call(game::G_SetModel, &[e.into(), name.into()]);
                f.call(game::G_DObjUpdate, &[e.into()]);
                f.call(game::trap_LinkEntity, &[e.into()])
            });
            return 1;
        }
        _ => return 0,
    };
    calls::with(|f| {
        let id = if value.is_empty() {
            0
        } else {
            let text = f.text(&value);
            f.call(game::SL_GetString, &[text.into(), 0u32.into()]) as u32 & 0xFFFF
        };
        f.call(game::Scr_SetString, &[(e + at).into(), id.into()])
    });
    1
}

/// Whether there is room for one more thing.
fn room() -> bool {
    /// The first of those that are free again.
    const FREE: u32 = places::level + 0x10;
    hosting() && (read::<u32>(FREE) != 0 || read::<i32>(level::COUNT) < WORLD)
}

unsafe extern "C" fn spawn(origin: Vec3) -> Entity {
    if !room() {
        return NOBODY;
    }
    let e = ask(game::G_Spawn, &[]) as u32;
    with_vector(game::G_SetOrigin, e, origin);
    number(e)
}

unsafe extern "C" fn remove(n: Entity) -> i32 {
    let Some(e) = used(n).filter(|_| (KEPT..WORLD).contains(&n)) else { return 0 };
    ask(game::G_FreeEntity, &[e.into()]);
    1
}

unsafe extern "C" fn link(n: Entity) -> i32 {
    let Some(e) = used(n) else { return 0 };
    ask(game::trap_LinkEntity, &[e.into()]);
    1
}

unsafe extern "C" fn find(from: Entity, class_name: *const c_char) -> Entity {
    // SAFETY: a text, by the ABI.
    let wanted = unsafe { given(class_name) };
    let is = |n: &i32| {
        used(*n).map(|e| script_text(read(e + ent::CLASS_NAME))).is_some_and(|t| t != 0 && guest::text(t) == wanted)
    };
    (from.max(-1) + 1..count_of()).find(is).unwrap_or(NOBODY)
}

pub static PLAYERS_TABLE: Players = Players {
    size: size_of::<Players>() as u32,
    limit,
    playing,
    local,
    hosting: is_hosting,
    name,
    team,
    score,
    set_score,
    state: state_of,
    local_state,
    state_get_int,
    state_set_int,
    state_get_float,
    state_set_float,
    state_get_vec3,
    state_set_vec3,
    controls: controls_of,
    has_weapon,
    ammo,
    set_ammo,
    give_weapon,
    take_weapon,
    switch_weapon,
    place,
    tell,
    animation,
    animation_name,
};

unsafe extern "C" fn limit() -> i32 {
    PLAYERS
}
unsafe extern "C" fn playing(n: Entity) -> i32 {
    player(n).is_some().into()
}
unsafe extern "C" fn local() -> Entity {
    if watching() { read(places::clc_client) } else { NOBODY }
}
unsafe extern "C" fn is_hosting() -> i32 {
    hosting().into()
}

/// What this computer knows of a player from the host.
fn heard_of(n: Entity) -> Option<u32> {
    const SIZE: u32 = 0x4B0;
    let at = places::cg_clients + n as u32 * SIZE;
    ((0..PLAYERS).contains(&n) && watching() && read::<u32>(at) != 0).then_some(at)
}

unsafe extern "C" fn name(n: Entity, out: *mut c_char, size: u32) -> u32 {
    const NAME: u32 = 0xC;
    let at = player(n).map(|(_, c)| c + client::NAME).or_else(|| heard_of(n).map(|h| h + NAME));
    let name = at.map(guest::text).unwrap_or_default();
    // SAFETY: room for `size` bytes, by the ABI.
    unsafe { give_text(name.as_bytes(), out, size) }
}

unsafe extern "C" fn team(n: Entity, out: *mut c_char, size: u32) -> u32 {
    const TEAM: u32 = 0x2C;
    let at = player(n).map(|(_, c)| c + client::TEAM).or_else(|| heard_of(n).map(|h| h + TEAM));
    let team: &[u8] = match at.map(read::<i32>) {
        None => b"",
        Some(1) => b"axis",
        Some(2) => b"allies",
        Some(3) => b"spectator",
        Some(_) => b"none",
    };
    // SAFETY: as above.
    unsafe { give_text(team, out, size) }
}

unsafe extern "C" fn score(n: Entity, score: *mut i32, deaths: *mut i32) -> i32 {
    let Some((_, c)) = player(n) else { return 0 };
    // SAFETY: null, or places for a number, by the ABI.
    unsafe {
        give(score, Some(read(c + client::SCORE)));
        give(deaths, Some(read(c + client::DEATHS)));
    }
    1
}

unsafe extern "C" fn set_score(n: Entity, score: i32, deaths: i32) -> i32 {
    let Some((_, c)) = player(n) else { return 0 };
    write(c + client::SCORE, score);
    write(c + client::DEATHS, deaths);
    1
}

unsafe extern "C" fn state_of(n: Entity) -> u32 {
    player(n).map_or(0, |(_, c)| c)
}
unsafe extern "C" fn local_state() -> u32 {
    if watching() { places::cg_predicted_state } else { 0 }
}

/// Whether this can be a state: the game's own memory begins above this.
fn is_state(at: u32) -> bool {
    at >= 0x1_0000 && calls::is_main()
}

/// Whose state this is on the host.
fn owner(at: u32) -> Option<u32> {
    if !hosting() {
        return None;
    }
    let n = at.checked_sub(read(places::level))?;
    (n % client::SIZE == 0).then(|| player((n / client::SIZE) as i32).map(|(e, _)| e)).flatten()
}

/// Where a whole number is.
fn whole(field: u32) -> Option<u32> {
    use StateField as F;
    [
        (F::Health, state::HEALTH),
        (F::MaxHealth, state::MAX_HEALTH),
        (F::Speed, state::SPEED),
        (F::Gravity, state::GRAVITY),
        (F::Weapon, state::WEAPON),
        (F::WeaponState, state::WEAPON_STATE),
        (F::WeaponTime, state::WEAPON_TIME),
        (F::MoveType, state::MOVE_TYPE),
        (F::MoveFlags, state::MOVE_FLAGS),
        (F::Flags, state::FLAGS),
        (F::Player, state::PLAYER),
    ]
    .iter()
    .find(|(f, _)| *f as u32 == field)
    .map(|(_, at)| *at)
}

/// Where the number of an animation is. It has a bit more, which changes when it begins again.
fn animated(field: u32) -> Option<u32> {
    match field {
        f if f == StateField::LegsAnimation as u32 => Some(state::LEGS),
        f if f == StateField::BodyAnimation as u32 => Some(state::BODY),
        _ => None,
    }
}

unsafe extern "C" fn state_get_int(at: u32, field: u32, out: *mut i32) -> i32 {
    let value = is_state(at).then(|| {
        if let Some(n) = whole(field) {
            return Some(read(at + n));
        }
        if let Some(n) = animated(field) {
            return Some((read::<u32>(at + n) & !state::AGAIN) as i32);
        }
        match field {
            f if f == StateField::Stance as u32 => Some(stance(at) as i32),
            f if f == StateField::Ground as u32 => Some(or_nobody(read(at + state::GROUND))),
            _ => None,
        }
    });
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, value.flatten()) }
}

unsafe extern "C" fn state_set_int(at: u32, field: u32, value: i32) -> i32 {
    if !is_state(at) {
        return 0;
    }
    if field == StateField::Speed as u32 {
        set_speed(at, value);
    } else if field == StateField::Player as u32 {
        return 0;
    } else if let Some(n) = whole(field) {
        write(at + n, value);
        if let Some(e) = owner(at).filter(|_| field == StateField::Health as u32) {
            write(e + ent::HEALTH, value);
        }
    } else if let Some(n) = animated(field) {
        let again = !read::<u32>(at + n) & state::AGAIN;
        write(at + n, (value as u32 & !state::AGAIN) | again);
    } else {
        return 0;
    }
    1
}

fn real(field: u32) -> Option<u32> {
    use StateField as F;
    [(F::Aim, state::AIM), (F::ViewHeight, state::VIEW_HEIGHT), (F::Lean, state::LEAN), (F::Spread, state::SPREAD)]
        .iter()
        .find(|(f, _)| *f as u32 == field)
        .map(|(_, at)| *at)
}

unsafe extern "C" fn state_get_float(at: u32, field: u32, out: *mut f32) -> i32 {
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, real(field).filter(|_| is_state(at)).map(|n| read(at + n))) }
}

unsafe extern "C" fn state_set_float(at: u32, field: u32, value: f32) -> i32 {
    let Some(n) = real(field).filter(|_| is_state(at)) else { return 0 };
    write(at + n, value);
    1
}

unsafe extern "C" fn state_get_vec3(at: u32, field: u32, out: *mut Vec3) -> i32 {
    use StateField as F;
    let value = is_state(at).then(|| {
        Some(match field {
            f if f == F::Origin as u32 => vec3(at + state::ORIGIN),
            f if f == F::Velocity as u32 => vec3(at + state::VELOCITY),
            f if f == F::ViewAngles as u32 => vec3(at + state::VIEW_ANGLES),
            f if f == F::AddedAngles as u32 => from_steps(at + state::ADDED_ANGLES),
            _ => return None,
        })
    });
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, value.flatten()) }
}

unsafe extern "C" fn state_set_vec3(at: u32, field: u32, value: Vec3) -> i32 {
    use StateField as F;
    if !is_state(at) {
        return 0;
    }
    match field {
        f if f == F::Origin as u32 => put_vec3(at + state::ORIGIN, value),
        f if f == F::Velocity as u32 => put_vec3(at + state::VELOCITY, value),
        f if f == F::ViewAngles as u32 => match owner(at) {
            // So that their controls agree with it from now on.
            Some(e) => with_vector(game::SetClientViewAngle, e, value),
            None => put_vec3(at + state::VIEW_ANGLES, value),
        },
        f if f == F::AddedAngles as u32 => {
            let at = at + state::ADDED_ANGLES;
            put_steps(at, from_steps(at), value);
        }
        _ => return 0,
    }
    1
}

unsafe extern "C" fn controls_of(n: Entity, out: *mut Controls) -> i32 {
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, player(n).map(|(_, c)| controls(c + client::CONTROLS))) }
}

unsafe extern "C" fn has_weapon(at: u32, weapon: Weapon) -> i32 {
    if !is_state(at) || !(1..64).contains(&weapon) {
        return 0;
    }
    let bits: u32 = read(at + state::WEAPONS + weapon as u32 / 32 * 4);
    (bits >> (weapon % 32) & 1) as i32
}

/// How a weapon's own numbers lie in memory.
mod def {
    pub const NAME: u32 = 0x4;
    pub const TYPE: u32 = 0x70;
    pub const CLASS: u32 = 0x74;
    pub const SLOT: u32 = 0x78;
    pub const STANCE: u32 = 0x80;
    pub const START_AMMO: u32 = 0x198;
    /// Which of the kinds of ammunition and clips it takes: several weapons may share one.
    pub const AMMO: u32 = 0x1A0;
    pub const CLIP: u32 = 0x1A8;
    pub const RETICLE: u32 = 0x228;
    pub const EXPLOSION: u32 = 0x32C;
}

/// Which part of the game: each has read the weapons' files for itself.
#[derive(Clone, Copy, PartialEq)]
enum Copy_ {
    Host,
    Own,
}

impl Copy_ {
    /// The one to ask here.
    fn here() -> Option<Self> {
        if hosting() { Some(Self::Host) } else { watching().then_some(Self::Own) }
    }

    fn count(self) -> i32 {
        read(match self {
            Self::Host => places::game_weapon_count,
            Self::Own => places::client_weapon_count,
        })
    }

    /// Where a weapon's numbers are.
    fn at(self, weapon: Weapon) -> Option<u32> {
        let all: u32 = read(match self {
            Self::Host => places::game_weapons,
            Self::Own => places::client_weapons,
        });
        if all == 0 || !(1..=self.count()).contains(&weapon) {
            return None;
        }
        Some(read(all + weapon as u32 * 4)).filter(|&w| w != 0)
    }
}

fn numbers(weapon: Weapon) -> Option<u32> {
    Copy_::here()?.at(weapon)
}

/// Where in a state the ammunition for a weapon is: in it, and carried.
fn supply(at: u32, weapon: Weapon) -> Option<(u32, u32)> {
    let w = numbers(weapon).filter(|_| is_state(at))?;
    let (clip, ammo): (u32, u32) = (read(w + def::CLIP), read(w + def::AMMO));
    (clip < 64 && ammo < 64).then_some((at + state::CLIP + clip * 4, at + state::AMMO + ammo * 4))
}

unsafe extern "C" fn ammo(at: u32, weapon: Weapon, out: *mut Ammo) -> i32 {
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, supply(at, weapon).map(|(clip, reserve)| Ammo { clip: read(clip), reserve: read(reserve) })) }
}

unsafe extern "C" fn set_ammo(at: u32, weapon: Weapon, ammo: Ammo) -> i32 {
    let Some((clip, reserve)) = supply(at, weapon) else { return 0 };
    write(clip, ammo.clip.max(0));
    write(reserve, ammo.reserve.max(0));
    1
}

unsafe extern "C" fn give_weapon(n: Entity, weapon: Weapon) -> i32 {
    let (Some((e, c)), Some(w)) = (player(n), numbers(weapon)) else { return 0 };
    // SAFETY: a state and a number.
    let had = unsafe { has_weapon(c, weapon) } != 0;
    if ask(game::BG_GetEmptySlotForWeapon, &[c.into(), weapon.into()]) == 0 {
        return 0;
    }
    ask(game::BG_GivePlayerWeapon, &[c.into(), weapon.into()]);
    let Some((_, carried)) = supply(c, weapon) else { return 0 };
    let more = read::<i32>(w + def::START_AMMO) - read::<i32>(carried);
    if more > 0 {
        ask(game::Add_Ammo, &[e.into(), weapon.into(), more.into(), u32::from(!had).into()]);
    }
    1
}

unsafe extern "C" fn take_weapon(n: Entity, weapon: Weapon) -> i32 {
    let (Some((_, c)), Some((clip, carried))) = (player(n), player(n).and_then(|(_, c)| supply(c, weapon))) else {
        return 0;
    };
    write(clip, 0);
    write(carried, 0);
    ask(game::BG_TakePlayerWeapon, &[c.into(), weapon.into()]);
    1
}

unsafe extern "C" fn switch_weapon(n: Entity, weapon: Weapon) -> i32 {
    // SAFETY: a state and a number.
    let has = player(n).is_some_and(|(_, c)| unsafe { has_weapon(c, weapon) } != 0);
    (has && send(n, true, &format!("a {weapon}"))).into()
}

/// Sends a player a word of the game's, or with `NOBODY` everybody. `sure` ones arrive in any case.
pub fn send(to: Entity, sure: bool, line: &str) -> bool {
    let sent = calls::with(|f| {
        let line = f.text(line);
        f.call(game::trap_SendServerCommand, &[to.into(), u32::from(sure).into(), line.into()])
    });
    sent.is_some()
}

/// Puts a player somewhere, as the scripts do it.
fn put_player(n: Entity, origin: Vec3) -> bool {
    /// It changes when a player does not go to a place but is there at once.
    const JUMPED: u32 = 8;
    let Some((e, c)) = player(n) else { return false };
    ask(game::trap_UnlinkEntity, &[e.into()]);
    put_vec3(c + state::ORIGIN, Vec3 { z: origin.z + 1.0, ..origin });
    write(c + state::FLAGS, read::<u32>(c + state::FLAGS) ^ JUMPED);
    ask(game::BG_PlayerStateToEntityState, &[c.into(), e.into(), 1u32.into()]);
    put_vec3(e + ent::ORIGIN, vec3(c + state::ORIGIN));
    ask(game::trap_LinkEntity, &[e.into()]);
    true
}

unsafe extern "C" fn place(n: Entity, origin: Vec3, angles: Vec3) -> i32 {
    if !put_player(n, origin) {
        return 0;
    }
    if let Some((e, _)) = player(n) {
        with_vector(game::SetClientViewAngle, e, angles);
    }
    1
}

unsafe extern "C" fn tell(n: Entity, place: u32, text: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let text = unsafe { given(text) }.replace('"', "'");
    let letter = match place {
        p if p == MessagePlace::Lines as u32 => 'f',
        p if p == MessagePlace::Bold as u32 => 'g',
        _ => return 0,
    };
    let there = if n == NOBODY { hosting() } else { player(n).is_some() };
    // The mark says that this is a text itself, and not the name of one in the game's language files.
    (there && send(n, false, &format!("{letter} \"\u{15}{text}\""))).into()
}

/// The names of the players' animations, on either side.
fn animations() -> Option<(u32, u32)> {
    /// After the last there can be.
    const COUNT: u32 = 0xB800;
    let at: u32 = read(match Copy_::here()? {
        Copy_::Host => places::game_animations,
        Copy_::Own => places::client_animations,
    });
    (at != 0).then(|| (at, read::<u32>(at + COUNT).min(COUNT / ANIMATION)))
}
const ANIMATION: u32 = 0x5C;

unsafe extern "C" fn animation(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let Some((at, count)) = animations() else { return -1 };
    let found = (0..count).find(|n| guest::text(at + n * ANIMATION).eq_ignore_ascii_case(&name));
    found.map_or(-1, |n| n as i32)
}

unsafe extern "C" fn animation_name(n: i32, out: *mut c_char, size: u32) -> u32 {
    let name = animations().filter(|(_, count)| (0..*count as i32).contains(&n));
    let name = name.map(|(at, _)| guest::text(at + n as u32 * ANIMATION)).unwrap_or_default();
    // SAFETY: room for `size` bytes, by the ABI.
    unsafe { give_text(name.as_bytes(), out, size) }
}

pub static WEAPONS_TABLE: Weapons = Weapons {
    size: size_of::<Weapons>() as u32,
    count: weapon_count,
    find: find_weapon,
    name: weapon_name,
    get: get_number,
    set: set_number,
    get_text: get_word,
    file_text,
};

unsafe extern "C" fn weapon_count() -> i32 {
    Copy_::here().map_or(0, Copy_::count)
}

fn name_of(weapon: Weapon) -> String {
    numbers(weapon).map(|w| guest::text(read(w + def::NAME))).unwrap_or_default()
}

unsafe extern "C" fn find_weapon(name: *const c_char) -> Weapon {
    // SAFETY: a text, by the ABI.
    weapon_named(&unsafe { given(name) })
}
fn weapon_named(name: &str) -> Weapon {
    let count = Copy_::here().map_or(0, Copy_::count);
    (1..=count).find(|&n| name_of(n).eq_ignore_ascii_case(name)).unwrap_or(0)
}

unsafe extern "C" fn weapon_name(weapon: Weapon, out: *mut c_char, size: u32) -> u32 {
    // SAFETY: room for `size` bytes, by the ABI.
    unsafe { give_text(name_of(weapon).as_bytes(), out, size) }
}

/// What the game knows of a word in a weapon's file.
struct Field {
    /// Where its value is in the weapon's numbers.
    at: u32,
    kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    Whole,
    Real,
    /// In thousandths, and seconds in the file.
    Seconds,
    /// One of a list of words.
    Word,
}

fn field(name: &str) -> Option<Field> {
    const COUNT: u32 = 0xFD;
    let list = match Copy_::here()? {
        Copy_::Host => places::game_weapon_fields,
        Copy_::Own => places::client_weapon_fields,
    };
    let entry = (0..COUNT).map(|n| list + n * 12).find(|&e| guest::text(read(e)).eq_ignore_ascii_case(name))?;
    let at = read(entry + 4);
    let (at, kind) = match read::<u32>(entry + 8) {
        0 => (at, Kind::Text),
        4 | 5 => (at, Kind::Whole),
        6 => (at, Kind::Real),
        7 => (at, Kind::Seconds),
        // The game writes these itself, wherever the list says.
        8 => (def::TYPE, Kind::Word),
        9 => (def::CLASS, Kind::Word),
        10 => (def::RETICLE, Kind::Word),
        11 => (def::SLOT, Kind::Word),
        12 => (def::STANCE, Kind::Word),
        13 => (def::EXPLOSION, Kind::Word),
        _ => return None,
    };
    Some(Field { at, kind })
}

unsafe extern "C" fn get_number(weapon: Weapon, name: *const c_char, out: *mut f64) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let value = numbers(weapon).and_then(|w| {
        let f = field(&name)?;
        Some(match f.kind {
            Kind::Text => return None,
            Kind::Whole | Kind::Word => read::<i32>(w + f.at).into(),
            Kind::Real => read::<f32>(w + f.at).into(),
            Kind::Seconds => f64::from(read::<i32>(w + f.at)) / 1000.0,
        })
    });
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, value) }
}

/// What was changed in this match: this computer's own part of the game reads the weapons' files only later.
static CHANGED: Mutex<Vec<(Weapon, u32, u32)>> = Mutex::new(Vec::new());

unsafe extern "C" fn set_number(weapon: Weapon, name: *const c_char, value: f64) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let Some(f) = numbers(weapon).and_then(|_| field(&name)).filter(|_| value.is_finite()) else { return 0 };
    let bits = match f.kind {
        Kind::Text => return 0,
        Kind::Whole | Kind::Word => value.round() as i32 as u32,
        Kind::Real => (value as f32).to_bits(),
        Kind::Seconds => (value * 1000.0).round() as i32 as u32,
    };
    let mut changed = lock(&CHANGED);
    changed.retain(|(w, at, _)| (*w, *at) != (weapon, f.at));
    changed.push((weapon, f.at, bits));
    for (there, copy) in [(hosting(), Copy_::Host), (watching(), Copy_::Own)] {
        if let Some(w) = copy.at(weapon).filter(|_| there) {
            write(w + f.at, bits);
        }
    }
    1
}

/// Hooks for what is changed in weapons.
pub fn hooks() -> [Request; 2] {
    [
        crate::sources::hook(game::G_InitGame, i32::MAX, |c| {
            lock(&CHANGED).clear();
            c.next();
        }),
        crate::sources::hook(own::BG_LoadWeaponDefs, 0, |c| {
            c.next();
            for (weapon, at, bits) in lock(&CHANGED).iter() {
                if let Some(w) = Copy_::Own.at(*weapon) {
                    write(w + at, *bits);
                }
            }
        }),
    ]
}

unsafe extern "C" fn get_word(weapon: Weapon, name: *const c_char, out: *mut c_char, size: u32) -> u32 {
    // SAFETY: a text, by the ABI.
    let word = unsafe { given(name) };
    match numbers(weapon).zip(field(&word)) {
        Some((w, Field { at, kind: Kind::Text })) => {
            let at: u32 = read(w + at);
            let text = if at == 0 { String::new() } else { guest::text(at) };
            // SAFETY: room for `size` bytes, by the ABI.
            unsafe { give_text(text.as_bytes(), out, size) }
        }
        // SAFETY: what this function was given.
        _ => unsafe { file_text(weapon, name, out, size) },
    }
}

unsafe extern "C" fn file_text(weapon: Weapon, word: *const c_char, out: *mut c_char, size: u32) -> u32 {
    // SAFETY: a text, by the ABI.
    let word = unsafe { given(word) };
    let name = name_of(weapon);
    let file = if name.is_empty() { None } else { base::file(&format!("weapons/mp/{name}"), 0x10000) };
    let value = file.and_then(|(data, _)| word_in(&String::from_utf8_lossy(&data), &word)).unwrap_or_default();
    // SAFETY: room for `size` bytes, by the ABI.
    unsafe { give_text(value.as_bytes(), out, size) }
}

/// A weapon's file is one line: a mark, then words and their values in turn, with `\` between them.
fn word_in(file: &str, word: &str) -> Option<String> {
    let mut parts = file.trim_end().split('\\').skip(1);
    while let (Some(name), value) = (parts.next(), parts.next()) {
        if name.eq_ignore_ascii_case(word) {
            return value.map(str::to_string);
        }
    }
    None
}

pub static WORLD_TABLE: World = World {
    size: size_of::<World>() as u32,
    time,
    map,
    trace: send_line,
    hurt,
    explode,
    shoot,
    sound,
    effect,
    prepare_effect,
    prepare_model,
    prepare_weapon,
};

unsafe extern "C" fn time() -> i32 {
    if hosting() {
        read(level::TIME)
    } else if watching() {
        read(places::cg_time)
    } else {
        0
    }
}

unsafe extern "C" fn map(out: *mut c_char, size: u32) -> u32 {
    // SAFETY: a text, and room for `size` bytes, by the ABI.
    unsafe { (base::CONSOLE.get_text)(c"mapname".as_ptr(), out, size) }
}

unsafe extern "C" fn send_line(
    start: Vec3,
    end: Vec3,
    mins: *const Vec3,
    maxs: *const Vec3,
    skip: Entity,
    mask: u32,
    out: *mut Trace,
) -> i32 {
    /// What stops a bullet, and which parts of a body count more than those before them.
    const BULLET: u32 = 0x280_2031;
    const PARTS: u32 = 0x2A8_2418;
    if !hosting() {
        return 0;
    }
    let skip = if (0..ENTITIES).contains(&skip) { skip as u32 } else { NONE };
    let line = mins.is_null() && maxs.is_null();
    // SAFETY: null or a vector, by the ABI.
    let [mins, maxs] = [mins, maxs].map(|v| unsafe { v.as_ref() }.copied().unwrap_or_default());
    let met = calls::with(|f| {
        let [start, end, mins, maxs] = [start, end, mins, maxs].map(|v| f.vector([v.x, v.y, v.z]));
        let room = f.room(TRACE + 0x10);
        let mask_or = if mask == 0 { BULLET } else { mask };
        if line && mask == 0 {
            let with = [room, start, end, skip, mask_or, PARTS].map(Into::into);
            f.call(game::trap_LocationalTrace, &with);
        } else {
            let with = [room, start, mins, maxs, end, skip, mask_or].map(Into::into);
            f.call(game::trap_Trace, &with);
        }
        trace(room)
    });
    // SAFETY: a place for one, by the ABI.
    unsafe { give(out, met) }
}

/// The number of a way of being hurt by its name.
fn means(name: &str) -> u32 {
    const COUNT: u32 = 25;
    (0..COUNT).find(|n| guest::text(read(places::means_of_death_names + n * 4)) == name).unwrap_or(0)
}

unsafe extern "C" fn hurt(h: *const Hurt) -> i32 {
    // SAFETY: one of these, by the ABI.
    let Some(h) = (unsafe { h.as_ref() }).filter(|h| h.size as usize >= size_of::<Hurt>()) else { return 0 };
    let Some(victim) = used(h.victim) else { return 0 };
    let attacker = used(h.attacker).unwrap_or(0);
    let inflictor = used(h.inflictor).unwrap_or(attacker);
    // SAFETY: null or a text, by the ABI.
    let means = means(&unsafe { given(h.means) });
    let work = || {
        calls::with(|f| {
            // The game takes no place and no way where there is none.
            let mut vector = |v: Vec3| if v == Vec3::default() { 0 } else { f.vector([v.x, v.y, v.z]) };
            let (way, point) = (vector(h.direction), vector(h.point));
            let location = h.hit_location.min(18);
            let with = [
                victim.into(),
                inflictor.into(),
                attacker.into(),
                way.into(),
                point.into(),
                h.damage.into(),
                h.flags.into(),
                means.into(),
                location.into(),
            ];
            f.call(game::G_Damage, &with)
        });
    };
    if h.weapon > 0 {
        name_weapon(h.weapon, work)
    } else {
        work()
    }
    1
}

unsafe extern "C" fn explode(origin: Vec3, radius: f32, inner: f32, outer: f32, attacker: Entity) -> i32 {
    /// As the scripts' own.
    const MEANS: u32 = 0x18;
    if !hosting() {
        return 0;
    }
    let world = places::g_entities + WORLD as u32 * ent::SIZE;
    let attacker = used(attacker).unwrap_or(world);
    write(places::radius_spares, read::<u32>(places::radius_spares_wanted));
    calls::with(|f| {
        let origin = f.vector([origin.x, origin.y, origin.z]);
        let with = [
            origin.into(),
            world.into(),
            attacker.into(),
            inner.into(),
            outer.into(),
            radius.into(),
            0u32.into(),
            MEANS.into(),
        ];
        f.call(game::G_RadiusDamage, &with)
    });
    write(places::radius_spares, 0u32);
    1
}

unsafe extern "C" fn shoot(attacker: Entity, weapon: Weapon, start: Vec3, way: Vec3, damage: i32) -> i32 {
    const FAR: f32 = 8192.0;
    let length = crate::shape::dot(way, way).sqrt();
    let Some(numbers) = Copy_::Host.at(weapon).filter(|_| hosting() && length > 0.0) else { return 0 };
    let from = used(attacker).unwrap_or(places::g_entities + WORLD as u32 * ent::SIZE);
    let way = Vec3 { x: way.x / length, y: way.y / length, z: way.z / length };
    let angles = Vec3 { x: (-way.z).clamp(-1.0, 1.0).asin().to_degrees(), y: way.y.atan2(way.x).to_degrees(), z: 0.0 };
    let [ahead, left, up] = axis(angles);
    let right = Vec3 { x: -left.x, y: -left.y, z: -left.z };
    name_weapon(weapon, || {
        calls::with(|f| {
            let room = f.room(muzzle::SIZE);
            for (n, v) in [(0, ahead), (12, right), (24, up), (muzzle::PLACE, start)] {
                put_vec3(room + n, v);
            }
            write(room + muzzle::WEAPON, numbers);
            let end = f.vector([start.x + way.x * FAR, start.y + way.y * FAR, start.z + way.z * FAR]);
            let start = f.vector([start.x, start.y, start.z]);
            let with = [
                from.into(),
                from.into(),
                start.into(),
                end.into(),
                damage.into(),
                0u32.into(),
                room.into(),
                from.into(),
            ];
            f.call(game::Bullet_Fire_Extended, &with)
        });
    });
    1
}

/// One of the lists every player's computer is told of. A thing must be in it before it can be used.
struct List {
    /// Where it begins among all the game's lists, and how many it holds, the first of which means none.
    from: u32,
    count: u32,
}
const MODELS: List = List { from: 0x10C, count: 0x100 };
const SOUNDS: List = List { from: 0x20C, count: 0x100 };
const EFFECTS: List = List { from: 0x30C, count: 0x40 };

impl List {
    fn find(&self, name: &str) -> Option<u32> {
        let found = calls::with(|f| {
            let name = f.text(name);
            let with = [name, self.from, self.count, 0, 0].map(Into::into);
            f.call(game::G_FindConfigstringIndex, &with) as u32
        });
        found.filter(|&n| n != 0 && !name.is_empty())
    }

    fn full(&self) -> bool {
        let last = ask(game::trap_GetConfigstring, &[(self.from + self.count - 1).into()]) as u32;
        last == 0 || read::<u8>(last) != 0
    }

    /// Asks the game to add it, by the function it does that with itself.
    fn add(&self, name: &str, with: u32) -> bool {
        if name.is_empty() || !hosting() {
            return false;
        }
        if self.find(name).is_some() {
            return true;
        }
        if self.full() {
            return false;
        }
        preparing(|| base::ask_name(with, name) != 0)
    }
}

/// The game lets things be asked for only while a map is set up.
fn preparing<T>(work: impl FnOnce() -> T) -> T {
    let was: u32 = read(level::PREPARING);
    write(level::PREPARING, 1u32);
    let result = work();
    write(level::PREPARING, was);
    result
}

unsafe extern "C" fn sound(alias: *const c_char, n: Entity, origin: Vec3) -> i32 {
    // SAFETY: a text, by the ABI.
    let alias = unsafe { given(alias) };
    if !SOUNDS.add(&alias, game::G_SoundAliasIndex) {
        return 0;
    }
    let index = SOUNDS.find(&alias).unwrap_or(0);
    if n == NOBODY {
        if !room() {
            return 0;
        }
        calls::with(|f| {
            let origin = f.vector([origin.x, origin.y, origin.z]);
            f.call(game::G_PlaySoundAliasAtPoint, &[origin.into(), index.into()])
        });
        return 1;
    }
    let Some(e) = used(n) else { return 0 };
    ask(game::G_PlaySoundAlias, &[e.into(), index.into()]);
    1
}

unsafe extern "C" fn effect(name: *const c_char, origin: Vec3, way: Vec3) -> i32 {
    /// What happens there: an effect, or one that points somewhere.
    const PLAIN: u32 = 0xBF;
    const POINTS: u32 = 0xC0;
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    if !room() {
        return 0;
    }
    let Some(index) = EFFECTS.find(&name) else { return 0 };
    calls::with(|f| {
        let origin = f.vector([origin.x, origin.y, origin.z]);
        let points = way != Vec3::default();
        let thing = f.call(game::G_TempEntity, &[origin.into(), if points { POINTS } else { PLAIN }.into()]) as u32;
        write(thing + ent::EVENT_ABOUT, index);
        if points {
            let way = f.vector([way.x, way.y, way.z]);
            let byte = f.call(game::DirToByte, &[way.into()]) as u32;
            write(thing + ent::WAY, byte);
        }
    });
    1
}

unsafe extern "C" fn prepare_effect(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    EFFECTS.add(&unsafe { given(name) }, game::G_EffectIndex).into()
}

unsafe extern "C" fn prepare_model(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    MODELS.add(&unsafe { given(name) }, game::G_ModelIndex).into()
}

unsafe extern "C" fn prepare_weapon(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let weapon = weapon_named(&unsafe { given(name) });
    if weapon == 0 || !hosting() {
        return 0;
    }
    preparing(|| {
        ask(game::RegisterItem, &[weapon.into(), 1u32.into()]);
        ask(game::SaveRegisteredWeapons, &[]);
    });
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_in_a_weapons_file() {
        let file = "WEAPONFILE\\displayName\\M1\\damage\\100\\empty\\\\Last\\end\0\n".trim_end_matches(['\0', '\n']);
        assert_eq!(word_in(file, "damage").unwrap(), "100");
        assert_eq!(word_in(file, "DISPLAYNAME").unwrap(), "M1");
        assert_eq!(word_in(file, "empty").unwrap(), "");
        assert_eq!(word_in(file, "last").unwrap(), "end");
        assert_eq!(word_in(file, "M1"), None, "a value is no word");
    }

    #[test]
    fn without_a_match_nothing_is_there() {
        // SAFETY: as the ABI has it.
        unsafe {
            assert_eq!((count(), exists(0), address(3), playing(0), local(), is_hosting()), (0, 0, 0, 0, NOBODY, 0));
            assert_eq!(spawn(Vec3::default()), NOBODY);
            assert_eq!(find_weapon(c"m1garand_mp".as_ptr()), 0);
            assert_eq!(animation(c"pb_stand_alert".as_ptr()), -1);
            assert_eq!(hurt(std::ptr::null()), 0);
            assert_eq!(name(0, std::ptr::null_mut(), 0), 0);
        }
    }
}
