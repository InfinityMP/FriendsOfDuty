//! How the game's own structures lie in its memory, and how they are read as those of the plugin ABI.

use crate::known::{game, places};
use fod_plugin::abi::{Button, Controls, Head, NOBODY, Stance, Trace, Vec3};
use fod_runtime::calls::{self, Value};
use fod_runtime::guest::{self, Number, read, write};
use std::ffi::c_char;

/// The players there can be.
pub const PLAYERS: i32 = 8;
/// All the things there can be.
pub const ENTITIES: i32 = 1024;
/// Where the game means no entity.
pub const NONE: u32 = 0x3FF;

/// A thing in the world, on the host.
pub mod ent {
    pub const SIZE: u32 = 0x31C;
    pub const TYPE: u32 = 0x4;
    pub const FLAGS: u32 = 0x8;
    pub const EVENT_ABOUT: u32 = 0xA0;
    pub const WEAPON: u32 = 0xC8;
    /// For an event with a place: which way.
    pub const WAY: u32 = 0xD8;
    pub const MINS: u32 = 0x104;
    pub const MAXS: u32 = 0x110;
    pub const CONTENTS: u32 = 0x11C;
    pub const ORIGIN: u32 = 0x138;
    pub const ANGLES: u32 = 0x144;
    pub const OWNER: u32 = 0x150;
    pub const CLIENT: u32 = 0x15C;
    pub const IN_USE: u32 = 0x164;
    pub const CAN_BE_HURT: u32 = 0x175;
    pub const ACTIVE: u32 = 0x176;
    pub const MODEL: u32 = 0x179;
    pub const CLASS_NAME: u32 = 0x17C;
    pub const SPAWN_FLAGS: u32 = 0x180;
    pub const TARGET: u32 = 0x1DC;
    pub const TARGET_NAME: u32 = 0x1DE;
    pub const NEXT_THINK: u32 = 0x204;
    /// The function it then does.
    pub const THINK: u32 = 0x208;
    /// Bits: who is told of it.
    pub const SEEN: u32 = 0xF4;
    pub const HEALTH: u32 = 0x238;
    /// Where a thing that flies is going, in units a second.
    pub const FLIES: u32 = 0x24;
}

/// The match as a whole, on the host.
pub mod level {
    use crate::known::places;
    /// Not 0 while a map is set up, when things may be asked for in advance.
    pub const PREPARING: u32 = places::level + 0x1C;
    /// One more than the highest number of a thing in use.
    pub const COUNT: u32 = places::level + 0xC;
    pub const TIME: u32 = places::level + 0x1E8;
}

/// What the host keeps of a player: their state first.
pub mod client {
    pub const SIZE: u32 = 0x22F8;
    pub const SCORE: u32 = 0x2100;
    pub const DEATHS: u32 = 0x2104;
    /// 2 when they are in the match.
    pub const CONNECTED: u32 = 0x210C;
    pub const CONTROLS: u32 = 0x2110;
    pub const MAX_SPEED: u32 = 0x2174;
    pub const TEAM: u32 = 0x21A8;
    pub const NAME: u32 = 0x21E0;
}

/// A player's state, the same on both sides.
pub mod state {
    pub const TIME: u32 = 0x0;
    pub const MOVE_TYPE: u32 = 0x4;
    pub const MOVE_FLAGS: u32 = 0xC;
    pub const ORIGIN: u32 = 0x14;
    pub const VELOCITY: u32 = 0x20;
    pub const WEAPON_TIME: u32 = 0x2C;
    pub const GRAVITY: u32 = 0x3C;
    pub const LEAN: u32 = 0x40;
    pub const SPEED: u32 = 0x44;
    pub const ADDED_ANGLES: u32 = 0x48;
    pub const GROUND: u32 = 0x78;
    pub const LEGS: u32 = 0x94;
    pub const BODY: u32 = 0x9C;
    pub const FLAGS: u32 = 0xA4;
    pub const PLAYER: u32 = 0xD0;
    pub const WEAPON: u32 = 0xD4;
    pub const WEAPON_STATE: u32 = 0xD8;
    pub const AIM: u32 = 0xDC;
    pub const VIEW_ANGLES: u32 = 0xE4;
    pub const VIEW_HEIGHT: u32 = 0xF4;
    pub const HEALTH: u32 = 0x118;
    pub const MAX_HEALTH: u32 = 0x120;
    pub const AMMO: u32 = 0x130;
    pub const CLIP: u32 = 0x230;
    pub const WEAPONS: u32 = 0x330;
    pub const SPREAD: u32 = 0x3FC;

