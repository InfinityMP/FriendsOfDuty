//! The match, on the computer that hosts it, and moving, which the host and each player's own game do alike.

use super::{Given, Put};
use crate::known::{client as own, game, main as program, places};
use crate::shape::{
    HEAD, ask, client, controls, ent, level, number, or_nobody, put_changed, put_controls, put_vec3, scratch, stance,
    state, text, trace, vec3, vec3_if, weapon_of,
};
use crate::state::tell;
use fod_plugin::abi::{
    Animation, Bullet, Chat, Controls, Damage, EventKind as K, Explosion, Fire, Jump, Launch, MapEnd, MapStart, Melee,
    Move, MoveSpeed, NOBODY, Notify, Phase, PlayerCommand, PlayerNote, PlayerSpawn, PlayerThink, ServerFrame, Side,
    Trace, Vec3,
};
use fod_runtime::calls;
use fod_runtime::guest::{self, read, write};
use fod_runtime::hooks::Call;
use std::cell::{Cell, RefCell};
use std::ffi::CString;

const BEFORE: Phase = Phase::Before;
const AFTER: Phase = Phase::After;

pub fn hooks(put: &mut Put) {
    frames(put);
    coming_and_going(put);
    hurting(put);
    words(put);
    moving(put, Side::Server);
    moving(put, Side::Client);
    shooting(put);
}

/// A variable of the console, as a text to hand over.
fn variable(name: &str) -> *const std::ffi::c_char {
    text(
        calls::with(|f| {
            let name = f.text(name);
            f.call(program::Cvar_VariableString, &[name.into()]) as u32
        })
        .unwrap_or(0),
    )
}

fn frames(put: &mut Put) {
    put.on(&[K::ServerFrame], game::G_RunFrame, |c| {
        let mut e = ServerFrame { head: HEAD, time: c.int(0) };
        if tell(K::ServerFrame, BEFORE, &mut e) {
            c.next();
            tell(K::ServerFrame, AFTER, &mut e);
        }
    });
    put.on(&[K::MapStart], game::G_InitGame, |c| {
        let restart = i32::from(c.int(2) != 0);
        let start = || MapStart { head: HEAD, map: variable("mapname"), game_type: variable("g_gametype"), restart };
        tell(K::MapStart, BEFORE, &mut start());
        c.next();
        tell(K::MapStart, AFTER, &mut start());
    });
    put.on(&[K::MapEnd], game::G_ShutdownGame, |c| {
        let mut e = MapEnd { head: HEAD, restart: i32::from(c.int(0) != 0) };
        tell(K::MapEnd, BEFORE, &mut e);
        c.next();
        tell(K::MapEnd, AFTER, &mut e);
    });
}

fn coming_and_going(put: &mut Put) {
    let notes = [
        (K::PlayerConnect, game::ClientConnect),
        (K::PlayerBegin, game::ClientBegin),
        (K::PlayerDisconnect, game::ClientDisconnect),
    ];
    for (kind, function) in notes {
        put.on(&[kind], function, move |c| {
            let mut e = PlayerNote { head: HEAD, player: c.int(0) };
            tell(kind, BEFORE, &mut e);
            c.next();
            tell(kind, AFTER, &mut e);
        });
    }
    put.on(&[K::PlayerSpawn], game::ClientSpawn, |c| {
        let (origin, angles) = (c.whole(1), c.whole(2));
        let mut e = PlayerSpawn {
            head: HEAD,
            player: number(c.whole(0)),
            origin: vec3_if(origin).unwrap_or_default(),
            angles: vec3_if(angles).unwrap_or_default(),
        };
        let was = e;
        if !tell(K::PlayerSpawn, BEFORE, &mut e) {
            return;
        }
        for (n, was, now) in [(1, was.origin, e.origin), (2, was.angles, e.angles)] {
            if was != now {
                c.set_whole(n, scratch::vector(now));
            }
        }
        c.next();
        tell(K::PlayerSpawn, AFTER, &mut e);
    });
    put.on(&[K::PlayerThink], game::ClientThink_real, |c| {
        let (player, at) = (number(c.whole(0)), c.whole(1));
        let was = controls(at);
        let mut e = PlayerThink { head: HEAD, player, controls: was };
        if tell(K::PlayerThink, BEFORE, &mut e) {
            put_controls(at, &was, &e.controls);
            c.next();
            tell(K::PlayerThink, AFTER, &mut e);
        }
    });
}

