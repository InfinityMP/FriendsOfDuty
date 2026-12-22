//! The plugin ABI, as it lies in memory. `include/fod_plugin.h` is made from this file.
//!
//! How it may change: a table or an event only ever gets longer, at its end, and says its own size first. A plugin
//! that wants something newer than the first version looks at the size before it uses it. Numbers of kinds, fields and
//! parts never change their meaning.
//!
//! Texts end with a zero byte and are UTF-8. A text the game hands over is valid until the function it was handed to
//! returns. A function that writes a text into `out` gives the length of the whole text, and cuts what does not fit.
//! Functions that can fail give 1 when they did what was asked and 0 when not.
//!
//! The load function is called once, before the game begins, and on a thread of its own. Everything after it is called
//! on the game's main thread, and the tables may be used only there: while the plugin is loaded, and inside its
//! callbacks. The exceptions: `Core::later`, the functions of `Rooms` that say so, and a `Provider`'s own functions,
//! which the game calls on the network's thread too.

use std::ffi::{c_char, c_void};

/// The version of the whole. It changes only if something here had to be broken.
pub const ABI: u32 = 1;

/// The function every plugin has, by the name `fod_plugin_load`. It asks for the events and hooks it wants, which it
/// can only do here, and gives 1. If it gives 0, the plugin is not used and the player is told why (`Core::fail`).
pub type Load = unsafe extern "C" fn(api: *const Api, me: *mut Mod) -> i32;

/// One loaded plugin, as the game knows it.
#[repr(C)]
pub struct Mod {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Red, green, blue and how solid, each from 0 to 1.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// Something in the world, by its number. The first ones are the players: as many as `Players::limit` says.
pub type Entity = i32;
/// A weapon by its number, 0 for none.
pub type Weapon = i32;
/// Where no entity is meant.
pub const NOBODY: i32 = -1;
/// The number of the map itself, as an entity.
pub const WORLD: i32 = 1022;

/// Everything the game offers. Each table begins with its own size in bytes.
#[repr(C)]
pub struct Api {
    pub size: u32,
    /// `ABI` of the game.
    pub abi: u32,
    /// The version of Friends of Duty.
    pub version: *const c_char,
    pub core: *const Core,
    pub memory: *const Memory,
    pub hooks: *const Hooks,
    pub events: *const Events,
    pub entities: *const Entities,
    pub players: *const Players,
    pub weapons: *const Weapons,
    pub world: *const World,
    pub scripts: *const Scripts,
    pub screen: *const Screen,
    pub scene: *const Scene,
    pub menus: *const Menus,
    pub console: *const Console,
    pub files: *const Files,
    pub net: *const Net,
    pub rooms: *const Rooms,
}

/// How much a line in the log matters.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info = 0,
    Warning = 1,
    Error = 2,
}

/// The plugin itself.
#[repr(C)]
pub struct Core {
    pub size: u32,
    /// Writes a line to the game's log. `level` is a `Level`.
    pub log: unsafe extern "C" fn(me: *mut Mod, level: u32, text: *const c_char),
    /// Says why the plugin cannot be used, before it gives 0 from its load function.
    pub fail: unsafe extern "C" fn(me: *mut Mod, text: *const c_char),
    /// The folder the mod is in.
    pub folder: unsafe extern "C" fn(me: *mut Mod, out: *mut c_char, size: u32) -> u32,
    /// A folder of the mod's own to write to, which exists.
    pub data_folder: unsafe extern "C" fn(me: *mut Mod, out: *mut c_char, size: u32) -> u32,
    /// The player's choice for an option in `mod.json`: a number, or 1 and 0 for a switch.
    pub option_number: unsafe extern "C" fn(me: *mut Mod, id: *const c_char, out: *mut f64) -> i32,
    /// The player's choice for an option that is a text.
    pub option_text: unsafe extern "C" fn(me: *mut Mod, id: *const c_char, out: *mut c_char, size: u32) -> u32,
    /// Milliseconds since the program started, with parts of them.
    pub clock: unsafe extern "C" fn() -> f64,
    /// Whether the mod `id` is in use.
    pub has_mod: unsafe extern "C" fn(id: *const c_char) -> i32,
    /// Offers a table of the plugin's own to other plugins, for as long as the program runs.
    pub offer: unsafe extern "C" fn(me: *mut Mod, name: *const c_char, version: u32, table: *const c_void) -> i32,
    /// A table another plugin offers, or null. The version must be the same.
    pub find: unsafe extern "C" fn(name: *const c_char, version: u32) -> *const c_void,
    /// Has `work` done on the game's main thread in its next turn. The one function that any thread may call.
    pub later: unsafe extern "C" fn(me: *mut Mod, work: unsafe extern "C" fn(*mut c_void), user: *mut c_void),
}

/// Something given to or by a function of the game.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Value {
    /// 0: a whole number or an address, in `whole`. 1: a number with a fraction, in `real`.
    pub kind: u32,
    pub whole: i64,
    pub real: f64,
}

/// The game's own memory and functions. Addresses are the console's, numbers lie in memory highest byte first; these
/// functions turn them round. An address where nothing is ends the game with a report.
#[repr(C)]
pub struct Memory {
    pub size: u32,
    /// The byte at the console's address 0.
    pub start: unsafe extern "C" fn() -> *mut u8,
    pub get_u8: unsafe extern "C" fn(at: u32) -> u8,
    pub get_u16: unsafe extern "C" fn(at: u32) -> u16,
    pub get_u32: unsafe extern "C" fn(at: u32) -> u32,
    pub get_f32: unsafe extern "C" fn(at: u32) -> f32,
    pub get_text: unsafe extern "C" fn(at: u32, out: *mut c_char, size: u32) -> u32,
    pub set_u8: unsafe extern "C" fn(at: u32, value: u8),
    pub set_u16: unsafe extern "C" fn(at: u32, value: u16),
    pub set_u32: unsafe extern "C" fn(at: u32, value: u32),
    pub set_f32: unsafe extern "C" fn(at: u32, value: f32),
    /// Room of the plugin's own, all zero, for as long as the program runs.
    pub room: unsafe extern "C" fn(size: u32) -> u32,
    /// The address of a function or a place the game's authors named, as in `G_Damage` (docs/MODS.md), or 0.
    pub address: unsafe extern "C" fn(name: *const c_char) -> u32,
    /// Calls a function of the game with up to 26 arguments. `result` may be null.
    pub call: unsafe extern "C" fn(function: u32, with: *const Value, count: u32, result: *mut Value) -> i32,
}

/// One call of a hooked function of the game.
#[repr(C)]
pub struct Call {
    _private: [u8; 0],
}

pub type HookCallback = unsafe extern "C" fn(call: *mut Call, user: *mut c_void);

