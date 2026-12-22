//! Mods for Friends of Duty, in Rust.
//!
//! A mod is a library with one function, which the game calls when it has found the mod and before anything of the game
//! has run:
//!
//! ```ignore
//! use fod_plugin::{Game, events};
//!
//! fn load(game: Game) -> Result<(), String> {
//!     game.after(events::PLAYER_DAMAGE, move |hit| {
//!         game.log(&format!("player {} lost {} at {:?}", hit.victim, hit.damage, hit.point));
//!     });
//!     Ok(())
//! }
//! fod_plugin::plugin!(load);
//! ```
//!
//! [`abi`] is what lies beneath, and what mods in other languages use (`include/fod_plugin.h`).

pub mod abi;
pub mod rooms;

pub use abi::{
    Align, Ammo, Button, Color, Controls, Corner, Entity, EntityField, EventKind, HitLocation, Hurt, Level,
    MessagePlace, NOBODY, Part, Phase, ScriptType, Side, Stance, StateField, Trace, Value, Vec3, WORLD, Weapon,
};
use std::ffi::{CStr, CString, c_char, c_void};
use std::marker::PhantomData;

/// Makes the function the game looks for. `$load` is a `fn(Game) -> Result<(), String>`.
#[macro_export]
macro_rules! plugin {
    ($load:path) => {
        /// # Safety
        /// Only the game calls this, with its own table.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn fod_plugin_load(api: *const $crate::abi::Api, me: *mut $crate::abi::Mod) -> i32 {
            // SAFETY: the game's promise.
            unsafe { $crate::start(api, me, $load) }
        }
    };
}

/// # Safety
/// `api` and `me` are what the game gave, and stay for as long as the program runs.
pub unsafe fn start(api: *const abi::Api, me: *mut abi::Mod, load: fn(Game) -> Result<(), String>) -> i32 {
    // SAFETY: the caller's promise. The first two numbers are there in every version.
    let api = unsafe { &*api };
    let game = Game { api, me };
    let result = if api.abi != abi::ABI {
        Err(format!("it was made for version {} of the plugin ABI, and the game has version {}", abi::ABI, api.abi))
    } else {
        std::panic::catch_unwind(|| load(game)).unwrap_or_else(|_| Err("it failed while it was loaded".into()))
    };
    match result {
        Ok(()) => 1,
        Err(e) => {
            // SAFETY: a table of the game's.
            unsafe { ((*api.core).fail)(me, c(&e).as_ptr()) };
            0
        }
    }
}

/// The game, as a mod sees it. It can be copied into every callback. It belongs to the game's main thread.
#[derive(Clone, Copy)]
pub struct Game {
    api: &'static abi::Api,
    me: *mut abi::Mod,
}

// SAFETY: only so that `load` can be watched for a panic; nothing is left half done in it.
impl std::panic::UnwindSafe for Game {}

fn c(text: &str) -> CString {
    // A zero byte would end it anyway.
    CString::new(text.split('\0').next().unwrap_or_default()).unwrap_or_default()
}

/// A text the game handed over in an event, or an empty one.
///
/// # Safety
/// `at` is null or a text of the game's, and what comes out is not kept beyond the callback.
pub unsafe fn text<'a>(at: *const c_char) -> std::borrow::Cow<'a, str> {
    if at.is_null() {
        return "".into();
    }
    // SAFETY: the caller's promise.
    unsafe { CStr::from_ptr(at) }.to_string_lossy()
}

/// Gets a text from a function that writes it.
fn get_text(from: impl Fn(*mut c_char, u32) -> u32) -> String {
    let mut room = vec![0u8; 256];
    let whole = from(room.as_mut_ptr().cast(), room.len() as u32) as usize;
    if whole >= room.len() {
        room.resize(whole + 1, 0);
        from(room.as_mut_ptr().cast(), room.len() as u32);
    }
    let end = room.iter().position(|&b| b == 0).unwrap_or(room.len());
    room.truncate(end);
    String::from_utf8_lossy(&room).into_owned()
}

fn get<T: Default>(from: impl Fn(*mut T) -> i32) -> Option<T> {
    let mut out = T::default();
    (from(&mut out) != 0).then_some(out)
}

/// A kind of event and what it tells.
pub struct Kind<T> {
    pub number: EventKind,
    tells: PhantomData<fn(&mut T)>,
}

impl<T> Clone for Kind<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Kind<T> {}

/// Every kind of event.
pub mod events {
    use super::Kind;
    use super::abi::*;