/// What the game was told before it counted where the hit was.
#[derive(Clone, Copy)]
struct Base {
    victim: u32,
    damage: i32,
    point: Option<Vec3>,
}

thread_local! {
    static BASE: Cell<Option<Base>> = const { Cell::new(None) };
}

/// The game's name for a number, from one of its lists.
fn listed(list: u32, n: u32, count: u32) -> *const std::ffi::c_char {
    text(if n < count { read(list + n * 4) } else { 0 })
}

/// Fills in what follows from the rest.
fn complete(e: &mut Damage) {
    let places = 19;
    e.hit_location_name = listed(places::hit_location_names, e.hit_location, places);
    e.location_scale =
        if e.hit_location < places { read(places::hit_location_scales + e.hit_location * 4) } else { 1.0 };
    e.means_name = listed(places::means_of_death_names, e.means as u32, 25);
}

struct Hit {
    victim: u32,
    attacker: u32,
    inflictor: u32,
    weapon: i32,
    damage: i32,
    base: i32,
    location: u32,
    means: i32,
    flags: i32,
    point: Option<Vec3>,
    way: Option<Vec3>,
}

fn damage(h: Hit) -> Damage {
    let health = read(h.victim + ent::HEALTH);
    let mut e = Damage {
        head: HEAD,
        victim: number(h.victim),
        attacker: number(h.attacker),
        inflictor: number(h.inflictor),
        weapon: h.weapon,
        damage: h.damage,
        base_damage: h.base,
        location_scale: 1.0,
        hit_location: h.location,
        hit_location_name: std::ptr::null(),
        means: h.means,
        means_name: std::ptr::null(),
        flags: h.flags,
        point: h.point.unwrap_or_default(),
        has_point: h.point.is_some().into(),
        direction: h.way.unwrap_or_default(),
        has_direction: h.way.is_some().into(),
        health_before: health,
        health_after: health,
    };
    complete(&mut e);
    e
}

/// Where the parts of a hit are among a function's arguments.
struct Order {
    damage: u32,
    flags: Option<u32>,
    means: u32,
    weapon: Option<u32>,
    point: Option<u32>,
    way: u32,
    location: u32,
}

/// Passes on what a mod changed.
fn change(c: &mut Call, at: &Order, was: &Damage, now: &Damage) {
    let numbers = [
        (Some(at.damage), was.damage, now.damage),
        (at.flags, was.flags, now.flags),
        (Some(at.means), was.means, now.means),
        (at.weapon, was.weapon, now.weapon),
        (Some(at.location), was.hit_location as i32, now.hit_location as i32),
    ];
    for (n, was, now) in numbers {
        if let Some(n) = n.filter(|_| was != now) {
            c.set_int(n, now);
        }
    }
    let vectors = [
        (at.point, (was.has_point, was.point), (now.has_point, now.point)),
        (Some(at.way), (was.has_direction, was.direction), (now.has_direction, now.direction)),
    ];
    for (n, was, now) in vectors {
        if let Some(n) = n.filter(|_| was != now) {
            let to = if now.0 != 0 { scratch::vector(now.1) } else { 0 };
            c.set_whole(n, to);
        }
    }
}