/// Any function of the game, for what no event tells.
#[repr(C)]
pub struct Hooks {
    pub size: u32,
    /// Has `callback` called instead of the function at `function`. Higher priorities are asked first. Only while the
    /// plugin is loaded.
    pub add: unsafe extern "C" fn(
        me: *mut Mod,
        function: u32,
        priority: i32,
        callback: HookCallback,
        user: *mut c_void,
    ) -> i32,
    /// Runs the function itself, after the other hooks before it. Without this it does not run. The game may leave a
    /// function without coming back: hold no lock meanwhile.
    pub next: unsafe extern "C" fn(call: *mut Call),
    /// Whole numbers and addresses: `n` counts the arguments from 0, those with a fraction too. The first eight.
    pub get_int: unsafe extern "C" fn(call: *mut Call, n: u32) -> i64,
    pub set_int: unsafe extern "C" fn(call: *mut Call, n: u32, value: i64),
    /// Numbers with a fraction: `n` counts only those, from 0.
    pub get_float: unsafe extern "C" fn(call: *mut Call, n: u32) -> f64,
    pub set_float: unsafe extern "C" fn(call: *mut Call, n: u32, value: f64),
    /// What the function gave, after `next`; or what it is to give.
    pub get_result: unsafe extern "C" fn(call: *mut Call) -> i64,
    pub set_result: unsafe extern "C" fn(call: *mut Call, value: i64),
    pub get_float_result: unsafe extern "C" fn(call: *mut Call) -> f64,
    pub set_float_result: unsafe extern "C" fn(call: *mut Call, value: f64),
    /// Where the function was called from: the address the call comes back to, just after the instruction that made
    /// it. So a mod can change what one place in the game gets, and leave the others alone.
    pub caller: unsafe extern "C" fn(call: *mut Call) -> u32,
}

/// When an event's callback is called.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Before the game does it. What the event says can be changed, and `cancel` keeps it from happening.
    Before = 0,
    /// When it is done, with what came of it. Not if it was cancelled.
    After = 1,
}

/// How every event begins.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Head {
    /// Of the whole event, in bytes.
    pub size: u32,
    /// Its `EventKind`.
    pub kind: u32,
    /// The `Phase`.
    pub phase: u32,
    /// Set to 1 in `Phase::Before` to keep it from happening. Those that would be asked after are not asked any more.
    pub cancel: u32,
}

/// `event` points to the structure of its kind.
pub type EventCallback = unsafe extern "C" fn(event: *mut Head, user: *mut c_void);

#[repr(C)]
pub struct Events {
    pub size: u32,
    /// Has `callback` called for each event of a kind (`EventKind`). Higher priorities are asked first. Only while the
    /// plugin is loaded. Gives 0 for a kind this version does not know.
    pub on: unsafe extern "C" fn(
        me: *mut Mod,
        kind: u32,
        phase: u32,
        priority: i32,
        callback: EventCallback,
        user: *mut c_void,
    ) -> i32,
}

/// The kinds of events. The name of each one's structure is in its comment.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EventKind {
    // The match, on the computer that hosts it.
    /// `ServerFrame`: the world moves one step.
    ServerFrame = 1,
    /// `MapStart`: a map is set up. Before: nothing is there yet. After: everything is.
    MapStart = 2,
    /// `MapEnd`: a map is taken down.
    MapEnd = 3,

    // Players, there too.
    /// `PlayerNote`: somebody joins. These three cannot be cancelled.
    PlayerConnect = 10,
    /// `PlayerNote`: they have loaded the map and are in the match.
    PlayerBegin = 11,
    /// `PlayerNote`: they leave.
    PlayerDisconnect = 12,
    /// `PlayerSpawn`
    PlayerSpawn = 13,
    /// `Damage`: a player is hurt.
    PlayerDamage = 14,
    /// `Damage`: a player is killed by it. This cannot be cancelled: lessen the damage in `PlayerDamage`.
    PlayerKilled = 15,
    /// `Damage`: something that is no player is hurt.
    EntityDamage = 16,
    /// `PlayerThink`: what a player's controls say arrives.
    PlayerThink = 17,
    /// `Chat`
    Chat = 18,
    /// `PlayerCommand`: a word a player's game sends, as in "kill" or "menuresponse ...".
    PlayerCommand = 19,

    // Moving. The host does it for everybody, and each player's own game ahead of that for its player: a mod that
    // changes how players move must run on both, and do the same on both.
    /// `Move`: the whole of one step.
    Move = 30,
    /// `MoveSpeed`: how fast a player may go in this step.
    MoveSpeed = 31,
    /// `Jump`
    Jump = 32,
    /// `Animation`: which animation the player's body shows.
    Animation = 33,

    // Fighting, on the host.
    /// `Fire`: a weapon goes off: a shot, a grenade or a rocket leaving. A blow is `Melee`.
    Fire = 40,
    /// `Bullet`: one bullet flies. After: where it went and what it hit.
    Bullet = 41,
    /// `Melee`: a blow lands or misses.
    Melee = 42,
    /// `Launch`: a grenade or a rocket starts to fly.
    Launch = 43,
    /// `Explosion`: everything near is hurt.
    Explosion = 44,

    // Scripts, on the host.
    /// `Notify`: a script is told that something happened. This cannot be cancelled.
    Notify = 50,

    // What this computer shows.
    /// `Frame`: one picture is made.
    Frame = 60,
    /// `View`: from where and how the player sees. Only after.
    View = 61,
    /// `ViewWeapon`: where the weapon in the player's hands is.
    ViewWeapon = 62,
    /// `Frame`: the moment to add things to the world's picture with `Scene`.
    SceneDraw = 63,
    /// `Frame`: everything flat that lies over the world. Draw with `Screen` after it, or cancel it and draw it all.
    HudDraw = 64,
    /// `HudPart`: one part of it. Some are asked about even when they have nothing to show.
    HudPart = 65,
    /// `EntityEvent`: something about an entity is shown or heard: a step, a landing, a shot, a hit.
    EntityEvent = 66,
    /// `Message`: a line of text appears for the player.
    Message = 67,
    /// `ServerCommand`: a word from the host arrives. Told only before.
    ServerCommand = 68,
    /// `Sound`
    Sound = 69,

    // Menus, keys, files.
    /// `Menu`: a menu opens.
    MenuOpen = 80,
    /// `Menu`: a menu closed. Told only after, at the game's next turn.
    MenuClose = 81,
    /// `Frame`: the menus are drawn. Draw with `Screen` after it.
    MenuDraw = 82,
    /// `Key`
    Key = 83,
    /// `FileRead`: the game reads a whole file at once: menus, settings, shaders, tables. After: its contents can be
    /// changed. Scripts, weapons, maps, models, sounds and pictures are read in pieces and are not told of; for those
    /// there is `Files::replace`.
    FileRead = 90,
}

/// Which game runs a step of moving.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The host's, for everybody.
    Server = 0,
    /// The player's own, ahead of the host's.
    Client = 1,
}