    macro_rules! kinds {
        ($($name:ident: $kind:ident => $tells:ty),* $(,)?) => {
            $(pub const $name: Kind<$tells> =
                Kind { number: EventKind::$kind, tells: std::marker::PhantomData };)*
            /// All of them, by number, with the size of what each tells.
            pub const ALL: &[(EventKind, usize)] = &[$((EventKind::$kind, size_of::<$tells>())),*];
        };
    }
    kinds! {
        SERVER_FRAME: ServerFrame => ServerFrame,
        MAP_START: MapStart => MapStart,
        MAP_END: MapEnd => MapEnd,
        PLAYER_CONNECT: PlayerConnect => PlayerNote,
        PLAYER_BEGIN: PlayerBegin => PlayerNote,
        PLAYER_DISCONNECT: PlayerDisconnect => PlayerNote,
        PLAYER_SPAWN: PlayerSpawn => PlayerSpawn,
        PLAYER_DAMAGE: PlayerDamage => Damage,
        PLAYER_KILLED: PlayerKilled => Damage,
        ENTITY_DAMAGE: EntityDamage => Damage,
        PLAYER_THINK: PlayerThink => PlayerThink,
        CHAT: Chat => Chat,
        PLAYER_COMMAND: PlayerCommand => PlayerCommand,
        MOVE: Move => Move,
        MOVE_SPEED: MoveSpeed => MoveSpeed,
        JUMP: Jump => Jump,
        ANIMATION: Animation => Animation,
        FIRE: Fire => Fire,
        BULLET: Bullet => Bullet,
        MELEE: Melee => Melee,
        LAUNCH: Launch => Launch,
        EXPLOSION: Explosion => Explosion,
        NOTIFY: Notify => Notify,
        FRAME: Frame => Frame,
        VIEW: View => View,
        VIEW_WEAPON: ViewWeapon => ViewWeapon,
        SCENE_DRAW: SceneDraw => Frame,
        HUD_DRAW: HudDraw => Frame,
        HUD_PART: HudPart => HudPart,
        ENTITY_EVENT: EntityEvent => EntityEvent,
        MESSAGE: Message => Message,
        SERVER_COMMAND: ServerCommand => ServerCommand,
        SOUND: Sound => Sound,
        MENU_OPEN: MenuOpen => Menu,
        MENU_CLOSE: MenuClose => Menu,
        MENU_DRAW: MenuDraw => Frame,
        KEY: Key => Key,
        FILE_READ: FileRead => FileRead,
    }
}

/// Each table of the game, by name: `game.core()` and so on.
macro_rules! tables {
    ($($name:ident: $table:ident),* $(,)?) => {
        impl Game {
            $(
                #[doc = concat!("The table `", stringify!($table), "` itself, for what has no way of its own here.")]
                pub fn $name(&self) -> &'static abi::$table {
                    // SAFETY: the game's tables stay for as long as the program runs.
                    unsafe { &*self.api.$name }
                }
            )*
        }
    };
}
tables! {
    core: Core, memory: Memory, hooks: Hooks, events: Events, entities: Entities, players: Players, weapons: Weapons,
    world: World, scripts: Scripts, screen: Screen, scene: Scene, menus: Menus, console: Console, files: Files,
    net: Net,
}

// SAFETY, for every block below: the functions are the game's own, on its main thread, with texts and places that live
// until they return. Callbacks and what they own are given to the game for good.
#[allow(clippy::undocumented_unsafe_blocks)]
impl Game {
    // The plugin itself.

    pub fn log(&self, text: &str) {
        self.log_as(Level::Info, text);
    }

    pub fn log_as(&self, level: Level, text: &str) {
        unsafe { (self.core().log)(self.me, level as u32, c(text).as_ptr()) }
    }

    /// The folder the mod is in.
    pub fn folder(&self) -> std::path::PathBuf {
        get_text(|out, size| unsafe { (self.core().folder)(self.me, out, size) }).into()
    }

    /// A folder of the mod's own to write to.
    pub fn data_folder(&self) -> std::path::PathBuf {
        get_text(|out, size| unsafe { (self.core().data_folder)(self.me, out, size) }).into()
    }

    /// The player's choice for an option of `mod.json` that is a number. 0 if there is no such option.
    pub fn number(&self, option: &str) -> f64 {
        get(|out| unsafe { (self.core().option_number)(self.me, c(option).as_ptr(), out) }).unwrap_or_default()
    }

    /// The same for one that is on or off.
    pub fn switch(&self, option: &str) -> bool {
        self.number(option) != 0.0
    }

    pub fn choice(&self, option: &str) -> String {
        let option = c(option);
        get_text(|out, size| unsafe { (self.core().option_text)(self.me, option.as_ptr(), out, size) })
    }

    /// Milliseconds since the program started.
    pub fn clock(&self) -> f64 {
        unsafe { (self.core().clock)() }
    }

    pub fn has_mod(&self, id: &str) -> bool {
        unsafe { (self.core().has_mod)(c(id).as_ptr()) != 0 }
    }

    /// Does `work` in the game's next turn.
    pub fn later(&self, work: impl FnOnce() + 'static) {
        unsafe extern "C" fn run<F: FnOnce()>(user: *mut c_void) {
            unsafe { Box::from_raw(user.cast::<F>())() }
        }
        fn of<F: FnOnce()>(_: &F) -> unsafe extern "C" fn(*mut c_void) {
            run::<F>
        }
        let run = of(&work);
        unsafe { (self.core().later)(self.me, run, Box::into_raw(Box::new(work)).cast()) }
    }

    // Events and hooks. Only while the plugin is loaded.