fn hurting(put: &mut Put) {
    // A bullet goes on from here to the script's word with what the place it hit makes of it.
    put.on(&[K::PlayerDamage, K::PlayerKilled], game::G_Damage, |c| {
        let victim = c.whole(0);
        let base = (read::<u32>(victim + ent::CLIENT) != 0).then(|| Base {
            victim,
            damage: c.int(5),
            point: vec3_if(c.whole(4)),
        });
        let before = BASE.replace(base.or(BASE.get()));
        c.next();
        BASE.set(before);
    });
    put.on(&[K::PlayerDamage, K::PlayerKilled], game::G_DamageClient, |c| {
        let before = BASE.replace(Some(Base { victim: c.whole(0), damage: c.int(5), point: vec3_if(c.whole(4)) }));
        c.next();
        BASE.set(before);
    });
    put.on(&[K::PlayerDamage], game::Scr_PlayerDamage, |c| {
        const AT: Order =
            Order { damage: 3, flags: Some(4), means: 5, weapon: Some(6), point: Some(7), way: 8, location: 9 };
        let victim = c.whole(0);
        let given = c.int(3);
        let mut e = damage(Hit {
            victim,
            inflictor: c.whole(1),
            attacker: c.whole(2),
            damage: given,
            base: BASE.get().filter(|b| b.victim == victim).map_or(given, |b| b.damage),
            flags: c.int(4),
            means: c.int(5),
            weapon: c.int(6),
            point: vec3_if(c.whole(7)),
            way: vec3_if(c.whole(8)),
            location: c.whole(9),
        });
        let was = e;
        if !tell(K::PlayerDamage, BEFORE, &mut e) {
            return;
        }
        change(c, &AT, &was, &e);
        c.next();
        complete(&mut e);
        e.health_after = read(victim + ent::HEALTH);
        tell(K::PlayerDamage, AFTER, &mut e);
    });
    put.on(&[K::PlayerKilled], game::Scr_PlayerKilled, |c| {
        const AT: Order = Order { damage: 3, flags: None, means: 4, weapon: Some(5), point: None, way: 6, location: 7 };
        let victim = c.whole(0);
        let given = c.int(3);
        let base = BASE.get().filter(|b| b.victim == victim);
        let mut e = damage(Hit {
            victim,
            inflictor: c.whole(1),
            attacker: c.whole(2),
            damage: given,
            base: base.map_or(given, |b| b.damage),
            flags: 0,
            means: c.int(4),
            weapon: c.int(5),
            point: base.and_then(|b| b.point),
            way: vec3_if(c.whole(6)),
            location: c.whole(7),
        });
        let was = e;
        tell(K::PlayerKilled, BEFORE, &mut e);
        change(c, &AT, &was, &e);
        c.next();
        complete(&mut e);
        e.health_after = read(victim + ent::HEALTH);
        tell(K::PlayerKilled, AFTER, &mut e);
    });
    put.on(&[K::EntityDamage], game::G_Damage, |c| {
        const AT: Order =
            Order { damage: 5, flags: Some(6), means: 7, weapon: None, point: Some(4), way: 3, location: 8 };
        let victim = c.whole(0);
        let is_player = read::<u32>(victim + ent::CLIENT) != 0;
        if is_player || read::<u8>(victim + ent::CAN_BE_HURT) == 0 {
            return c.next();
        }
        let (inflictor, attacker) = (c.whole(1), c.whole(2));
        let mut e = damage(Hit {
            victim,
            inflictor,
            attacker,
            damage: c.int(5),
            base: c.int(5),
            flags: c.int(6),
            means: c.int(7),
            weapon: weapon_of(attacker, inflictor),
            point: vec3_if(c.whole(4)),
            way: vec3_if(c.whole(3)),
            location: c.whole(8),
        });
        let was = e;
        if !tell(K::EntityDamage, BEFORE, &mut e) {
            return;
        }
        change(c, &AT, &was, &e);
        c.next();
        complete(&mut e);
        e.health_after = read(victim + ent::HEALTH);
        tell(K::EntityDamage, AFTER, &mut e);
    });
}

/// The words of the command the game looks at now: the first, and the whole line.
pub fn command() -> (String, String) {
    const SIZE: u32 = 0x800;
    calls::with(|f| {
        let first = guest::text(f.call(program::Cmd_Argv, &[0u32.into()]) as u32);
        let room = f.room(SIZE);
        f.call(program::Cmd_ArgsBuffer, &[room.into(), SIZE.into()]);
        let rest = guest::text(room);
        let line = if rest.is_empty() { first.clone() } else { format!("{first} {rest}") };
        (first, line)
    })
    .unwrap_or_default()
}