/// Where on the body something hit.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitLocation {
    None = 0,
    Helmet = 1,
    Head = 2,
    Neck = 3,
    TorsoUpper = 4,
    TorsoLower = 5,
    RightArmUpper = 6,
    LeftArmUpper = 7,
    RightArmLower = 8,
    LeftArmLower = 9,
    RightHand = 10,
    LeftHand = 11,
    RightLegUpper = 12,
    LeftLegUpper = 13,
    /// The knee and what is below it.
    RightLegLower = 14,
    /// The knee and what is below it.
    LeftLegLower = 15,
    RightFoot = 16,
    LeftFoot = 17,
    Gun = 18,
}

/// A step of the match.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ServerFrame {
    pub head: Head,
    /// The match's own clock, in milliseconds.
    pub time: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MapStart {
    pub head: Head,
    /// As in `mp_carentan`.
    pub map: *const c_char,
    /// As in `sd`.
    pub game_type: *const c_char,
    /// 1 if the same map begins again without being loaded.
    pub restart: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MapEnd {
    pub head: Head,
    pub restart: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PlayerNote {
    pub head: Head,
    pub player: Entity,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PlayerSpawn {
    pub head: Head,
    pub player: Entity,
    pub origin: Vec3,
    pub angles: Vec3,
}

/// Somebody or something is hurt.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Damage {
    pub head: Head,
    pub victim: Entity,
    /// Who did it, or `NOBODY`.
    pub attacker: Entity,
    /// What did it: the grenade itself, or the same as the attacker.
    pub inflictor: Entity,
    pub weapon: Weapon,
    /// How much. For a player this already counts where the hit was, and can be changed before.
    pub damage: i32,
    /// How much it was before that.
    pub base_damage: i32,
    /// What the place it hit counts, as in 1.5 for a head.
    pub location_scale: f32,
    /// `HitLocation`.
    pub hit_location: u32,
    /// The same as a word, as in `left_leg_lower`.
    pub hit_location_name: *const c_char,
    /// How, by its number, and as a word: `MOD_RIFLE_BULLET`.
    pub means: i32,
    pub means_name: *const c_char,
    pub flags: i32,
    /// Where it hit, if `has_point`.
    pub point: Vec3,
    pub has_point: i32,
    /// Which way it went, of length 1, if `has_direction`.
    pub direction: Vec3,
    pub has_direction: i32,
    /// The victim's health before, and after it in `Phase::After`. The game's scripts have the last word on it.
    pub health_before: i32,
    pub health_after: i32,
}

/// What a player's controls say for one step.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    /// The match's clock.
    pub time: i32,
    /// Bits of `Button`.
    pub buttons: u32,
    pub weapon: Weapon,
    /// Where they look, in degrees: down, left, over.
    pub angles: Vec3,
    /// From -127 to 127.
    pub forward: i32,
    pub right: i32,
    pub up: i32,
}

/// What a player holds down. `Mod1` and `Mod2` mean nothing to the game: they are for mods, and travel to the host with
/// the others.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Attack = 0x1,
    /// Aims down the sight.
    Aim = 0x2,
    Use = 0x4,
    Melee = 0x8,
    Reload = 0x10,
    Crouch = 0x20,
    Prone = 0x40,
    LeanLeft = 0x80,
    LeanRight = 0x100,
    Jump = 0x200,
    Mod1 = 0x10000,
    Mod2 = 0x20000,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PlayerThink {
    pub head: Head,
    pub player: Entity,
    /// Can be changed before.
    pub controls: Controls,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Chat {
    pub head: Head,
    pub player: Entity,
    /// 1 if only the player's own side reads it.
    pub team: i32,
    /// Can be pointed at another text before, which must stay until the event is over.
    pub text: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PlayerCommand {
    pub head: Head,
    pub player: Entity,
    /// The first word, and all of it.
    pub name: *const c_char,
    pub text: *const c_char,
}

/// How a player stands.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stance {
    Stand = 0,
    Crouch = 1,
    Prone = 2,
}

/// One step of a player's moving.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Move {
    pub head: Head,
    pub player: Entity,
    /// `Side`.
    pub side: u32,
    /// Where the game keeps this player's state now: for `Players::state_get_*`.
    pub state: u32,
    /// Can be changed before.
    pub controls: Controls,
    /// Before: as it is. After: what came of it. Both can be changed.
    pub origin: Vec3,
    pub velocity: Vec3,
}

/// How fast a player may go in this step.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MoveSpeed {
    pub head: Head,
    pub player: Entity,
    pub side: u32,
    pub state: u32,
    pub controls: Controls,
    /// `Stance`.
    pub stance: u32,
    /// How far the weapon is raised to the eye, from 0 to 1.
    pub aim: f32,
    pub on_ground: i32,
    /// 1. Change it before: 2 is twice as fast as the game would have it, whatever that is just now. `cancel` is 0.
    pub scale: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Jump {
    pub head: Head,
    pub player: Entity,
    pub side: u32,
    pub state: u32,
    /// Before: 0. The player asks to jump, which the game may still refuse. After: they do; this is how fast they go up,
    /// in units a second, and can be changed.
    pub speed: f32,
}

/// A part of the player's body is given an animation.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Animation {
    pub head: Head,
    pub player: Entity,
    pub side: u32,
    pub state: u32,
    /// 1 legs, 2 body, 3 both.
    pub part: u32,
    /// The animation's number (`Players::animation`). Can be changed before.
    pub animation: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Fire {
    pub head: Head,
    pub player: Entity,
    pub weapon: Weapon,
    /// Where the muzzle is and which way it points.
    pub muzzle: Vec3,
    pub direction: Vec3,
    /// How far the weapon is raised to the eye, from 0 to 1.
    pub aim: f32,
}

/// What a line through the world met.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Trace {
    /// How far it went: 1 is all of the way.
    pub fraction: f32,
    pub end: Vec3,
    /// Which way the surface faces.
    pub normal: Vec3,
    /// What the surface is and what is behind it, as bits of the game's own.
    pub surface_flags: u32,
    pub contents: u32,
    /// What was hit, or `NOBODY`. The map itself is `WORLD`.
    pub entity: Entity,
    /// `HitLocation`, if it was a player.
    pub hit_location: u32,
    /// It began inside something, or never left it.
    pub start_solid: i32,
    pub all_solid: i32,
}