    /// In `MOVE_FLAGS`.
    pub const PRONE: u32 = 1;
    pub const CROUCHED: u32 = 2;
    pub const JUMP_HELD: u32 = 8;
    /// In `FLAGS`: at a gun that stands somewhere.
    pub const AT_GUN: u32 = 0xC000;
    /// An animation's number changes this bit whenever it begins again.
    pub const AGAIN: u32 = 0x200;
}

/// How an event begins before anybody is told of it.
pub const HEAD: Head = Head { size: 0, kind: 0, phase: 0, cancel: 0 };

pub fn vec3(at: u32) -> Vec3 {
    Vec3 { x: read(at), y: read(at + 4), z: read(at + 8) }
}

/// The same, or nothing where the game gives no place.
pub fn vec3_if(at: u32) -> Option<Vec3> {
    (at != 0).then(|| vec3(at))
}

pub fn put_vec3(at: u32, v: Vec3) {
    [v.x, v.y, v.z].iter().zip(0..).for_each(|(v, n)| write(at + n * 4, *v));
}

/// Writes what a mod changed, and leaves the rest as it is to the last bit.
pub fn put_changed<T: Number + PartialEq>(at: u32, was: T, now: T) {
    if was != now {
        write(at, now);
    }
}

/// A text of the game's as it is handed to a plugin: where it lies.
pub fn text(at: u32) -> *const c_char {
    if at == 0 { std::ptr::null() } else { guest::start().wrapping_add(at as usize).cast_const().cast() }
}

/// A script's text by its number.
pub fn script_text(id: u16) -> u32 {
    if id == 0 { 0 } else { ask(game::SL_ConvertToString, &[u32::from(id).into()]) as u32 }
}

/// Calls a function of the game. 0 on a thread that is not the game's.
pub fn ask(function: u32, with: &[Value]) -> u64 {
    calls::with(|f| f.call(function, with)).unwrap_or(0)
}

/// Whether this computer hosts the match.
pub fn hosting() -> bool {
    let variable: u32 = if calls::is_main() { read(places::sv_running) } else { 0 };
    variable != 0 && read::<i32>(variable + 0x20) != 0 && read::<u32>(places::level) != 0
}

/// Whether this computer shows a match.
pub fn watching() -> bool {
    const ACTIVE: i32 = 7;
    calls::is_main() && read::<i32>(places::cls_state) >= ACTIVE && read::<u32>(places::cg_snap) != 0
}

/// Where the thing with this number is, if this computer hosts, whether it is in use or not.
pub fn entity(n: i32) -> Option<u32> {
    ((0..ENTITIES).contains(&n) && hosting()).then(|| places::g_entities + n as u32 * ent::SIZE)
}

pub fn used(n: i32) -> Option<u32> {
    entity(n).filter(|&e| read::<u8>(e + ent::IN_USE) != 0)
}

/// What the host keeps of a player who is in the match, and their entity.
pub fn player(n: i32) -> Option<(u32, u32)> {
    let e = entity(n).filter(|_| n < PLAYERS)?;
    let c: u32 = read(e + ent::CLIENT);
    (c != 0 && read::<i32>(c + client::CONNECTED) == 2).then_some((e, c))
}

/// The number of the thing at this place.
pub fn number(at: u32) -> i32 {
    match at.checked_sub(places::g_entities).map(|n| n / ent::SIZE) {
        Some(n) if n < ENTITIES as u32 => n as i32,
        _ => NOBODY,
    }
}

pub fn or_nobody(n: u32) -> i32 {
    if n == NONE { NOBODY } else { n as i32 }
}

/// The weapon that did it: a grenade's own, or that of the one who shot.
pub fn weapon_of(attacker: u32, inflictor: u32) -> i32 {
    const FLIES: i32 = 4;
    let from = if inflictor != 0 && read::<i32>(inflictor + ent::TYPE) == FLIES { inflictor } else { attacker };
    if from == 0 { 0 } else { read(from + ent::WEAPON) }
}