fn words(put: &mut Put) {
    put.on(&[K::Chat], game::G_Say, |c| {
        let was = text(c.whole(3));
        let mut e = Chat { head: HEAD, player: number(c.whole(0)), team: i32::from(c.int(2) != 0), text: was };
        if !tell(K::Chat, BEFORE, &mut e) {
            return;
        }
        if !std::ptr::eq(e.text, was) {
            // SAFETY: a text the plugin keeps until the event is over.
            c.set_whole(3, scratch::text(&unsafe { crate::state::given(e.text) }));
        }
        e.text = text(c.whole(3));
        c.next();
        tell(K::Chat, AFTER, &mut e);
    });
    put.on(&[K::PlayerCommand], game::ClientCommand, |c| {
        let player = c.int(0);
        let (name, line) = command();
        let both = [name, line].map(|t| CString::new(t).unwrap_or_default());
        let mut e = PlayerCommand { head: HEAD, player, name: both[0].as_ptr(), text: both[1].as_ptr() };
        if tell(K::PlayerCommand, BEFORE, &mut e) {
            c.next();
            tell(K::PlayerCommand, AFTER, &mut e);
        }
    });
    put.on(&[K::Notify], program::Scr_NotifyNum, |c| {
        const THINGS: u32 = 0;
        let (n, class, name) = (c.whole(0), c.whole(1), c.whole(2));
        let entity = if class == THINGS { or_nobody(n) } else { NOBODY };
        let name = text(ask(program::SL_ConvertToString, &[name.into()]) as u32);
        let mut e = Notify { head: HEAD, entity, name };
        tell(K::Notify, BEFORE, &mut e);
        c.next();
        tell(K::Notify, AFTER, &mut e);
    });
}

/// The step the game is at now: the player's state and their controls.
fn step(side: Side) -> (u32, Controls) {
    let step: u32 = read(match side {
        Side::Server => places::game_pm,
        Side::Client => places::client_pm,
    });
    (read(step), controls(step + 4))
}

thread_local! {
    /// The state whose speed is changed now, and how deep the stack was then: walking goes over into falling, and the
    /// change must not count twice.
    static FASTER: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
}

fn moving(put: &mut Put, side: Side) {
    let [whole, walk, air, jump, animate] = match side {
        Side::Server => [game::Pmove, game::PM_WalkMove, game::PM_AirMove, game::PM_CheckJump, game::BG_ExecuteCommand],
        Side::Client => [own::Pmove, own::PM_WalkMove, own::PM_AirMove, own::PM_CheckJump, own::BG_ExecuteCommand],
    };
    put.on(&[K::Move], whole, move |c| {
        let at = c.whole(0);
        let ps: u32 = read(at);
        let was = controls(at + 4);
        let now = |controls| Move {
            head: HEAD,
            player: read(ps + state::PLAYER),
            side: side as u32,
            state: ps,
            controls,
            origin: vec3(ps + state::ORIGIN),
            velocity: vec3(ps + state::VELOCITY),
        };
        let keep = |was: &Move, now: &Move| {
            for (at, was, now) in
                [(state::ORIGIN, was.origin, now.origin), (state::VELOCITY, was.velocity, now.velocity)]
            {
                if was != now {
                    put_vec3(ps + at, now);
                }
            }
        };
        let mut e = now(was);
        let told = e;
        if !tell(K::Move, BEFORE, &mut e) {
            // They stay where they are, and the time goes by.
            return write(ps + state::TIME, was.time);
        }
        put_controls(at + 4, &was, &e.controls);
        keep(&told, &e);
        c.next();
        let mut e = now(e.controls);
        let told = e;
        tell(K::Move, AFTER, &mut e);
        keep(&told, &e);
    });
    for function in [walk, air] {
        put.on(&[K::MoveSpeed], function, move |c| {
            let (ps, controls) = step(side);
            let sp = c.cpu().gpr[1] as u32;
            let outer = FASTER.get();
            if outer.0 == ps && sp < outer.1 {
                return c.next();
            }
            let mut e = MoveSpeed {
                head: HEAD,
                player: read(ps + state::PLAYER),
                side: side as u32,
                state: ps,
                controls,
                stance: stance(ps),
                aim: read(ps + state::AIM),
                on_ground: i32::from(read::<u32>(ps + state::GROUND) != crate::shape::NONE),
                scale: 1.0,
            };
            if !tell(K::MoveSpeed, BEFORE, &mut e) {
                e.scale = 0.0;
            }
            // All the game's own factors start from this one.
            let usual: i32 = read(ps + state::SPEED);
            let scale = if e.scale.is_finite() { e.scale.clamp(0.0, 100.0) } else { 1.0 };
            put_changed(ps + state::SPEED, usual, (usual as f32 * scale).round() as i32);
            FASTER.set((ps, sp));
            c.next();
            FASTER.set((0, 0));
            write(ps + state::SPEED, usual);
            tell(K::MoveSpeed, AFTER, &mut e);
        });
    }
    put.on(&[K::Jump], jump, move |c| {
        const UP: i32 = 10;
        let (ps, controls) = step(side);
        let held = read::<u32>(ps + state::MOVE_FLAGS) & state::JUMP_HELD != 0;
        if controls.up < UP || held {
            return c.next();
        }
        let mut e = Jump { head: HEAD, player: read(ps + state::PLAYER), side: side as u32, state: ps, speed: 0.0 };
        if !tell(K::Jump, BEFORE, &mut e) {
            return c.give(0);
        }
        c.next();
        if c.result() == 0 {
            return;
        }
        let up = ps + state::VELOCITY + 8;
        let speed = read(up);
        e.speed = speed;
        tell(K::Jump, AFTER, &mut e);
        put_changed(up, speed, e.speed);
    });
    put.on(&[K::Animation], animate, move |c| animation(c, side));
}