/// One bullet. One that goes through something flies on as another one.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Bullet {
    pub head: Head,
    pub attacker: Entity,
    pub weapon: Weapon,
    /// From where to where it would go if nothing were in the way. Can be changed before.
    pub start: Vec3,
    pub end: Vec3,
    /// At the muzzle. Can be changed before.
    pub damage: i32,
    /// How many things it has gone through already.
    pub passed: i32,
    /// After: what it met.
    pub trace: Trace,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Melee {
    pub head: Head,
    pub player: Entity,
    pub weapon: Weapon,
    pub start: Vec3,
    pub direction: Vec3,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Launch {
    pub head: Head,
    /// Who threw or shot it.
    pub owner: Entity,
    pub weapon: Weapon,
    pub origin: Vec3,
    /// Units a second. Can be changed before.
    pub velocity: Vec3,
    /// After: the thing that flies.
    pub entity: Entity,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Explosion {
    pub head: Head,
    pub origin: Vec3,
    pub attacker: Entity,
    /// How much it hurts in the middle and at the edge, and how far that is. Can be changed before.
    pub inner_damage: f32,
    pub outer_damage: f32,
    pub radius: f32,
    pub means: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Notify {
    pub head: Head,
    /// Who it is about, or `NOBODY` if that is no entity.
    pub entity: Entity,
    pub name: *const c_char,
}

/// A picture is made.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub head: Head,
    /// The match's clock as the picture shows it, in milliseconds, and how long the last one was.
    pub time: i32,
    pub step: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub head: Head,
    /// The eye. All of it can be changed after.
    pub origin: Vec3,
    pub angles: Vec3,
    /// How wide and how high the view is, in degrees.
    pub fov_x: f32,
    pub fov_y: f32,
    /// Whose eyes these are.
    pub player: Entity,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ViewWeapon {
    pub head: Head,
    pub player: Entity,
    pub weapon: Weapon,
    /// Where the weapon is and which way it points. Can be changed before.
    pub origin: Vec3,
    pub angles: Vec3,
    /// How far it is raised to the eye, from 0 to 1.
    pub aim: f32,
}

/// The parts of what lies over the world.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Crosshair = 1,
    /// The names of players that are aimed at.
    Names = 2,
    /// What is drawn when a scope is before the eye.
    Scope = 3,
    /// Health, ammunition, the compass and the stance: the menu file `hud.menu`.
    Panel = 4,
    /// What the scripts have put there.
    ScriptElements = 5,
    /// The marks of a hit's direction.
    DamageMarks = 6,
    Scores = 7,
    /// The lines the players write to each other.
    Chat = 8,
    /// One of the pieces inside `Panel`, by its number in the menu file, from here on.
    Piece = 1000,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HudPart {
    pub head: Head,
    /// `Part`, or `Part::Piece` and the piece's `ownerdraw` number.
    pub part: u32,
    /// Where a piece is, on a screen of 640 by 480. All 0 for the others.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct EntityEvent {
    pub head: Head,
    pub entity: Entity,
    /// The game's number for what happened, and one more number about it.
    pub event: i32,
    pub about: i32,
}

/// Where a message appears.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessagePlace {
    /// Small lines, one below the other.
    Lines = 0,
    /// Large, in the middle.
    Bold = 1,
    /// Who killed whom.
    Kills = 2,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Message {
    pub head: Head,
    /// `MessagePlace`.
    pub place: u32,
    /// Can be pointed at another text before, but not for `Kills`: that is the names of the two, with a new line between
    /// them, and can only be cancelled.
    pub text: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ServerCommand {
    pub head: Head,
    pub text: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Sound {
    pub head: Head,
    /// The sound's name in the game's lists. Can be pointed at another one before.
    pub alias: *const c_char,
    /// What makes it.
    pub entity: Entity,
    pub origin: Vec3,
    pub has_origin: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Menu {
    pub head: Head,
    pub name: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub head: Head,
    /// The game's number for the key (docs/MODS.md), and whether it goes down.
    pub key: i32,
    pub down: i32,
}

/// The game reads a file.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FileRead {
    pub head: Head,
    /// As in `maps/mp/gametypes/sd.gsc`.
    pub path: *const c_char,
    /// After: what is in it, or null if there is no such file. Point it at other bytes to change that; they are copied
    /// when the event is over.
    pub data: *const u8,
    pub length: u32,
}

/// Something an entity is known by. The kind of value comes first: whole number, real number, vector or text.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityField {
    /// Whole number.
    Health = 1,
    /// Whole number: 1 if it can be hurt.
    CanBeHurt = 2,
    /// Vector.
    Origin = 3,
    /// Vector.
    Angles = 4,
    /// Vector: its smallest corner, from the origin.
    Mins = 5,
    /// Vector: its largest corner.
    Maxs = 6,
    /// Text.
    ClassName = 7,
    /// Text.
    TargetName = 8,
    /// Text: its model, as in `xmodel/crate_misc1`.
    Model = 9,
    /// Whole number: what it is made of, as bits, for traces.
    Contents = 10,
    /// Whole number: what stands behind it: the one that threw a grenade.
    Owner = 11,
    /// Whole number: the game's own for what kind of thing it is.
    Type = 12,
    /// Whole number: at which time of the match's clock it does something next.
    NextThink = 13,
    /// Whole number.
    SpawnFlags = 14,
    /// Text.
    Target = 15,
    /// Whole number: bits of its state everybody is told of.
    Flags = 16,
}

/// The things in the world, on the host.
#[repr(C)]
pub struct Entities {
    pub size: u32,
    /// One more than the highest number in use.
    pub count: unsafe extern "C" fn() -> i32,
    pub exists: unsafe extern "C" fn(entity: Entity) -> i32,
    /// Where the game keeps it, for `Memory`, or 0.
    pub address: unsafe extern "C" fn(entity: Entity) -> u32,
    /// Fields by `EntityField`.
    pub get_int: unsafe extern "C" fn(entity: Entity, field: u32, out: *mut i32) -> i32,
    pub set_int: unsafe extern "C" fn(entity: Entity, field: u32, value: i32) -> i32,
    pub get_vec3: unsafe extern "C" fn(entity: Entity, field: u32, out: *mut Vec3) -> i32,
    pub set_vec3: unsafe extern "C" fn(entity: Entity, field: u32, value: Vec3) -> i32,
    pub get_text: unsafe extern "C" fn(entity: Entity, field: u32, out: *mut c_char, size: u32) -> u32,
    pub set_text: unsafe extern "C" fn(entity: Entity, field: u32, value: *const c_char) -> i32,
    /// A new thing in the world, with no kind and no model yet. `NOBODY` if there is no room.
    pub spawn: unsafe extern "C" fn(origin: Vec3) -> Entity,
    /// Not for players.
    pub remove: unsafe extern "C" fn(entity: Entity) -> i32,
    /// Tells the world that its place or size changed.
    pub link: unsafe extern "C" fn(entity: Entity) -> i32,
    /// The next one after `from` whose class name is this, or `NOBODY`. Begin with `NOBODY`.
    pub find: unsafe extern "C" fn(from: Entity, class_name: *const c_char) -> Entity,
}

/// Something a player's state has, on the host and, for its own player, on each computer.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateField {
    /// Vector.
    Origin = 1,
    /// Vector: units a second.
    Velocity = 2,
    /// Vector: where they look, in degrees.
    ViewAngles = 3,
    /// Whole number.
    Health = 4,
    /// Whole number: the health a player begins with.
    MaxHealth = 5,
    /// Whole number: units a second when standing.
    Speed = 6,
    /// Whole number: how fast things fall.
    Gravity = 7,
    /// Whole number.
    Weapon = 8,
    /// Whole number: what the weapon is doing, by the game's own.
    WeaponState = 9,
    /// Whole number: for how many more milliseconds.
    WeaponTime = 10,
    /// Real number: how far the weapon is raised to the eye, from 0 to 1.
    Aim = 11,
    /// Real number: how high the eye is.
    ViewHeight = 12,
    /// Whole number: `Stance`.
    Stance = 13,
    /// Whole number: what they stand on, or -1.
    Ground = 14,
    /// Real number: how far they lean, from -1 to 1.
    Lean = 15,
    /// Whole number: the animation of the legs.
    LegsAnimation = 16,
    /// Whole number: the animation of the body.
    BodyAnimation = 17,
    /// Whole number: how they move: 0 as usual, others for the dead, for those who watch and so on.
    MoveType = 18,
    /// Whole number: bits of how they move.
    MoveFlags = 19,
    /// Whole number: bits everybody is told of.
    Flags = 20,
    /// Real number: how wide their shots spread now, from 0 to 255.
    Spread = 21,
    /// Whole number: whose state it is. When they watch somebody else, that one's.
    Player = 22,
    /// Vector: what the game adds to their controls' angles, in degrees.
    AddedAngles = 23,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ammo {
    /// In the weapon.
    pub clip: i32,
    /// Carried.
    pub reserve: i32,
}

#[repr(C)]
pub struct Players {
    pub size: u32,
    /// How many there can be.
    pub limit: unsafe extern "C" fn() -> i32,
    /// Whether this one is in the match, on the host.
    pub playing: unsafe extern "C" fn(player: Entity) -> i32,
    /// The player at this computer, or `NOBODY`.
    pub local: unsafe extern "C" fn() -> Entity,
    /// Whether this computer hosts the match.
    pub hosting: unsafe extern "C" fn() -> i32,
    pub name: unsafe extern "C" fn(player: Entity, out: *mut c_char, size: u32) -> u32,
    /// `allies`, `axis`, `spectator` or `none`.
    pub team: unsafe extern "C" fn(player: Entity, out: *mut c_char, size: u32) -> u32,
    pub score: unsafe extern "C" fn(player: Entity, score: *mut i32, deaths: *mut i32) -> i32,
    pub set_score: unsafe extern "C" fn(player: Entity, score: i32, deaths: i32) -> i32,
    /// Where the host keeps a player's state, or 0.
    pub state: unsafe extern "C" fn(player: Entity) -> u32,
    /// Where this computer keeps its own player's, as it is ahead of the host, or 0.
    pub local_state: unsafe extern "C" fn() -> u32,
    /// Fields of a state by `StateField`. `state` is what one of the two above gives, or an event.
    pub state_get_int: unsafe extern "C" fn(state: u32, field: u32, out: *mut i32) -> i32,
    pub state_set_int: unsafe extern "C" fn(state: u32, field: u32, value: i32) -> i32,
    pub state_get_float: unsafe extern "C" fn(state: u32, field: u32, out: *mut f32) -> i32,
    pub state_set_float: unsafe extern "C" fn(state: u32, field: u32, value: f32) -> i32,
    pub state_get_vec3: unsafe extern "C" fn(state: u32, field: u32, out: *mut Vec3) -> i32,
    pub state_set_vec3: unsafe extern "C" fn(state: u32, field: u32, value: Vec3) -> i32,
    pub controls: unsafe extern "C" fn(player: Entity, out: *mut Controls) -> i32,
    pub has_weapon: unsafe extern "C" fn(state: u32, weapon: Weapon) -> i32,
    pub ammo: unsafe extern "C" fn(state: u32, weapon: Weapon, out: *mut Ammo) -> i32,
    pub set_ammo: unsafe extern "C" fn(state: u32, weapon: Weapon, ammo: Ammo) -> i32,
    /// On the host: as the scripts' `giveWeapon`, `takeWeapon` and `switchToWeapon`.
    pub give_weapon: unsafe extern "C" fn(player: Entity, weapon: Weapon) -> i32,
    pub take_weapon: unsafe extern "C" fn(player: Entity, weapon: Weapon) -> i32,
    pub switch_weapon: unsafe extern "C" fn(player: Entity, weapon: Weapon) -> i32,
    /// On the host: puts them somewhere else.
    pub place: unsafe extern "C" fn(player: Entity, origin: Vec3, angles: Vec3) -> i32,
    /// On the host: shows them a line of text. `place` is a `MessagePlace`.
    pub tell: unsafe extern "C" fn(player: Entity, place: u32, text: *const c_char) -> i32,
    /// The number of a player animation by its name, as in `pb_stand_alert`, or -1.
    pub animation: unsafe extern "C" fn(name: *const c_char) -> i32,
    pub animation_name: unsafe extern "C" fn(animation: i32, out: *mut c_char, size: u32) -> u32,
}

/// Weapons, by their names and the words of their files (`weapons/mp/...`).
#[repr(C)]
pub struct Weapons {
    pub size: u32,
    /// The highest number.
    pub count: unsafe extern "C" fn() -> i32,
    /// By the name of its file, as in `m1garand_mp`, or 0.
    pub find: unsafe extern "C" fn(name: *const c_char) -> Weapon,
    pub name: unsafe extern "C" fn(weapon: Weapon, out: *mut c_char, size: u32) -> u32,
    /// A field of the weapon by its word in the file, as in `damage` or `moveSpeedScale`. Times are in seconds, as
    /// there. Words that mean one of a list are numbers here.
    pub get: unsafe extern "C" fn(weapon: Weapon, field: *const c_char, out: *mut f64) -> i32,
    /// Changes it for this match, for the host's part of the game and this computer's.
    pub set: unsafe extern "C" fn(weapon: Weapon, field: *const c_char, value: f64) -> i32,
    pub get_text: unsafe extern "C" fn(weapon: Weapon, field: *const c_char, out: *mut c_char, size: u32) -> u32,
    /// What the weapon's file itself says for a word, also one the game does not know.
    pub file_text: unsafe extern "C" fn(weapon: Weapon, word: *const c_char, out: *mut c_char, size: u32) -> u32,
}

/// Somebody is to be hurt.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Hurt {
    pub size: u32,
    pub victim: Entity,
    pub attacker: Entity,
    pub inflictor: Entity,
    pub weapon: Weapon,
    pub damage: i32,
    pub flags: i32,
    /// As in `MOD_RIFLE_BULLET`; null for `MOD_UNKNOWN`.
    pub means: *const c_char,
    pub hit_location: u32,
    pub point: Vec3,
    pub direction: Vec3,
}

/// What happens in the world, on the host.
#[repr(C)]
pub struct World {
    pub size: u32,
    /// The match's clock, in milliseconds.
    pub time: unsafe extern "C" fn() -> i32,
    /// The name of the map, as in `mp_carentan`.
    pub map: unsafe extern "C" fn(out: *mut c_char, size: u32) -> u32,
    /// Sends a line, or a box if `mins` and `maxs` are not null, through the world. `mask` says what stops it: 0 is
    /// what stops a bullet.
    pub trace: unsafe extern "C" fn(
        start: Vec3,
        end: Vec3,
        mins: *const Vec3,
        maxs: *const Vec3,
        skip: Entity,
        mask: u32,
        out: *mut Trace,
    ) -> i32,
    pub hurt: unsafe extern "C" fn(hurt: *const Hurt) -> i32,
    /// As the scripts' `radiusDamage`.
    pub explode: unsafe extern "C" fn(origin: Vec3, radius: f32, inner: f32, outer: f32, attacker: Entity) -> i32,
    /// Shoots a bullet as if `attacker` had, from any place.
    pub shoot: unsafe extern "C" fn(attacker: Entity, weapon: Weapon, start: Vec3, direction: Vec3, damage: i32) -> i32,
    /// Plays a sound everybody near can hear, from an entity or, with `NOBODY`, at a place.
    pub sound: unsafe extern "C" fn(alias: *const c_char, entity: Entity, origin: Vec3) -> i32,
    /// Shows an effect of the game's (`fx/...efx`). It must be known since the map was set up (`prepare_effect`).
    pub effect: unsafe extern "C" fn(name: *const c_char, origin: Vec3, direction: Vec3) -> i32,
    /// In `MapStart`: what will be needed later.
    pub prepare_effect: unsafe extern "C" fn(name: *const c_char) -> i32,
    pub prepare_model: unsafe extern "C" fn(name: *const c_char) -> i32,
    pub prepare_weapon: unsafe extern "C" fn(name: *const c_char) -> i32,
}

/// One call of a function the plugin gave to the scripts.
#[repr(C)]
pub struct ScriptCall {
    _private: [u8; 0],
}

pub type ScriptCallback = unsafe extern "C" fn(call: *mut ScriptCall, user: *mut c_void);

/// What kind of thing a script gave.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptType {
    Undefined = 0,
    Int = 1,
    Float = 2,
    Text = 3,
    Vector = 4,
    Entity = 5,
    /// Something else: an array, a function.
    Other = 6,
}

/// The game's scripts (`.gsc`), on the host.
#[repr(C)]
pub struct Scripts {
    pub size: u32,
    /// Gives the scripts a new function, or takes the place of one of the game's. Only while the plugin is loaded. The
    /// name is in small letters.
    pub add_function:
        unsafe extern "C" fn(me: *mut Mod, name: *const c_char, callback: ScriptCallback, user: *mut c_void) -> i32,
    /// The same for one that is called on an entity, as in `player sprint(true)`.
    pub add_method:
        unsafe extern "C" fn(me: *mut Mod, name: *const c_char, callback: ScriptCallback, user: *mut c_void) -> i32,
    /// The entity a method was called on.
    pub entity: unsafe extern "C" fn(call: *mut ScriptCall) -> Entity,
    pub count: unsafe extern "C" fn(call: *mut ScriptCall) -> u32,
    /// `ScriptType` of argument `n`, counted from 0.
    pub kind: unsafe extern "C" fn(call: *mut ScriptCall, n: u32) -> u32,
    /// These end the call with an error in the script if the argument is something else.
    pub get_int: unsafe extern "C" fn(call: *mut ScriptCall, n: u32) -> i32,
    pub get_float: unsafe extern "C" fn(call: *mut ScriptCall, n: u32) -> f32,
    pub get_text: unsafe extern "C" fn(call: *mut ScriptCall, n: u32, out: *mut c_char, size: u32) -> u32,
    pub get_vec3: unsafe extern "C" fn(call: *mut ScriptCall, n: u32) -> Vec3,
    pub get_entity: unsafe extern "C" fn(call: *mut ScriptCall, n: u32) -> Entity,
    /// What the script gets for its call: the last of these, or nothing.
    pub give_int: unsafe extern "C" fn(call: *mut ScriptCall, value: i32),
    pub give_float: unsafe extern "C" fn(call: *mut ScriptCall, value: f32),
    pub give_text: unsafe extern "C" fn(call: *mut ScriptCall, value: *const c_char),
    pub give_vec3: unsafe extern "C" fn(call: *mut ScriptCall, value: Vec3),
    pub give_entity: unsafe extern "C" fn(call: *mut ScriptCall, value: Entity),
    /// Stops the script with an error, when the callback returns.
    pub error: unsafe extern "C" fn(call: *mut ScriptCall, text: *const c_char),
    /// As the scripts' `notify`, for those that wait for it on an entity.
    pub notify: unsafe extern "C" fn(entity: Entity, name: *const c_char) -> i32,
}

/// How a text is set.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left = 0,
    Middle = 1,
    Right = 2,
}

/// Drawing flat things over the picture, in the events `HudDraw`, `HudPart` and `MenuDraw`. Places and sizes are on a
/// screen of 640 by 480, whatever the window is, with 0 at the left and the top.
#[repr(C)]
pub struct Screen {
    pub size: u32,
    /// The size of the game's picture in real points.
    pub points: unsafe extern "C" fn(width: *mut f32, height: *mut f32) -> i32,
    /// A picture of the game's or of a mod's files, as in `gfx/hud/hud@health_back.dds`, or a shader. 0 if there is no
    /// room for more. Ask for it once, not in every picture.
    pub picture: unsafe extern "C" fn(name: *const c_char) -> i32,
    /// A picture of the plugin's own, from four bytes (red, green, blue, solid) for each point, by rows from the top.
    /// Its sides must be powers of two up to 1024. The same name again is the first one.
    pub picture_from:
        unsafe extern "C" fn(me: *mut Mod, name: *const c_char, width: u32, height: u32, rgba: *const u8) -> i32,
    pub draw: unsafe extern "C" fn(picture: i32, x: f32, y: f32, width: f32, height: f32, color: Color),
    /// A part of a picture, from 0 to 1.
    pub draw_part: unsafe extern "C" fn(
        picture: i32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
        color: Color,
    ),
    /// Turned about its middle, in degrees.
    pub draw_turned:
        unsafe extern "C" fn(picture: i32, x: f32, y: f32, width: f32, height: f32, degrees: f32, color: Color),
    pub fill: unsafe extern "C" fn(x: f32, y: f32, width: f32, height: f32, color: Color),
    /// `y` is the line the letters stand on; `height` is that of a line of text, as in 12; `align` is an `Align`.
    pub text: unsafe extern "C" fn(text: *const c_char, x: f32, y: f32, height: f32, align: u32, color: Color),
    /// How wide a text will be.
    pub text_width: unsafe extern "C" fn(text: *const c_char, height: f32) -> f32,
    /// Where a place in the world is on this screen. 0 if it is behind the eye.
    pub from_world: unsafe extern "C" fn(place: Vec3, x: *mut f32, y: *mut f32) -> i32,
}

/// A corner of something drawn in the world.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Corner {
    pub place: Vec3,
    /// Of the picture, from 0 to 1.
    pub s: f32,
    pub t: f32,
    pub color: Color,
}