pub fn stance(player: u32) -> u32 {
    let flags: u32 = read(player + state::MOVE_FLAGS);
    let stance = match flags {
        f if f & state::PRONE != 0 => Stance::Prone,
        f if f & state::CROUCHED != 0 => Stance::Crouch,
        _ => Stance::Stand,
    };
    stance as u32
}

/// How a trace says what it met.
pub fn trace(at: u32) -> Trace {
    Trace {
        fraction: read(at),
        end: vec3(at + 0x4),
        normal: vec3(at + 0x10),
        surface_flags: read(at + 0x1C),
        contents: read(at + 0x20),
        entity: or_nobody(read::<u16>(at + 0x28).into()),
        hit_location: u32::from(read::<u16>(at + 0x2C)),
        start_solid: read::<u8>(at + 0x2F).into(),
        all_solid: read::<u8>(at + 0x2E).into(),
    }
}
pub const TRACE: u32 = 0x30;

const STEPS: f32 = 65536.0 / 360.0;

/// Angles as the game sends them.
pub fn from_steps(at: u32) -> Vec3 {
    let one = |n: u32| f32::from(read::<u32>(at + n * 4) as i16) / STEPS;
    Vec3 { x: one(0), y: one(1), z: one(2) }
}

fn steps(degrees: f32) -> u32 {
    (degrees * STEPS).round() as i64 as u32 & 0xFFFF
}

pub fn put_steps(at: u32, was: Vec3, now: Vec3) {
    for (n, (was, now)) in [(was.x, now.x), (was.y, now.y), (was.z, now.z)].into_iter().enumerate() {
        if was != now {
            write(at + n as u32 * 4, steps(now));
        }
    }
}

/// Where in a player's controls each button is: the byte, and the bit in it. Jumping is no button there.
const BUTTONS: [(Button, u32, u8); 11] = [
    (Button::Attack, 4, 0x1),
    (Button::Aim, 4, 0x10),
    (Button::Use, 4, 0x40),
    (Button::Melee, 4, 0x20),
    (Button::Reload, 7, 0x2),
    (Button::Crouch, 5, 0x80),
    (Button::Prone, 5, 0x40),
    (Button::LeanLeft, 5, 0x10),
    (Button::LeanRight, 5, 0x20),
    (Button::Mod1, 4, 0x8),
    (Button::Mod2, 7, 0x20),
];
const JUMPS: i8 = 10;

pub fn controls(at: u32) -> Controls {
    let signed = |n: u32| read::<u8>(at + n) as i8;
    let mut buttons = 0;
    for (button, byte, bit) in BUTTONS {
        if read::<u8>(at + byte) & bit != 0 {
            buttons |= button as u32;
        }
    }
    if signed(0x16) >= JUMPS {
        buttons |= Button::Jump as u32;
    }
    Controls {
        time: read(at),
        buttons,
        weapon: read::<u8>(at + 6).into(),
        angles: from_steps(at + 8),
        forward: signed(0x14).into(),
        right: signed(0x15).into(),
        up: signed(0x16).into(),
    }
}

/// Holds these buttons down, or lets them go.
pub fn press(at: u32, which: u32, down: u32) {
    for (button, byte, bit) in BUTTONS {
        if which & button as u32 != 0 {
            let old: u8 = read(at + byte);
            write(at + byte, if down & button as u32 != 0 { old | bit } else { old & !bit });
        }
    }
    if which & Button::Jump as u32 != 0 {
        write(at + 0x16, if down & Button::Jump as u32 != 0 { 127u8 } else { 0 });
    }
}

pub fn put_controls(at: u32, was: &Controls, now: &Controls) {
    put_changed(at, was.time, now.time);
    put_changed(at + 6, was.weapon as u8, now.weapon as u8);
    put_steps(at + 8, was.angles, now.angles);
    for (n, was, now) in [(0x14, was.forward, now.forward), (0x15, was.right, now.right), (0x16, was.up, now.up)] {
        put_changed(at + n, was as u8, now.clamp(-127, 127) as i8 as u8);
    }
    press(at, was.buttons ^ now.buttons, now.buttons);
}