    /// Has `work` called before the game does something. It may change what the event says, or cancel it.
    pub fn before<T: 'static>(&self, kind: Kind<T>, work: impl Fn(&mut T) + 'static) {
        self.on(kind, Phase::Before, 0, work);
    }

    /// Has `work` called when it is done.
    pub fn after<T: 'static>(&self, kind: Kind<T>, work: impl Fn(&mut T) + 'static) {
        self.on(kind, Phase::After, 0, work);
    }

    pub fn on<T: 'static>(&self, kind: Kind<T>, phase: Phase, priority: i32, work: impl Fn(&mut T) + 'static) {
        unsafe extern "C" fn run<T, F: Fn(&mut T)>(event: *mut abi::Head, user: *mut c_void) {
            unsafe { (*user.cast::<F>())(&mut *event.cast::<T>()) }
        }
        fn of<T, F: Fn(&mut T)>(_: &F) -> abi::EventCallback {
            run::<T, F>
        }
        let (run, user) = (of(&work), Box::into_raw(Box::new(work)).cast());
        let known = unsafe { (self.events().on)(self.me, kind.number as u32, phase as u32, priority, run, user) };
        if known == 0 {
            self.log_as(Level::Warning, &format!("the game does not tell of {:?}", kind.number));
        }
    }

    /// Has `work` called instead of a function of the game's.
    pub fn hook(&self, function: u32, priority: i32, work: impl Fn(&Hooked) + 'static) -> bool {
        unsafe extern "C" fn run<F: Fn(&Hooked)>(call: *mut abi::Call, user: *mut c_void) {
            // The game's table is the same for all; it is behind the callback itself.
            let (game, work) = unsafe { &*user.cast::<(Game, F)>() };
            work(&Hooked { game: *game, call });
        }
        fn of<F: Fn(&Hooked)>(_: &F) -> abi::HookCallback {
            run::<F>
        }
        let run = of(&work);
        let user = Box::into_raw(Box::new((*self, work))).cast();
        unsafe { (self.hooks().add)(self.me, function, priority, run, user) != 0 }
    }

    // Memory and functions of the game.

    /// The address of something the game's authors named, or 0.
    pub fn address(&self, name: &str) -> u32 {
        unsafe { (self.memory().address)(c(name).as_ptr()) }
    }

    pub fn u8_at(&self, at: u32) -> u8 {
        unsafe { (self.memory().get_u8)(at) }
    }
    pub fn u16_at(&self, at: u32) -> u16 {
        unsafe { (self.memory().get_u16)(at) }
    }
    pub fn u32_at(&self, at: u32) -> u32 {
        unsafe { (self.memory().get_u32)(at) }
    }
    pub fn i32_at(&self, at: u32) -> i32 {
        self.u32_at(at) as i32
    }
    pub fn f32_at(&self, at: u32) -> f32 {
        unsafe { (self.memory().get_f32)(at) }
    }
    pub fn text_at(&self, at: u32) -> String {
        get_text(|out, size| unsafe { (self.memory().get_text)(at, out, size) })
    }
    pub fn set_u8(&self, at: u32, value: u8) {
        unsafe { (self.memory().set_u8)(at, value) }
    }
    pub fn set_u32(&self, at: u32, value: u32) {
        unsafe { (self.memory().set_u32)(at, value) }
    }
    pub fn set_f32(&self, at: u32, value: f32) {
        unsafe { (self.memory().set_f32)(at, value) }
    }
    /// Room of the mod's own in the game's memory, for good.
    pub fn room(&self, size: u32) -> u32 {
        unsafe { (self.memory().room)(size) }
    }

    /// Calls a function of the game. The answer is in `whole`, or in `real` if the function gives such a number.
    pub fn call(&self, function: u32, with: &[Value]) -> Option<Value> {
        get(|out| unsafe { (self.memory().call)(function, with.as_ptr(), with.len() as u32, out) })
    }

    // Things in the world, on the host.

    /// The numbers of everything there is.
    pub fn all_entities(&self) -> impl Iterator<Item = Entity> + use<> {
        let game = *self;
        let count = unsafe { (self.entities().count)() };
        (0..count).filter(move |&e| game.exists(e))
    }
    pub fn exists(&self, entity: Entity) -> bool {
        unsafe { (self.entities().exists)(entity) != 0 }
    }
    pub fn entity_int(&self, entity: Entity, field: EntityField) -> Option<i32> {
        get(|out| unsafe { (self.entities().get_int)(entity, field as u32, out) })
    }
    pub fn set_entity_int(&self, entity: Entity, field: EntityField, value: i32) -> bool {
        unsafe { (self.entities().set_int)(entity, field as u32, value) != 0 }
    }
    pub fn entity_vec3(&self, entity: Entity, field: EntityField) -> Option<Vec3> {
        get(|out| unsafe { (self.entities().get_vec3)(entity, field as u32, out) })
    }
    pub fn set_entity_vec3(&self, entity: Entity, field: EntityField, value: Vec3) -> bool {
        unsafe { (self.entities().set_vec3)(entity, field as u32, value) != 0 }
    }
    pub fn entity_text(&self, entity: Entity, field: EntityField) -> String {
        get_text(|out, size| unsafe { (self.entities().get_text)(entity, field as u32, out, size) })
    }
    pub fn set_entity_text(&self, entity: Entity, field: EntityField, value: &str) -> bool {
        unsafe { (self.entities().set_text)(entity, field as u32, c(value).as_ptr()) != 0 }
    }
    pub fn spawn(&self, origin: Vec3) -> Option<Entity> {
        Some(unsafe { (self.entities().spawn)(origin) }).filter(|&e| e != NOBODY)
    }
    pub fn remove(&self, entity: Entity) -> bool {
        unsafe { (self.entities().remove)(entity) != 0 }
    }
    pub fn link(&self, entity: Entity) -> bool {
        unsafe { (self.entities().link)(entity) != 0 }
    }

    // Players.

    /// Everybody in the match, on the host.
    pub fn all_players(&self) -> impl Iterator<Item = Entity> + use<> {
        let game = *self;
        let limit = unsafe { (self.players().limit)() };
        (0..limit).filter(move |&p| unsafe { (game.players().playing)(p) != 0 })
    }
    /// The player at this computer.
    pub fn local_player(&self) -> Option<Entity> {
        Some(unsafe { (self.players().local)() }).filter(|&p| p != NOBODY)
    }
    pub fn hosting(&self) -> bool {
        unsafe { (self.players().hosting)() != 0 }
    }
    pub fn player_name(&self, player: Entity) -> String {
        get_text(|out, size| unsafe { (self.players().name)(player, out, size) })
    }
    pub fn team(&self, player: Entity) -> String {
        get_text(|out, size| unsafe { (self.players().team)(player, out, size) })
    }
    /// Score and deaths.
    pub fn score(&self, player: Entity) -> Option<(i32, i32)> {
        let (mut score, mut deaths) = (0, 0);
        let known = unsafe { (self.players().score)(player, &mut score, &mut deaths) != 0 };
        known.then_some((score, deaths))
    }
    /// A player's state on the host.
    pub fn state(&self, player: Entity) -> Option<State> {
        State::at(*self, unsafe { (self.players().state)(player) })
    }
    /// The state of the player at this computer, ahead of the host.
    pub fn local_state(&self) -> Option<State> {
        State::at(*self, unsafe { (self.players().local_state)() })
    }
    /// The state an event is about.
    pub fn state_at(&self, address: u32) -> Option<State> {
        State::at(*self, address)
    }
    pub fn controls(&self, player: Entity) -> Option<Controls> {
        get(|out| unsafe { (self.players().controls)(player, out) })
    }
    pub fn give_weapon(&self, player: Entity, weapon: Weapon) -> bool {
        unsafe { (self.players().give_weapon)(player, weapon) != 0 }
    }
    pub fn take_weapon(&self, player: Entity, weapon: Weapon) -> bool {
        unsafe { (self.players().take_weapon)(player, weapon) != 0 }
    }
    pub fn switch_weapon(&self, player: Entity, weapon: Weapon) -> bool {
        unsafe { (self.players().switch_weapon)(player, weapon) != 0 }
    }
    pub fn place(&self, player: Entity, origin: Vec3, angles: Vec3) -> bool {
        unsafe { (self.players().place)(player, origin, angles) != 0 }
    }
    pub fn tell(&self, player: Entity, place: MessagePlace, text: &str) -> bool {
        unsafe { (self.players().tell)(player, place as u32, c(text).as_ptr()) != 0 }
    }
    pub fn animation(&self, name: &str) -> Option<i32> {
        Some(unsafe { (self.players().animation)(c(name).as_ptr()) }).filter(|&a| a >= 0)
    }
    pub fn animation_name(&self, animation: i32) -> String {
        get_text(|out, size| unsafe { (self.players().animation_name)(animation, out, size) })
    }

    // Weapons.

    pub fn weapon_count(&self) -> i32 {
        unsafe { (self.weapons().count)() }
    }
    pub fn weapon(&self, name: &str) -> Option<Weapon> {
        Some(unsafe { (self.weapons().find)(c(name).as_ptr()) }).filter(|&w| w != 0)
    }
    pub fn weapon_name(&self, weapon: Weapon) -> String {
        get_text(|out, size| unsafe { (self.weapons().name)(weapon, out, size) })
    }
    pub fn weapon_number(&self, weapon: Weapon, field: &str) -> Option<f64> {
        get(|out| unsafe { (self.weapons().get)(weapon, c(field).as_ptr(), out) })
    }
    pub fn set_weapon_number(&self, weapon: Weapon, field: &str, value: f64) -> bool {
        unsafe { (self.weapons().set)(weapon, c(field).as_ptr(), value) != 0 }
    }
    pub fn weapon_text(&self, weapon: Weapon, field: &str) -> String {
        let field = c(field);
        get_text(|out, size| unsafe { (self.weapons().get_text)(weapon, field.as_ptr(), out, size) })
    }
    /// What the weapon's file says for a word, also one the game does not know.
    pub fn weapon_file(&self, weapon: Weapon, word: &str) -> String {
        let word = c(word);
        get_text(|out, size| unsafe { (self.weapons().file_text)(weapon, word.as_ptr(), out, size) })
    }

    // What happens in the world, on the host.

    /// The match's clock, in milliseconds.
    pub fn time(&self) -> i32 {
        unsafe { (self.world().time)() }
    }
    pub fn map(&self) -> String {
        get_text(|out, size| unsafe { (self.world().map)(out, size) })
    }
    /// What a bullet from `start` to `end` would meet.
    pub fn trace(&self, start: Vec3, end: Vec3, skip: Entity) -> Option<Trace> {
        let none = std::ptr::null();
        get(|out| unsafe { (self.world().trace)(start, end, none, none, skip, 0, out) })
    }
    /// What a box would meet, or whatever `mask` says.
    pub fn trace_box(&self, start: Vec3, end: Vec3, size: (Vec3, Vec3), skip: Entity, mask: u32) -> Option<Trace> {
        get(|out| unsafe { (self.world().trace)(start, end, &size.0, &size.1, skip, mask, out) })
    }
    pub fn hurt(&self, hurt: &Hurt) -> bool {
        unsafe { (self.world().hurt)(hurt) != 0 }
    }
    pub fn explode(&self, origin: Vec3, radius: f32, inner: f32, outer: f32, attacker: Entity) -> bool {
        unsafe { (self.world().explode)(origin, radius, inner, outer, attacker) != 0 }
    }
    pub fn shoot(&self, attacker: Entity, weapon: Weapon, start: Vec3, direction: Vec3, damage: i32) -> bool {
        unsafe { (self.world().shoot)(attacker, weapon, start, direction, damage) != 0 }
    }
    /// A sound everybody near can hear.
    pub fn sound(&self, alias: &str, entity: Entity) -> bool {
        unsafe { (self.world().sound)(c(alias).as_ptr(), entity, Vec3::default()) != 0 }
    }
    pub fn sound_at(&self, alias: &str, origin: Vec3) -> bool {
        unsafe { (self.world().sound)(c(alias).as_ptr(), NOBODY, origin) != 0 }
    }
    pub fn effect(&self, name: &str, origin: Vec3, direction: Vec3) -> bool {
        unsafe { (self.world().effect)(c(name).as_ptr(), origin, direction) != 0 }
    }
    pub fn prepare_effect(&self, name: &str) -> bool {
        unsafe { (self.world().prepare_effect)(c(name).as_ptr()) != 0 }
    }
    pub fn prepare_model(&self, name: &str) -> bool {
        unsafe { (self.world().prepare_model)(c(name).as_ptr()) != 0 }
    }
    pub fn prepare_weapon(&self, name: &str) -> bool {
        unsafe { (self.world().prepare_weapon)(c(name).as_ptr()) != 0 }
    }

    // Scripts.

    /// Gives the scripts a function. Only while the plugin is loaded.
    pub fn script_function(&self, name: &str, work: impl Fn(&Script) + 'static) -> bool {
        self.script(name, false, work)
    }
    /// Gives the scripts a function to call on an entity.
    pub fn script_method(&self, name: &str, work: impl Fn(&Script) + 'static) -> bool {
        self.script(name, true, work)
    }
    fn script<F: Fn(&Script) + 'static>(&self, name: &str, method: bool, work: F) -> bool {
        unsafe extern "C" fn run<F: Fn(&Script)>(call: *mut abi::ScriptCall, user: *mut c_void) {
            let (game, work) = unsafe { &*user.cast::<(Game, F)>() };
            work(&Script { game: *game, call });
        }
        let user = Box::into_raw(Box::new((*self, work))).cast();
        let table = self.scripts();
        let add = if method { table.add_method } else { table.add_function };
        unsafe { add(self.me, c(name).as_ptr(), run::<F>, user) != 0 }
    }
    pub fn notify(&self, entity: Entity, name: &str) -> bool {
        unsafe { (self.scripts().notify)(entity, c(name).as_ptr()) != 0 }
    }

    // Drawing over the picture, on a screen of 640 by 480.

    pub fn picture(&self, name: &str) -> i32 {
        unsafe { (self.screen().picture)(c(name).as_ptr()) }
    }
    /// A picture of the mod's own. `rgba` has four bytes for each point.
    pub fn picture_from(&self, name: &str, width: u32, height: u32, rgba: &[u8]) -> i32 {
        assert_eq!(rgba.len(), width as usize * height as usize * 4, "four bytes for each point");
        unsafe { (self.screen().picture_from)(self.me, c(name).as_ptr(), width, height, rgba.as_ptr()) }
    }
    pub fn draw(&self, picture: i32, x: f32, y: f32, width: f32, height: f32, color: Color) {
        unsafe { (self.screen().draw)(picture, x, y, width, height, color) }
    }
    /// A part of a picture: `place` is x, y, width and height, as for `draw`; `part` is its left, top, right and
    /// bottom, each from 0 to 1 of the picture.
    pub fn draw_part(&self, picture: i32, place: [f32; 4], part: [f32; 4], color: Color) {
        let ([x, y, width, height], [left, top, right, bottom]) = (place, part);
        unsafe { (self.screen().draw_part)(picture, x, y, width, height, left, top, right, bottom, color) }
    }
    pub fn fill(&self, x: f32, y: f32, width: f32, height: f32, color: Color) {
        unsafe { (self.screen().fill)(x, y, width, height, color) }
    }
    pub fn text(&self, text: &str, x: f32, y: f32, height: f32, align: Align, color: Color) {
        unsafe { (self.screen().text)(c(text).as_ptr(), x, y, height, align as u32, color) }
    }
    pub fn text_width(&self, text: &str, height: f32) -> f32 {
        unsafe { (self.screen().text_width)(c(text).as_ptr(), height) }
    }
    /// Where a place in the world is on the screen.
    pub fn on_screen(&self, place: Vec3) -> Option<(f32, f32)> {
        let (mut x, mut y) = (0.0, 0.0);
        (unsafe { (self.screen().from_world)(place, &mut x, &mut y) } != 0).then_some((x, y))
    }

    // Adding to the world's picture, on this computer.

    pub fn model(&self, name: &str) -> i32 {
        unsafe { (self.scene().model)(c(name).as_ptr()) }
    }
    pub fn draw_model(&self, model: i32, origin: Vec3, angles: Vec3, scale: f32, color: Color) -> bool {
        unsafe { (self.scene().draw_model)(model, origin, angles, scale, color) != 0 }
    }
    pub fn light(&self, origin: Vec3, radius: f32, color: Color) -> bool {
        unsafe { (self.scene().light)(origin, radius, color) != 0 }
    }
    pub fn polygon(&self, picture: i32, corners: &[Corner]) -> bool {
        unsafe { (self.scene().polygon)(picture, corners.as_ptr(), corners.len() as u32) != 0 }
    }
    /// A sound for the player at this computer alone.
    pub fn local_sound(&self, alias: &str) -> bool {
        unsafe { (self.scene().sound)(c(alias).as_ptr(), std::ptr::null()) != 0 }
    }
    pub fn shake(&self, origin: Vec3, radius: f32, strength: f32, milliseconds: i32) -> bool {
        unsafe { (self.scene().shake)(origin, radius, strength, milliseconds) != 0 }
    }

    // Menus, console, files, words over the net.

    pub fn open_menu(&self, name: &str) -> bool {
        unsafe { (self.menus().open)(c(name).as_ptr()) != 0 }
    }
    pub fn close_menu(&self, name: &str) -> bool {
        unsafe { (self.menus().close)(c(name).as_ptr()) != 0 }
    }
    pub fn in_menu(&self) -> bool {
        unsafe { (self.menus().any)() != 0 }
    }
    pub fn add_menu_file(&self, path: &str) -> bool {
        unsafe { (self.menus().add_file)(self.me, c(path).as_ptr()) != 0 }
    }
    /// Runs a command of the game's console soon.
    pub fn run(&self, command: &str) {
        unsafe { (self.console().run)(c(command).as_ptr()) }
    }
    /// A new command for the console. `work` gets the whole line.
    pub fn command(&self, name: &str, work: impl Fn(&str) + 'static) -> bool {
        unsafe extern "C" fn run<F: Fn(&str)>(line: *const c_char, user: *mut c_void) {
            unsafe { (*user.cast::<F>())(&text(line)) }
        }
        fn of<F: Fn(&str)>(_: &F) -> abi::CommandCallback {
            run::<F>
        }
        let (run, user) = (of(&work), Box::into_raw(Box::new(work)).cast());
        unsafe { (self.console().add)(self.me, c(name).as_ptr(), run, user) != 0 }
    }
    pub fn print(&self, text: &str) {
        unsafe { (self.console().print)(c(text).as_ptr()) }
    }
    /// A variable of the console, as a number.
    pub fn variable(&self, name: &str) -> Option<f64> {
        get(|out| unsafe { (self.console().get_number)(c(name).as_ptr(), out) })
    }
    pub fn variable_text(&self, name: &str) -> String {
        let name = c(name);
        get_text(|out, size| unsafe { (self.console().get_text)(name.as_ptr(), out, size) })
    }
    pub fn set_variable(&self, name: &str, value: &str) -> bool {
        unsafe { (self.console().set)(c(name).as_ptr(), c(value).as_ptr()) != 0 }
    }
    pub fn hold(&self, button: Button, down: bool) {
        unsafe { (self.console().hold)(button as u32, down.into()) }
    }
    /// A file as the game finds it.
    pub fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let path = c(path);
        let read = |to: &mut [u8]| unsafe { (self.files().read)(path.as_ptr(), to.as_mut_ptr(), to.len() as u32) };
        let mut out = vec![0; usize::try_from(read(&mut [])).ok()?];
        let length = usize::try_from(read(&mut out)).ok()?;
        out.truncate(length);
        Some(out)
    }
    /// Has the game find `data` whenever it reads the whole file `path`.
    pub fn replace_file(&self, path: &str, data: &[u8]) -> bool {
        unsafe { (self.files().replace)(self.me, c(path).as_ptr(), data.as_ptr(), data.len() as u32) != 0 }
    }
    /// Has `work` called for what the same mod on the other side sends. Only while the plugin is loaded.
    pub fn on_message(&self, work: impl Fn(Entity, &[u8]) + 'static) -> bool {
        unsafe extern "C" fn run<F: Fn(Entity, &[u8])>(from: Entity, data: *const u8, length: u32, user: *mut c_void) {
            let data = if length == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(data, length as usize) } };
            unsafe { (*user.cast::<F>())(from, data) }
        }
        fn of<F: Fn(Entity, &[u8])>(_: &F) -> abi::MessageCallback {
            run::<F>
        }
        let (run, user) = (of(&work), Box::into_raw(Box::new(work)).cast());
        unsafe { (self.net().on)(self.me, run, user) != 0 }
    }
    /// From the host to one player, or with `NOBODY` to all.
    pub fn send_to_player(&self, player: Entity, data: &[u8]) -> bool {
        unsafe { (self.net().to_player)(self.me, player, data.as_ptr(), data.len() as u32) != 0 }
    }
    pub fn send_to_host(&self, data: &[u8]) -> bool {
        unsafe { (self.net().to_host)(self.me, data.as_ptr(), data.len() as u32) != 0 }
    }

    // The network for the rooms.

    /// The table `Rooms`, if the game is new enough to have it.
    pub fn rooms(&self) -> Option<&'static abi::Rooms> {
        let has = self.api.size as usize >= std::mem::offset_of!(abi::Api, rooms) + size_of::<*const abi::Rooms>();
        has.then(|| unsafe { &*self.api.rooms })
    }
    /// Has `provider` find rooms and carry the game's datagrams. `patience`: milliseconds to wait for the answer to a
    /// join. Only one mod may, and only while it is loaded.
    pub fn provide(&self, provider: impl rooms::Provider, patience: u32) -> bool {
        let Some(t) = self.rooms() else { return false };
        let table = rooms::table(provider, patience);
        unsafe { (t.provide)(self.me, &table) != 0 }
    }
    /// The name others see for this computer's player. Only while the mod is loaded.
    pub fn set_player_name(&self, name: &str) -> bool {
        self.rooms().is_some_and(|t| unsafe { (t.set_name)(self.me, c(name).as_ptr()) != 0 })
    }
    /// What any thread may ask of the game's network.
    pub fn network(&self) -> Option<rooms::Network> {
        self.rooms().map(rooms::Network)
    }
}