/// Adding to the picture of the world, in the event `SceneDraw`, for one picture at a time.
#[repr(C)]
pub struct Scene {
    pub size: u32,
    /// A model of the game's or of a mod's files, as in `xmodel/crate_misc1`. 0 if there is none.
    pub model: unsafe extern "C" fn(name: *const c_char) -> i32,
    pub draw_model: unsafe extern "C" fn(model: i32, origin: Vec3, angles: Vec3, scale: f32, color: Color) -> i32,
    /// Lights what is up to `radius` units from `origin`, in this picture only.
    pub light: unsafe extern "C" fn(origin: Vec3, radius: f32, color: Color) -> i32,
    /// A flat shape of up to 64 corners in order, with a picture or shader from `Screen::picture`.
    pub polygon: unsafe extern "C" fn(picture: i32, corners: *const Corner, count: u32) -> i32,
    /// On this computer alone: shows an effect of the game's.
    pub effect: unsafe extern "C" fn(name: *const c_char, origin: Vec3, direction: Vec3) -> i32,
    /// On this computer alone: plays a sound, at a place or, if `origin` is null, for the player.
    pub sound: unsafe extern "C" fn(alias: *const c_char, origin: *const Vec3) -> i32,
    /// Shakes the view for a while.
    pub shake: unsafe extern "C" fn(origin: Vec3, radius: f32, strength: f32, milliseconds: i32) -> i32,
}