/// The game gives a player's body one or two animations at once, each for a part of it: the parts first, then the
/// animations' numbers.
fn animation(c: &mut Call, side: Side) {
    let (ps, command) = (c.whole(0), c.whole(1));
    let mut words: [u16; 8] = std::array::from_fn(|n| read(command + n as u32 * 2));
    let player = read(ps + state::PLAYER);
    let event = |part: u16, animation: u16| Animation {
        head: HEAD,
        player,
        side: side as u32,
        state: ps,
        part: part.into(),
        animation: i32::from(animation),
    };
    let mut changed = false;
    for n in 0..2 {
        if words[n] == 0 {
            continue;
        }
        let mut e = event(words[n], words[2 + n]);
        if !tell(K::Animation, BEFORE, &mut e) {
            (words[n], changed) = (0, true);
        } else if e.animation != i32::from(words[2 + n]) {
            (words[2 + n], changed) = (e.animation as u16, true);
        }
    }
    if words[0] == 0 {
        // The game looks at the second only if there is a first.
        (words[0], words[2]) = (words[1], words[3]);
        (words[1], words[3]) = (0, 0);
    }
    if words[0] == 0 {
        return c.give(0);
    }
    if changed {
        let all: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
        c.set_whole(1, scratch::some(&all));
    }
    c.next();
    for n in (0..2).filter(|&n| words[n] != 0) {
        tell(K::Animation, AFTER, &mut event(words[n], words[2 + n]));
    }
}

/// What the game keeps of a weapon that goes off: ahead, right, up, the muzzle and the weapon's own numbers.
pub mod muzzle {
    pub const SIZE: u32 = 0x48;
    pub const AHEAD: u32 = 0x0;
    pub const PLACE: u32 = 0x24;
    pub const WEAPON: u32 = 0x3C;
}

thread_local! {
    /// The bullets that fly now, the outer one first: how deep the stack was, and what each met. The game may leave one
    /// in the middle.
    static FLYING: RefCell<Vec<(u32, Option<Trace>)>> = const { RefCell::new(Vec::new()) };
}

