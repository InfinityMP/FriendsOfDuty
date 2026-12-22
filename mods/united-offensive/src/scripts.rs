//! The script functions United Offensive's scripts call that the console's game does not have. A script that names one
//! the game does not know cannot be read at all, so all of them are here, even those that only vehicles use.
//!
//! Vehicles and the guns on them are not in the game yet: until they are, what is asked of them is answered as it is in
//! a world with none, as in "nobody drives it" and "it is not too hot".

use fod_plugin::{EntityField, Game, Hurt, NOBODY, Script, ScriptType, Vec3, WORLD};
use std::ffi::CString;

pub fn add(game: Game) -> Result<(), String> {
    let function = |name: &str, work: fn(Game, &Script)| game.script_function(name, move |s| work(game, s));
    let method = |name: &str, work: fn(Game, &Script)| game.script_method(name, move |s| work(game, s));
    let all = [
        // Players and their weapons.
        function("getfullclipammo", full_clip),
        function("isvalidplayer", valid_player),
        method("isinvehicle", |_, s| s.give_int(0)),
        method("joltbody", jolt),
        // Hurting.
        method("dodamage", |game, s| hurt(game, s, s.entity_at(2), s.entity_at(3), 4)),
        method("dodamagemod", |game, s| hurt(game, s, WORLD, WORLD, 2)),
        method("settakedamage", |game, s| {
            game.set_entity_int(s.entity(), EntityField::CanBeHurt, i32::from(s.int(0) != 0));
        }),
        method("setbounds", bounds),
        // The kill camera shows effects again as they were: the console's keeps none to show.
        function("rewindfx", |_, _| {}),
        // Vehicles.
        function("precachevehicle", |_, _| {}),
        method("getvehicleowner", |_, _| {}),
        method("spawnduplicate", |_, _| {}),
        method("linkintoworld", |game, s| {
            game.link(s.entity());
        }),
        method("unlinkfromworld", |_, _| {}),
        method("verifyposition", |_, s| s.give_int(1)),
        method("clearvehicleposition", |_, _| {}),
        method("getdismountspot", |game, s| {
            if let Some(at) = game.entity_vec3(s.entity(), EntityField::Origin) {
                s.give_vec3(at);
            }
        }),
        method("makevehicleunusable", |_, _| {}),
        // The guns on vehicles and those that stand on the ground.
        method("fireturret", |_, _| {}),
        method("firealtturret", |_, _| {}),
        method("firegunner", |_, _| {}),
        method("isturretready", |_, s| s.give_int(1)),
        method("get_fire_time", |_, s| s.give_int(0)),
        method("getturretheat", |_, s| s.give_float(0.0)),
        method("getturretoverheating", |_, s| s.give_int(0)),
        method("getaltheat", |_, s| s.give_float(0.0)),
        method("getaltoverheating", |_, s| s.give_int(0)),
        method("getgunnerheat", |_, s| s.give_float(0.0)),
        method("getgunneroverheating", |_, s| s.give_int(0)),
    ];
    match all.iter().all(|&added| added) {
        true => Ok(()),
        false => Err("United Offensive's script functions could not all be added".into()),
    }
}

/// How many rounds a weapon holds when it is full, by its name.
fn full_clip(game: Game, s: &Script) {
    let clip = game.weapon(&s.text(0)).and_then(|w| game.weapon_number(w, "clipSize"));
    s.give_int(clip.unwrap_or(0.0) as i32);
}

/// Whether this is a player who is in the match.
fn valid_player(game: Game, s: &Script) {
    let entity = if s.kind(0) == ScriptType::Entity as u32 { s.entity_at(0) } else { NOBODY };
    let player = entity != NOBODY && game.state(entity).is_some();
    s.give_int(i32::from(player));
}

/// `joltbody(origin, strength, speed, slowing)`: pushes a player away from a place, as a falling tree does.
fn jolt(game: Game, s: &Script) {
    let player = s.entity();
    let (Some(state), Some(at)) = (game.state(player), game.entity_vec3(player, EntityField::Origin)) else { return };
    let away = at - s.vec3(0);
    let length = away.length();
    if length > 0.0 {
        let push = away * (s.float(1) * 200.0 / length);
        let velocity = state.vec3(fod_plugin::StateField::Velocity);
        state.set_vec3(fod_plugin::StateField::Velocity, velocity + Vec3::new(push.x, push.y, push.z.max(0.0)));
    }
}

/// `damage, place, ..., means`: hurts the entity it was called on, by `attacker` with `inflictor`.
fn hurt(game: Game, s: &Script, attacker: fod_plugin::Entity, inflictor: fod_plugin::Entity, means: u32) {
    let means = CString::new(s.text(means)).unwrap_or_default();
    let victim = s.entity();
    let point = s.vec3(1);
    let way = game.entity_vec3(victim, EntityField::Origin).map_or(Vec3::default(), |at| at - point);
    let length = way.length();
    game.hurt(&Hurt {
        size: size_of::<Hurt>() as u32,
        victim,
        attacker: if attacker == NOBODY { WORLD } else { attacker },
        inflictor: if inflictor == NOBODY { WORLD } else { inflictor },
        weapon: 0,
        damage: s.int(0),
        flags: 0,
        means: if means.is_empty() { std::ptr::null() } else { means.as_ptr() },
        hit_location: 0,
        point,
        direction: if length > 0.0 { way * (1.0 / length) } else { way },
    });
}

/// `setbounds(mins, maxs)`.
fn bounds(game: Game, s: &Script) {
    let thing = s.entity();
    game.set_entity_vec3(thing, EntityField::Mins, s.vec3(0));
    game.set_entity_vec3(thing, EntityField::Maxs, s.vec3(1));
    game.link(thing);
}