/// A player's state in the game's memory.
#[derive(Clone, Copy)]
pub struct State {
    game: Game,
    pub address: u32,
}

// SAFETY, for every block: as for `Game`.
#[allow(clippy::undocumented_unsafe_blocks)]
impl State {
    fn at(game: Game, address: u32) -> Option<Self> {
        (address != 0).then_some(Self { game, address })
    }
    pub fn int(&self, field: StateField) -> i32 {
        let t = self.game.players();
        get(|out| unsafe { (t.state_get_int)(self.address, field as u32, out) }).unwrap_or_default()
    }
    pub fn set_int(&self, field: StateField, value: i32) -> bool {
        unsafe { (self.game.players().state_set_int)(self.address, field as u32, value) != 0 }
    }
    pub fn float(&self, field: StateField) -> f32 {
        let t = self.game.players();
        get(|out| unsafe { (t.state_get_float)(self.address, field as u32, out) }).unwrap_or_default()
    }
    pub fn set_float(&self, field: StateField, value: f32) -> bool {
        unsafe { (self.game.players().state_set_float)(self.address, field as u32, value) != 0 }
    }
    pub fn vec3(&self, field: StateField) -> Vec3 {
        let t = self.game.players();
        get(|out| unsafe { (t.state_get_vec3)(self.address, field as u32, out) }).unwrap_or_default()
    }
    pub fn set_vec3(&self, field: StateField, value: Vec3) -> bool {
        unsafe { (self.game.players().state_set_vec3)(self.address, field as u32, value) != 0 }
    }
    pub fn has_weapon(&self, weapon: Weapon) -> bool {
        unsafe { (self.game.players().has_weapon)(self.address, weapon) != 0 }
    }
    pub fn ammo(&self, weapon: Weapon) -> Ammo {
        let t = self.game.players();
        get(|out| unsafe { (t.ammo)(self.address, weapon, out) }).unwrap_or_default()
    }
    pub fn set_ammo(&self, weapon: Weapon, ammo: Ammo) -> bool {
        unsafe { (self.game.players().set_ammo)(self.address, weapon, ammo) != 0 }
    }
}