/// What lies ahead, to the left and above of somebody who looks at these angles.
pub fn axis(angles: Vec3) -> [Vec3; 3] {
    let (sp, cp) = angles.x.to_radians().sin_cos();
    let (sy, cy) = angles.y.to_radians().sin_cos();
    let (sr, cr) = angles.z.to_radians().sin_cos();
    [
        Vec3 { x: cp * cy, y: cp * sy, z: -sp },
        Vec3 { x: sr * sp * cy - cr * sy, y: sr * sp * sy + cr * cy, z: sr * cp },
        Vec3 { x: cr * sp * cy + sr * sy, y: cr * sp * sy - sr * cy, z: cr * cp },
    ]
}

pub fn angles([ahead, left, up]: [Vec3; 3]) -> Vec3 {
    let pitch = -ahead.z.clamp(-1.0, 1.0).asin();
    let (yaw, roll) = if ahead.x.hypot(ahead.y) > 1e-4 {
        (ahead.y.atan2(ahead.x), left.z.atan2(up.z))
    } else {
        // Straight up or down, where turning and leaning over are the same.
        ((-left.x).atan2(left.y), 0.0)
    };
    Vec3 { x: pitch.to_degrees(), y: yaw.to_degrees(), z: roll.to_degrees() }
}

pub fn put_axis(at: u32, axis: [Vec3; 3]) {
    axis.iter().zip(0..).for_each(|(v, n)| put_vec3(at + n * 12, *v));
}

pub fn get_axis(at: u32) -> [Vec3; 3] {
    [vec3(at), vec3(at + 12), vec3(at + 24)]
}

pub fn dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// Room of ours in the game's memory for what a mod changed, while the game uses it. Taken in turns: a call of the
/// game may be inside another one, but not that many deep.
pub mod scratch {
    use super::{Vec3, put_vec3};
    use fod_runtime::guest::{bytes, write_text};
    use fod_runtime::machine::small;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    struct Turns {
        start: OnceLock<u32>,
        next: AtomicU32,
        size: u32,
        count: u32,
    }

    impl Turns {
        const fn new(size: u32, count: u32) -> Self {
            Self { start: OnceLock::new(), next: AtomicU32::new(0), size, count }
        }

        fn take(&self) -> u32 {
            let start = *self.start.get_or_init(|| small(self.size * self.count));
            start + self.next.fetch_add(1, Relaxed) % self.count * self.size
        }
    }

    pub fn vector(v: Vec3) -> u32 {
        static ROOM: Turns = Turns::new(16, 256);
        let at = ROOM.take();
        put_vec3(at, v);
        at
    }

    /// Up to 16 bytes.
    pub fn some(what: &[u8]) -> u32 {
        static ROOM: Turns = Turns::new(16, 64);
        let at = ROOM.take();
        bytes(at, what.len().min(16)).copy_from_slice(&what[..what.len().min(16)]);
        at
    }

    /// Cut to 2047 bytes.
    pub fn text(text: &str) -> u32 {
        static ROOM: Turns = Turns::new(2048, 32);
        let at = ROOM.take();
        write_text(at, 2048, text);
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs() < 1e-3
    }

    #[test]
    fn angles_there_and_back() {
        for (x, y, z) in [(0.0, 0.0, 0.0), (10.0, 100.0, 0.0), (-60.0, -170.0, 15.0), (89.0, 45.0, -5.0)] {
            let a = Vec3 { x, y, z };
            let b = angles(axis(a));
            assert!(close(a, b), "{a:?} {b:?}");
        }
        let up = angles(axis(Vec3 { x: -90.0, y: 30.0, z: 0.0 }));
        assert!((up.x + 90.0).abs() < 0.1 && (up.y - 30.0).abs() < 0.1, "{up:?}");
    }

    #[test]
    fn an_axis_as_the_game_has_it() {
        let [ahead, left, up] = axis(Vec3 { x: 0.0, y: 90.0, z: 0.0 });
        assert!(close(ahead, Vec3 { x: 0.0, y: 1.0, z: 0.0 }));
        assert!(close(left, Vec3 { x: -1.0, y: 0.0, z: 0.0 }));
        assert!(close(up, Vec3 { x: 0.0, y: 0.0, z: 1.0 }));
    }

    #[test]
    fn degrees_as_steps() {
        assert_eq!((steps(0.0), steps(90.0), steps(-90.0), steps(360.0)), (0, 0x4000, 0xC000, 0));
    }
}