/// The game's menus (`.menu` files). A mod brings its own as files; these open them.
#[repr(C)]
pub struct Menus {
    pub size: u32,
    pub open: unsafe extern "C" fn(name: *const c_char) -> i32,
    pub close: unsafe extern "C" fn(name: *const c_char) -> i32,
    pub close_all: unsafe extern "C" fn() -> i32,
    /// Whether any menu has the keys now.
    pub any: unsafe extern "C" fn() -> i32,
    /// Has a file of menus read together with the game's, as in `ui_mp/mymod.menu`. Only while the plugin is loaded.
    pub add_file: unsafe extern "C" fn(me: *mut Mod, path: *const c_char) -> i32,
}

pub type CommandCallback = unsafe extern "C" fn(text: *const c_char, user: *mut c_void);

/// The game's console: its commands and variables.
#[repr(C)]
pub struct Console {
    pub size: u32,
    /// Runs a command soon, as if it were typed.
    pub run: unsafe extern "C" fn(text: *const c_char),
    /// Gives the console a new command. `callback` gets the whole line. A name with `+` before it is called when its
    /// key goes down, and one with `-` when it goes up. Only while the plugin is loaded.
    pub add:
        unsafe extern "C" fn(me: *mut Mod, name: *const c_char, callback: CommandCallback, user: *mut c_void) -> i32,
    pub print: unsafe extern "C" fn(text: *const c_char),
    /// 0 and `out` left alone if there is no such variable.
    pub get_number: unsafe extern "C" fn(name: *const c_char, out: *mut f64) -> i32,
    pub get_text: unsafe extern "C" fn(name: *const c_char, out: *mut c_char, size: u32) -> u32,
    /// Makes the variable if there is none.
    pub set: unsafe extern "C" fn(name: *const c_char, value: *const c_char) -> i32,
    /// Holds a button of `Button` down for this computer's player, or lets go. The bits for mods too.
    pub hold: unsafe extern "C" fn(button: u32, down: i32),
}