/// One call of a hooked function.
pub struct Hooked {
    game: Game,
    call: *mut abi::Call,
}

// SAFETY, for every block: as for `Game`, inside the callback the call was given to.
#[allow(clippy::undocumented_unsafe_blocks)]
impl Hooked {
    /// Runs the function itself. Without this it does not run.
    pub fn next(&self) {
        unsafe { (self.game.hooks().next)(self.call) }
    }
    pub fn int(&self, n: u32) -> i64 {
        unsafe { (self.game.hooks().get_int)(self.call, n) }
    }
    pub fn set_int(&self, n: u32, value: i64) {
        unsafe { (self.game.hooks().set_int)(self.call, n, value) }
    }
    pub fn float(&self, n: u32) -> f64 {
        unsafe { (self.game.hooks().get_float)(self.call, n) }
    }
    pub fn set_float(&self, n: u32, value: f64) {
        unsafe { (self.game.hooks().set_float)(self.call, n, value) }
    }
    pub fn result(&self) -> i64 {
        unsafe { (self.game.hooks().get_result)(self.call) }
    }
    pub fn set_result(&self, value: i64) {
        unsafe { (self.game.hooks().set_result)(self.call, value) }
    }
    pub fn float_result(&self) -> f64 {
        unsafe { (self.game.hooks().get_float_result)(self.call) }
    }
    pub fn set_float_result(&self, value: f64) {
        unsafe { (self.game.hooks().set_float_result)(self.call, value) }
    }
    /// Where the function was called from: the address the call comes back to, just after the instruction that made
    /// it. 0 from a game too old to say.
    pub fn caller(&self) -> u32 {
        let hooks = self.game.hooks();
        let has = hooks.size as usize >= std::mem::offset_of!(abi::Hooks, caller) + size_of::<usize>();
        if has { unsafe { (hooks.caller)(self.call) } } else { 0 }
    }
}