fn shooting(put: &mut Put) {
    put.on(&[K::Fire], game::FireWeapon, |c| {
        let entity = c.whole(0);
        let player: u32 = read(entity + ent::CLIENT);
        let at_gun = player != 0 && read::<u32>(player + state::FLAGS) & state::AT_GUN != 0;
        if player == 0 || (at_gun && read::<u8>(entity + ent::ACTIVE) != 0) {
            return c.next();
        }
        let (muzzle, direction) = calls::with(|f| {
            let room = f.room(muzzle::SIZE);
            f.call(game::CalcMuzzlePoints, &[entity.into(), room.into()]);
            (vec3(room + muzzle::PLACE), vec3(room + muzzle::AHEAD))
        })
        .unwrap_or_default();
        let mut e = Fire {
            head: HEAD,
            player: number(entity),
            weapon: read(entity + ent::WEAPON),
            muzzle,
            direction,
            aim: read(player + state::AIM),
        };
        if tell(K::Fire, BEFORE, &mut e) {
            c.next();
            tell(K::Fire, AFTER, &mut e);
        }
    });
    put.on(&[K::Melee], game::Weapon_Melee, |c| {
        let (entity, at) = (c.whole(0), c.whole(1));
        let mut e = Melee {
            head: HEAD,
            player: number(entity),
            weapon: read(entity + ent::WEAPON),
            start: vec3(at + muzzle::PLACE),
            direction: vec3(at + muzzle::AHEAD),
        };
        let was = e;
        if !tell(K::Melee, BEFORE, &mut e) {
            return;
        }
        for (n, was, now) in [(muzzle::PLACE, was.start, e.start), (muzzle::AHEAD, was.direction, e.direction)] {
            if was != now {
                put_vec3(at + n, now);
            }
        }
        c.next();
        tell(K::Melee, AFTER, &mut e);
    });
    put.on(&[K::Bullet], game::Bullet_Fire_Extended, |c| {
        let (start, end) = (vec3(c.whole(2)), vec3(c.whole(3)));
        let numbers: u32 = read(c.whole(6) + muzzle::WEAPON);
        let mut e = Bullet {
            head: HEAD,
            attacker: number(c.whole(1)),
            weapon: if numbers == 0 { 0 } else { read(numbers) },
            start,
            end,
            damage: c.int(4),
            passed: c.int(5),
            trace: Trace { fraction: 1.0, end, entity: NOBODY, ..Default::default() },
        };
        let was = e;
        if !tell(K::Bullet, BEFORE, &mut e) {
            return;
        }
        // The game writes to where the start is when the bullet goes on behind glass.
        for (n, was, now) in [(2, was.start, e.start), (3, was.end, e.end)] {
            if was != now {
                c.set_whole(n, scratch::vector(now));
            }
        }
        if was.damage != e.damage {
            c.set_int(4, e.damage);
        }
        let sp = c.cpu().gpr[1] as u32;
        FLYING.with_borrow_mut(|f| {
            f.retain(|(deep, _)| *deep > sp);
            f.push((sp, None));
        });
        c.next();
        let met = FLYING.with_borrow_mut(|f| {
            let met = f.iter().find(|(deep, _)| *deep == sp).and_then(|(_, t)| *t);
            f.retain(|(deep, _)| *deep > sp);
            met
        });
        if let Some(t) = met {
            e.trace = t;
        }
        tell(K::Bullet, AFTER, &mut e);
    });
    put.on(&[K::Bullet], game::trap_LocationalTrace, |c| {
        let out = c.whole(0);
        c.next();
        // The first one after a bullet starts is its own.
        FLYING.with_borrow_mut(|f| {
            if let Some((_, met @ None)) = f.last_mut() {
                *met = Some(trace(out));
            }
        });
    });
    put.on(&[K::Launch], game::fire_grenade, |c| {
        let (owner, start, velocity) = (c.whole(0), c.whole(1), c.whole(2));
        let mut e = Launch {
            head: HEAD,
            owner: number(owner),
            weapon: c.int(3),
            origin: vec3(start),
            velocity: vec3(velocity),
            entity: NOBODY,
        };
        let was = e;
        // The game goes on with what it gets, so there is no keeping it from flying: it is gone at once instead.
        let flies = tell(K::Launch, BEFORE, &mut e);
        for (n, was, now) in [(1, was.origin, e.origin), (2, was.velocity, e.velocity)] {
            if was != now {
                c.set_whole(n, scratch::vector(now));
            }
        }
        c.next();
        launched(c, &mut e, flies);
    });
    put.on(&[K::Launch], game::fire_rocket, |c| {
        /// In the weapon's own numbers: units a second.
        const SPEED: u32 = 0x320;
        let (owner, start, way) = (c.whole(0), c.whole(1), vec3(c.whole(2)));
        let weapon: i32 = read(owner + ent::WEAPON);
        let numbers = ask(game::BG_GetWeaponDef, &[weapon.into()]) as u32;
        let speed = if numbers == 0 { 0.0 } else { read::<i32>(numbers + SPEED) as f32 };
        let mut e = Launch {
            head: HEAD,
            owner: number(owner),
            weapon,
            origin: vec3(start),
            velocity: Vec3 { x: way.x * speed, y: way.y * speed, z: way.z * speed },
            entity: NOBODY,
        };
        let was = e;
        let flies = tell(K::Launch, BEFORE, &mut e);
        if was.origin != e.origin {
            c.set_whole(1, scratch::vector(e.origin));
        }
        c.next();
        let rocket = c.result();
        if was.velocity != e.velocity && rocket != 0 {
            put_vec3(rocket + ent::FLIES, e.velocity);
        }
        launched(c, &mut e, flies);
    });
    put.on(&[K::Explosion], game::G_RadiusDamage, |c| {
        let origin = c.whole(0);
        let mut e = Explosion {
            head: HEAD,
            origin: vec3(origin),
            attacker: number(c.whole(2)),
            inner_damage: c.real(0),
            outer_damage: c.real(1),
            radius: c.real(2),
            means: c.int(7),
        };
        let was = e;
        if !tell(K::Explosion, BEFORE, &mut e) {
            return c.give(0);
        }
        if was.origin != e.origin {
            c.set_whole(0, scratch::vector(e.origin));
        }
        for (n, v) in [(0, e.inner_damage), (1, e.outer_damage), (2, e.radius)] {
            c.set_real(n, v);
        }
        if was.means != e.means {
            c.set_int(7, e.means);
        }
        c.next();
        tell(K::Explosion, AFTER, &mut e);
    });
}