/// Files as the game finds them: in archives, mods and folders.
#[repr(C)]
pub struct Files {
    pub size: u32,
    /// Copies a file's first bytes to `out`. Gives the length of the whole file, or -1. `out` may be null.
    pub read: unsafe extern "C" fn(path: *const c_char, out: *mut u8, size: u32) -> i64,
    /// Has the game find this at `path` instead of what is there, whatever kind of file it is. The bytes are copied.
    /// Only while the plugin is loaded. A length of 0 with null takes it back.
    pub replace: unsafe extern "C" fn(me: *mut Mod, path: *const c_char, data: *const u8, length: u32) -> i32,
}

pub type MessageCallback = unsafe extern "C" fn(from: Entity, data: *const u8, length: u32, user: *mut c_void);

/// Words between the plugin on the host and the same one on a player's computer. They arrive, in order, and each may
/// have up to 400 bytes. They are for things that change now and then, not in every step.
#[repr(C)]
pub struct Net {
    pub size: u32,
    /// Has `callback` called for each. `from` is the player on the host, and `NOBODY` on a player's computer. Only while
    /// the plugin is loaded.
    pub on: unsafe extern "C" fn(me: *mut Mod, callback: MessageCallback, user: *mut c_void) -> i32,
    /// From the host to one player, or with `NOBODY` to all of them.
    pub to_player: unsafe extern "C" fn(me: *mut Mod, player: Entity, data: *const u8, length: u32) -> i32,
    pub to_host: unsafe extern "C" fn(me: *mut Mod, data: *const u8, length: u32) -> i32,
}

/// A place on the network: an IPv4 address and a port. Those a provider makes up for the game are ones too.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Address {
    /// In the order they are written: 127, 0, 0, 1.
    pub ip: [u8; 4],
    pub port: u16,
}

/// In `RoomInfo::flags`: nobody more may enter; there is no place; it is not to be found. The game has flags of its
/// own beside these.
pub const ROOM_CLOSED: u32 = 0x4000_0000;
pub const ROOM_FULL: u32 = 0x2000_0000;
pub const ROOM_HIDDEN: u32 = 0x1000_0000;

/// A room as those outside it see it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RoomInfo {
    /// Made up by the one who keeps it, and the same for as long as it is there.
    pub id: u64,
    /// The name of whoever keeps it.
    pub owner: *const c_char,
    pub players: u32,
    pub max: u32,
    pub flags: u32,
    /// The rest of what the game wrote about it for those outside, in the game's own form: for a provider to carry as
    /// it is.
    pub rest: *const u8,
    pub rest_length: u32,
}

/// A room a search found, and where its keeper is for the game: an address the provider made up.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FoundRoom {
    pub room: RoomInfo,
    pub at: Address,
}

/// What a provider does with a datagram that came (`Provider::inbound`).
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inbound {
    /// The game reads it as it is.
    Pass = 0,
    /// The provider keeps it: the game never sees it.
    Taken = 1,
    /// The game reads the datagram the provider wrote in its place.
    Give = 2,
}