/// One call of a script function of the mod's.
pub struct Script {
    game: Game,
    call: *mut abi::ScriptCall,
}

// SAFETY, for every block: as for `Hooked`.
#[allow(clippy::undocumented_unsafe_blocks)]
impl Script {
    /// The entity it was called on.
    pub fn entity(&self) -> Entity {
        unsafe { (self.game.scripts().entity)(self.call) }
    }
    pub fn count(&self) -> u32 {
        unsafe { (self.game.scripts().count)(self.call) }
    }
    /// Whether argument `n` is there and is something.
    pub fn has(&self, n: u32) -> bool {
        n < self.count() && self.kind(n) != ScriptType::Undefined as u32
    }
    /// A `ScriptType`.
    pub fn kind(&self, n: u32) -> u32 {
        unsafe { (self.game.scripts().kind)(self.call, n) }
    }
    pub fn int(&self, n: u32) -> i32 {
        unsafe { (self.game.scripts().get_int)(self.call, n) }
    }
    pub fn float(&self, n: u32) -> f32 {
        unsafe { (self.game.scripts().get_float)(self.call, n) }
    }
    pub fn text(&self, n: u32) -> String {
        get_text(|out, size| unsafe { (self.game.scripts().get_text)(self.call, n, out, size) })
    }
    pub fn vec3(&self, n: u32) -> Vec3 {
        unsafe { (self.game.scripts().get_vec3)(self.call, n) }
    }
    pub fn entity_at(&self, n: u32) -> Entity {
        unsafe { (self.game.scripts().get_entity)(self.call, n) }
    }
    pub fn give_int(&self, value: i32) {
        unsafe { (self.game.scripts().give_int)(self.call, value) }
    }
    pub fn give_float(&self, value: f32) {
        unsafe { (self.game.scripts().give_float)(self.call, value) }
    }
    pub fn give_text(&self, value: &str) {
        unsafe { (self.game.scripts().give_text)(self.call, c(value).as_ptr()) }
    }
    pub fn give_vec3(&self, value: Vec3) {
        unsafe { (self.game.scripts().give_vec3)(self.call, value) }
    }
    pub fn give_entity(&self, value: Entity) {
        unsafe { (self.game.scripts().give_entity)(self.call, value) }
    }
    /// Stops the script with an error, when the callback is over.
    pub fn error(&self, text: &str) {
        unsafe { (self.game.scripts().error)(self.call, c(text).as_ptr()) }
    }
}