fn launched(c: &mut Call, e: &mut Launch, flies: bool) {
    let thing = c.result();
    e.entity = number(thing);
    if flies {
        tell(K::Launch, AFTER, e);
    } else if thing != 0 {
        // The game still looks at it, so it goes in its next step. Until then nobody sees it.
        const HIDDEN: u32 = 1;
        write(thing + ent::NEXT_THINK, read::<i32>(level::TIME) + 1);
        write(thing + ent::THINK, gone());
        write(thing + ent::SEEN, read::<u32>(thing + ent::SEEN) | HIDDEN);
    }
}

/// What a thing does that is to be gone.
fn gone() -> u32 {
    fod_runtime::machine::own_function("a thing that was taken back", |c| {
        ask(game::G_FreeEntity, &[(c.gpr[3] as u32).into()])
    })
}

/// The weapon a mod says it did a hurt with, while `work` hurts: the game would work it out for itself.
pub fn name_weapon(weapon: i32, work: impl FnOnce()) {
    NAMED.set(Some(weapon));
    work();
    forget_weapon();
}

/// The game may leave the middle of it.
pub fn forget_weapon() {
    NAMED.set(None);
}

thread_local! {
    static NAMED: Cell<Option<i32>> = const { Cell::new(None) };
}

/// Puts it in before anybody is told.
pub fn named_weapon() -> [fod_runtime::hooks::Request; 2] {
    [(game::Scr_PlayerDamage, 6), (game::Scr_PlayerKilled, 5)].map(|(function, n)| {
        super::hook(function, i32::MAX, move |c| {
            if let Some(w) = NAMED.get() {
                c.set_int(n, w);
            }
            c.next();
        })
    })
}

/// Everybody's speed, for `StateField::Speed`: the game writes it anew in every step.
pub fn set_speed(player: u32, speed: i32) {
    write(player + state::SPEED, speed);
    let clients: u32 = read(places::level);
    if player.checked_sub(clients).is_some_and(|n| n < client::SIZE * crate::shape::PLAYERS as u32) {
        write(player + client::MAX_SPEED, speed);
    }
}