/// Another network for the game's rooms than the local one, as a plugin brings it (`Rooms::provide`): playing online,
/// for example. The game's rooms, members and lines stay the game's. A provider finds rooms, hears of the room this
/// computer keeps, says who may come into it, and carries every datagram both ways. It may change them on the way (to
/// encrypt them) and send them by another path. It tells players apart by addresses it makes up, and those are all the
/// game ever sees of them.
///
/// The game calls these functions on the network's thread and on its main thread, with `user`. They must be quick, and
/// they may use only the functions of `Rooms` that any thread may use.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Provider {
    pub size: u32,
    pub user: *mut c_void,
    /// The game's socket is ready, at `port`: `Rooms::send` works from now on. First of all, and once.
    pub start: unsafe extern "C" fn(user: *mut c_void, port: u32),
    /// A datagram came to the game's socket. To have the game read another one in its place, the provider writes it to
    /// `out`, which has room for `out_size` bytes, puts its length in `out_length` and where it is from in `from`, and
    /// gives `Inbound::Give`.
    pub inbound: unsafe extern "C" fn(
        user: *mut c_void,
        data: *const u8,
        length: u32,
        from: *mut Address,
        out: *mut u8,
        out_size: u32,
        out_length: *mut u32,
    ) -> u32,
    /// The game sends a datagram. 1: the provider sent it, its own way. 0: the game sends it as it is.
    pub outbound: unsafe extern "C" fn(user: *mut c_void, data: *const u8, length: u32, to: Address) -> i32,
    /// Every few milliseconds, on the network's thread.
    pub tick: unsafe extern "C" fn(user: *mut c_void),
    /// The game looks for rooms. The provider answers with `Rooms::found` and the same `request`, when it can. 0: the
    /// local network is searched instead.
    pub search: unsafe extern "C" fn(user: *mut c_void, request: u32) -> i32,
    /// The room this computer keeps, each time what others see of it changes; null when it keeps none any more.
    pub keeping: unsafe extern "C" fn(user: *mut c_void, room: *const RoomInfo),
    /// Whether the one at `from` may come into this computer's room by the name `name`: 1 or 0.
    pub admit: unsafe extern "C" fn(user: *mut c_void, from: Address, name: *const c_char) -> i32,
    /// The line to the one at `from` ended: a guest of this computer's, or the one whose room it was in. What the game
    /// still sends them, a goodbye, is to go out. `kicked` is 1 if this computer put them out.
    pub gone: unsafe extern "C" fn(user: *mut c_void, from: Address, kicked: i32),
    /// Milliseconds to wait for the answer to a join, as finding a path can take a while. 0: as on the local network.
    pub patience: u32,
    /// The player asks to invite friends into the room they are in; on the console, a screen of its own. 1: the
    /// provider shows one of its own (a menu, for example). 0: the game is told nobody can be invited.
    pub invite: unsafe extern "C" fn(user: *mut c_void) -> i32,
    /// The player's friends: their names, each ending with a 0, one after another in `out`, which has room for `size`
    /// bytes. Gives how many; -1 when there is no list of friends, as on a console that is signed out.
    pub friends: unsafe extern "C" fn(user: *mut c_void, out: *mut c_char, size: u32) -> i32,
    /// A request of the game's for its leaderboards. Gives a ticket for `scored`, or 0 when the provider keeps none
    /// (the game is then told the player is signed out).
    pub score: unsafe extern "C" fn(user: *mut c_void, ask: *const ScoreAsk) -> u32,
    /// The answer for a ticket of `score`, once there is one: 1, with `answer` filled in and at most `room` rows
    /// written to `rows`. 0 while there is none yet. Each answer is given once.
    pub scored: unsafe extern "C" fn(
        user: *mut c_void,
        ticket: u32,
        answer: *mut ScoreAnswer,
        rows: *mut ScoreRow,
        room: u32,
    ) -> i32,
}

/// `ScoreAsk::kind`: the player's score, to keep.
pub const SCORE_RECORD: u32 = 0;
/// `ScoreAsk::kind`: rows from a place on.
pub const SCORE_RANGE: u32 = 1;
/// `ScoreAsk::kind`: the rows of some players.
pub const SCORE_PLAYERS: u32 = 2;

/// A request for the game's leaderboards (`Provider::score`). On Friends of Duty's own there is one board, 0: the
/// score is the kills of a whole career, and the first 4 bytes of what is kept beside it, highest first, its deaths.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ScoreAsk {
    /// `SCORE_RECORD`, `SCORE_RANGE` or `SCORE_PLAYERS`.
    pub kind: u32,
    pub board: u32,
    /// To record: the score, and what the game keeps beside it (at most 64 bytes).
    pub score: i64,
    pub info: *const u8,
    pub info_length: u32,
    /// A range: from which place (1 is the best), and how many rows. The rows of players: how many names.
    pub first: u32,
    pub count: u32,
    /// The rows of players: `count` names, each ending with a 0.
    pub names: *const *const c_char,
}

/// A row of a leaderboard.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ScoreRow {
    /// 0 for a player that was asked for and has no score: nothing else of the row is read.
    pub has: u32,
    /// Its place in the list, one after another, and its rank, which equal scores share.
    pub place: u32,
    pub rank: u32,
    pub info_length: u32,
    pub score: i64,
    /// When it was recorded, in milliseconds since 1970.
    pub at: u64,
    /// The player's name, ending with a 0.
    pub name: [u8; 48],
    /// What the game keeps beside the score.
    pub info: [u8; 64],
}

/// `ScoreAnswer::kind`: the score is kept, and `number` is the player's rank.
pub const SCORE_RECORDED: u32 = 0;
/// `ScoreAnswer::kind`: `rows` rows, and `number` is how many players the board has. For `SCORE_PLAYERS`, one row
/// for each name asked for, in that order.
pub const SCORE_ROWS: u32 = 1;
/// `ScoreAnswer::kind`: it could not be had (the leaderboards cannot be reached, or the player is not signed in).
pub const SCORE_FAILED: u32 = 2;

/// The answer to a `ScoreAsk` (`Provider::scored`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ScoreAnswer {
    pub kind: u32,
    pub number: u32,
    pub rows: u32,
}

/// How players find each other and reach each other.
#[repr(C)]
pub struct Rooms {
    pub size: u32,
    /// Has `provider` find rooms and carry the game's datagrams, instead of the local network. The table is copied, and
    /// the provider's functions are called for as long as the program runs. Only one plugin may, and only while it is
    /// loaded.
    pub provide: unsafe extern "C" fn(me: *mut Mod, provider: *const Provider) -> i32,
    /// The name others see for this computer's player: 3 to 16 letters, digits, `-` and `_`. Only while the plugin is
    /// loaded.
    pub set_name: unsafe extern "C" fn(me: *mut Mod, name: *const c_char) -> i32,
    /// Sends a datagram from the game's socket as it is, once `Provider::start` was called. Any thread.
    pub send: unsafe extern "C" fn(data: *const u8, length: u32, to: Address) -> i32,
    /// Answers `Provider::search`. Any thread.
    pub found: unsafe extern "C" fn(request: u32, rooms: *const FoundRoom, count: u32) -> i32,
    /// The keeper of the room the game wants into, at `at`, cannot be reached: the join ends now instead of when the
    /// game stops waiting. `refused` is 1 if the keeper would not have this player. Any thread.
    pub unreachable: unsafe extern "C" fn(at: Address, refused: i32) -> i32,
    /// Answers `Provider::search` with the one room the player chose, as when they took an invitation to it: the game
    /// is shown it whatever the search asked for. Any thread.
    pub chosen: unsafe extern "C" fn(request: u32, room: *const FoundRoom) -> i32,
}