impl Value {
    pub fn whole(v: i64) -> Self {
        Self { kind: 0, whole: v, real: 0.0 }
    }
    pub fn real(v: f64) -> Self {
        Self { kind: 1, whole: 0, real: v }
    }
}

impl Color {
    pub const WHITE: Self = Self { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Self = Self { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    pub fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

impl Vec3 {
    pub fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    /// The same way, but of length 1.
    pub fn way(self) -> Self {
        let l = self.length();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }
    /// What lies ahead of somebody who looks at these angles.
    pub fn ahead(angles: Self) -> Self {
        let (sp, cp) = angles.x.to_radians().sin_cos();
        let (sy, cy) = angles.y.to_radians().sin_cos();
        Self::new(cp * cy, cp * sy, -sp)
    }
}
impl std::ops::Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl std::ops::Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl std::ops::Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, by: f32) -> Self {
        Self::new(self.x * by, self.y * by, self.z * by)
    }
}

impl HitLocation {
    /// From the number in an event.
    pub fn from_number(n: u32) -> Self {
        const ALL: [HitLocation; 19] = [
            HitLocation::None,
            HitLocation::Helmet,
            HitLocation::Head,
            HitLocation::Neck,
            HitLocation::TorsoUpper,
            HitLocation::TorsoLower,
            HitLocation::RightArmUpper,
            HitLocation::LeftArmUpper,
            HitLocation::RightArmLower,
            HitLocation::LeftArmLower,
            HitLocation::RightHand,
            HitLocation::LeftHand,
            HitLocation::RightLegUpper,
            HitLocation::LeftLegUpper,
            HitLocation::RightLegLower,
            HitLocation::LeftLegLower,
            HitLocation::RightFoot,
            HitLocation::LeftFoot,
            HitLocation::Gun,
        ];
        ALL.get(n as usize).copied().unwrap_or(Self::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_of_any_length() {
        let long = "x".repeat(1000);
        let from = |s: &str| {
            let s = s.as_bytes().to_vec();
            get_text(move |out, size| {
                let n = s.len().min(size as usize - 1);
                // SAFETY: room for `size` bytes.
                unsafe {
                    out.cast::<u8>().copy_from(s.as_ptr(), n);
                    out.add(n).write(0);
                }
                s.len() as u32
            })
        };
        assert_eq!((from("abc"), from(&long), from("")), ("abc".into(), long.clone(), String::new()));
    }

    #[test]
    fn every_event_begins_alike() {
        for (n, (kind, size)) in events::ALL.iter().enumerate() {
            assert!(*size >= size_of::<abi::Head>(), "{kind:?}");
            assert!(events::ALL[..n].iter().all(|o| o.0 != *kind), "{kind:?} is there twice");
        }
    }

    #[test]
    fn places_in_the_body() {
        for n in 0..19 {
            assert_eq!(HitLocation::from_number(n) as u32, n);
        }
        assert_eq!(HitLocation::from_number(99), HitLocation::None);
    }

    #[test]
    fn angles() {
        let ahead = Vec3::ahead(Vec3::new(0.0, 90.0, 0.0));
        assert!((ahead - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-6);
        assert!((Vec3::ahead(Vec3::new(-90.0, 0.0, 0.0)).z - 1.0).abs() < 1e-6, "up is less than 0");
    }
}
