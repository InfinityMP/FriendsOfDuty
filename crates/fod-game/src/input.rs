//! Keyboard, mouse and controllers, as the console's controller.

use crate::settings;
use fod_overlay::buttons::Look;
use fod_runtime::game::{self, key};
use fod_runtime::io::{PAD, Pad};
use fod_runtime::pointer;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use winit::event::MouseButton;
use winit::keyboard::KeyCode as K;

/// The first byte of buttons, and the second in the high half.
pub mod button {
    pub const SELECT: u16 = 0x01;
    pub const L3: u16 = 0x02;
    pub const R3: u16 = 0x04;
    pub const START: u16 = 0x08;
    pub const UP: u16 = 0x10;
    pub const RIGHT: u16 = 0x20;
    pub const DOWN: u16 = 0x40;
    pub const LEFT: u16 = 0x80;
    pub const L2: u16 = 0x100;
    pub const R2: u16 = 0x200;
    pub const L1: u16 = 0x400;
    pub const R1: u16 = 0x800;
    pub const TRIANGLE: u16 = 0x1000;
    pub const CIRCLE: u16 = 0x2000;
    pub const CROSS: u16 = 0x4000;
    pub const SQUARE: u16 = 0x8000;
}

/// A key of the keyboard or a button of the mouse.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Board(K),
    Mouse(MouseButton),
}

/// What a key does. It is settled when the key goes down, and holds until it goes up: the key that opens a menu
/// must not also press something in it.
#[derive(Clone, Copy)]
enum Does {
    /// A button of the console's controller.
    Pad(u16),
    /// A key the game knows itself.
    Game(u8),
    /// Uses what the mouse is on in a menu.
    Click,
    Nothing,
}

static HELD: Mutex<Option<HashMap<Key, Does>>> = Mutex::new(None);

fn held<R>(f: impl FnOnce(&mut HashMap<Key, Does>) -> R) -> R {
    f(HELD.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default())
}

/// The game numbers these keys one after another.
const F3: u8 = key::F2 + 1;
const F4: u8 = key::F2 + 2;

/// The soldier's keys, as the game has them on a computer.
const GAME: &[(Key, u8, &str)] = &[
    (Key::Board(K::KeyW), b'w', "+forward"),
    (Key::Board(K::KeyS), b's', "+back"),
    (Key::Board(K::KeyA), b'a', "+moveleft"),
    (Key::Board(K::KeyD), b'd', "+moveright"),
    (Key::Board(K::KeyQ), b'q', "+leanleft"),
    (Key::Board(K::KeyE), b'e', "+leanright"),
    (Key::Board(K::KeyF), b'f', "+activate"),
    (Key::Board(K::KeyR), b'r', "+reload"),
    (Key::Board(K::KeyC), b'c', "gocrouch"),
    (Key::Board(K::KeyZ), b'z', "goprone"),
    (Key::Board(K::ControlLeft), key::CTRL, "goprone"),
    (Key::Board(K::KeyM), b'm', "weapalt"),
    (Key::Board(K::Space), key::SPACE, "+gostand"),
    (Key::Board(K::ShiftLeft), key::SHIFT, "+melee"),
    (Key::Board(K::KeyV), b'v', "+melee"),
    (Key::Board(K::Tab), key::TAB, "+scores"),
    // The console's `weaponslot` only goes on to another weapon; these take up the one in that slot.
    (Key::Board(K::Digit1), b'1', "fod_weaponslot primary"),
    (Key::Board(K::Digit2), b'2', "fod_weaponslot primaryb"),
    (Key::Board(K::Digit3), b'3', "fod_weaponslot pistol"),
    (Key::Board(K::Digit4), b'4', "fod_weaponslot grenade"),
    (Key::Board(K::KeyG), b'g', "fod_weaponslot grenade"),
    (Key::Board(K::Digit5), b'5', "fod_weaponslot smokegrenade"),
    // F1 opens our options.
    (Key::Board(K::F3), F3, "vote yes"),
    (Key::Board(K::F4), F4, "vote no"),
    (Key::Mouse(MouseButton::Left), key::MOUSE1, "+attack"),
    (Key::Mouse(MouseButton::Right), key::MOUSE2, "+speed"),
    (Key::Mouse(MouseButton::Middle), key::MOUSE3, "+melee"),
];

/// The other keys while playing.
const ELSE: &[(K, u16)] = &[
    (K::Escape, button::START),
    (K::KeyP, button::START),
    (K::Enter, button::CROSS),
    // Who only watches a match chooses the player to follow with these.
    (K::ArrowUp, button::UP),
    (K::ArrowDown, button::DOWN),
    (K::ArrowLeft, button::LEFT),
    (K::ArrowRight, button::RIGHT),
];

/// The keys while a menu is open.
const MENU: &[(Key, u16)] = &[
    (Key::Board(K::Enter), button::CROSS),
    (Key::Board(K::NumpadEnter), button::CROSS),
    (Key::Board(K::Space), button::CROSS),
    (Key::Mouse(MouseButton::Right), button::CIRCLE),
    (Key::Board(K::Escape), button::CIRCLE),
    (Key::Board(K::Backspace), button::CIRCLE),
    (Key::Board(K::ArrowUp), button::UP),
    (Key::Board(K::ArrowDown), button::DOWN),
    (Key::Board(K::ArrowLeft), button::LEFT),
    (Key::Board(K::ArrowRight), button::RIGHT),
    (Key::Board(K::KeyW), button::UP),
    (Key::Board(K::KeyS), button::DOWN),
    (Key::Board(K::KeyA), button::LEFT),
    (Key::Board(K::KeyD), button::RIGHT),
    (Key::Board(K::KeyQ), button::L1),
    (Key::Board(K::KeyE), button::R1),
    (Key::Board(K::KeyR), button::SQUARE),
    (Key::Board(K::KeyF), button::TRIANGLE),
    (Key::Board(K::KeyP), button::START),
    (Key::Board(K::Tab), button::SELECT),
];

fn does(k: Key, menu: bool) -> Does {
    if menu && k == Key::Mouse(MouseButton::Left) {
        return Does::Click;
    }
    if menu {
        return MENU.iter().find(|m| m.0 == k).map_or(Does::Nothing, |m| Does::Pad(m.1));
    }
    let pad = || ELSE.iter().find(|e| Key::Board(e.0) == k).map_or(Does::Nothing, |e| Does::Pad(e.1));
    GAME.iter().find(|g| g.0 == k).map_or_else(pad, |g| Does::Game(g.1))
}

/// Tells the game what its keys do. It knows only the controller by itself.
fn bind() {
    for (_, code, what) in GAME {
        let name = match *code {
            key::TAB => "TAB".into(),
            key::SPACE => "SPACE".into(),
            key::CTRL => "CTRL".into(),
            key::SHIFT => "SHIFT".into(),
            F3 => "F3".into(),
            F4 => "F4".into(),
            key::MOUSE1 => "MOUSE1".into(),
            key::MOUSE2 => "MOUSE2".into(),
            key::MOUSE3 => "MOUSE3".into(),
            letter => char::from(letter).to_string(),
        };
        game::command(format!("bind {name} \"{what}\""));
    }
    game::command("bind MWHEELDOWN \"weapnext\"");
    game::command("bind MWHEELUP \"weapprev\"");
}

pub fn press(k: Key, down: bool) {
    if settings::key(k, down) {
        return;
    }
    let change = held(|h| {
        if !down {
            return h.remove(&k);
        }
        if h.contains_key(&k) {
            return None; // the keyboard repeats itself
        }
        let does = does(k, game::menu());
        h.insert(k, does);
        Some(does)
    });
    match change {
        Some(Does::Game(code)) => game::press(code, down),
        Some(Does::Click) => pointer::click(down),
        _ => {}
    }
}

pub fn wheel(up: bool) {
    if !settings::wheel(up) && !game::menu() {
        let code = if up { key::WHEEL_UP } else { key::WHEEL_DOWN };
        game::press(code, true);
        game::press(code, false);
    }
}

/// The window or the game lost the keyboard: nothing is held any more. Gives what was.
pub fn let_go() -> Vec<Key> {
    let all = held(std::mem::take);
    for does in all.values() {
        match *does {
            Does::Game(code) => game::press(code, false),
            Does::Click => pointer::click(false),
            _ => {}
        }
    }
    all.into_keys().collect()
}

/// Keys by name, for scripts of developers.
const NAMES: &[(&str, Key)] = &[
    ("enter", Key::Board(K::Enter)),
    ("escape", Key::Board(K::Escape)),
    ("up", Key::Board(K::ArrowUp)),
    ("down", Key::Board(K::ArrowDown)),
    ("forward", Key::Board(K::KeyW)),
    ("back", Key::Board(K::KeyS)),
    ("left", Key::Board(K::KeyA)),
    ("right", Key::Board(K::KeyD)),
    ("jump", Key::Board(K::Space)),
    ("sprint", Key::Board(K::ShiftLeft)),
    ("crouch", Key::Board(K::KeyC)),
    ("reload", Key::Board(K::KeyR)),
    ("scores", Key::Board(K::Tab)),
    ("first", Key::Board(K::Digit1)),
    ("second", Key::Board(K::Digit2)),
    ("pistol", Key::Board(K::Digit3)),
    ("grenade", Key::Board(K::Digit4)),
    ("fire", Key::Mouse(MouseButton::Left)),
    ("aim", Key::Mouse(MouseButton::Right)),
    ("options", Key::Board(K::F1)),
    ("figures", Key::Board(K::F2)),
    ("before", Key::Board(K::KeyQ)),
    ("next", Key::Board(K::KeyE)),
];

/// Buttons of a controller for scripts, and those they hold down.
const SCRIPTED: &[(&str, u16)] = &[
    ("pad-both", button::START | button::SELECT),
    ("pad-start", button::START),
    ("pad-cross", button::CROSS),
    ("pad-circle", button::CIRCLE),
    ("pad-triangle", button::TRIANGLE),
    ("pad-square", button::SQUARE),
    ("pad-up", button::UP),
    ("pad-down", button::DOWN),
    ("pad-left", button::LEFT),
    ("pad-right", button::RIGHT),
    ("pad-l1", button::L1),
    ("pad-r1", button::R1),
    ("pad-sticks", button::L3 | button::R3),
];
/// How often the scripts' mouse tells of its steps, in milliseconds. It makes one in each.
static TURN: AtomicU16 = AtomicU16::new(8);
static SCRIPT: AtomicU16 = AtomicU16::new(0);

/// Presses what `what` says: "after:name" or "after:name:for", in seconds. "turn" moves the mouse. In a menu,
/// "after:at:x,y" puts it on a place of the picture, each from 0 to 1.
pub fn script(what: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut parts = what.split(':');
    let mut next = || parts.next().ok_or("a press is written as seconds:name or seconds:name:length");
    let after = Duration::from_secs_f32(next()?.parse()?);
    let name = next()?;
    if name == "at" {
        let (x, y) = next()?.split_once(',').ok_or("a place is written as x,y")?;
        let (x, y) = (x.parse()?, y.parse()?);
        std::thread::spawn(move || {
            std::thread::sleep(after);
            if !settings::point_part(x, y) {
                pointer::point(x, y);
            }
        });
        return Ok(());
    }
    let known = NAMES.iter().find(|n| n.0 == name).map(|n| n.1);
    let scripted = SCRIPTED.iter().find(|n| n.0 == name).map(|n| n.1);
    if known.is_none() && scripted.is_none() && name != "turn" {
        return Err(format!("no key is called {name}").into());
    }
    let long = Duration::from_secs_f32(next().unwrap_or("0.1").parse()?);
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let end = Instant::now() + long;
        if let Some(k) = known {
            press(k, true);
            std::thread::sleep(long);
            press(k, false);
        }
        if let Some(b) = scripted {
            SCRIPT.fetch_or(b, Relaxed);
            std::thread::sleep(long);
            SCRIPT.fetch_and(!b, Relaxed);
        }
        while Instant::now() < end {
            game::mouse(TURN.load(Relaxed).into(), 0.0);
            std::thread::sleep(Duration::from_millis(TURN.load(Relaxed).into()));
        }
    });
    Ok(())
}

const PADS: &[(gilrs::Button, u16)] = &[
    (gilrs::Button::South, button::CROSS),
    (gilrs::Button::East, button::CIRCLE),
    (gilrs::Button::West, button::SQUARE),
    (gilrs::Button::North, button::TRIANGLE),
    (gilrs::Button::LeftTrigger, button::L1),
    (gilrs::Button::RightTrigger, button::R1),
    (gilrs::Button::LeftTrigger2, button::L2),
    (gilrs::Button::RightTrigger2, button::R2),
    (gilrs::Button::Select, button::SELECT),
    (gilrs::Button::Start, button::START),
    (gilrs::Button::LeftThumb, button::L3),
    (gilrs::Button::RightThumb, button::R3),
    (gilrs::Button::DPadUp, button::UP),
    (gilrs::Button::DPadDown, button::DOWN),
    (gilrs::Button::DPadLeft, button::LEFT),
    (gilrs::Button::DPadRight, button::RIGHT),
];

fn stick(v: f64) -> u8 {
    (128.0 + v.clamp(-1.0, 1.0) * 127.0).round().clamp(0.0, 255.0) as u8
}

/// Whose buttons a controller has, by the maker's number that USB gives.
fn whose(maker: Option<u16>) -> Look {
    match maker {
        Some(0x054C) => Look::PlayStation,
        Some(0x057E) => Look::Nintendo,
        _ => Look::Xbox,
    }
}

/// Keeps the console's controller up to date, 250 times a second.
pub fn run() {
    let mut pads = gilrs::Gilrs::new().ok();
    let mut due = Instant::now();
    let mut bound = false;
    let mut kept = settings::Held::default();
    loop {
        due += Duration::from_millis(4);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if !bound && !game::menu() {
            bind();
            settings::ready();
            bound = true;
        }
        let pressed =
            |h: &mut HashMap<Key, Does>| h.values().fold(0, |b, d| if let Does::Pad(p) = d { b | p } else { b });
        let mut buttons = held(pressed);
        let mut down = SCRIPT.load(Relaxed);
        let (mut walk, mut look) = ((0.0, 0.0), (0.0, 0.0));
        if let Some(g) = &mut pads {
            while g.next_event().is_some() {}
            for (_, p) in g.gamepads() {
                let pressed = PADS.iter().filter(|b| p.is_pressed(b.0)).map(|b| b.1).fold(0, |a, b| a | b);
                down |= pressed;
                let axis = |a| f64::from(p.value(a));
                use gilrs::Axis::*;
                let add = |v: &mut f64, a: f64| {
                    if a.abs() > 0.1 {
                        *v += a
                    }
                };
                add(&mut walk.0, axis(LeftStickX));
                add(&mut walk.1, -axis(LeftStickY));
                add(&mut look.0, axis(RightStickX));
                add(&mut look.1, -axis(RightStickY));
                let sticks = [LeftStickX, LeftStickY, RightStickX, RightStickY];
                if pressed != 0 || sticks.into_iter().any(|a| axis(a).abs() > 0.5) {
                    settings::used(whose(p.vendor_id()));
                }
            }
        }
        if down & SCRIPT.load(Relaxed) != 0 {
            settings::used(Look::Xbox);
        }
        buttons |= settings::pad(&mut kept, down, walk);
        if settings::open() {
            (buttons, walk, look) = (0, (0.0, 0.0), (0.0, 0.0));
        }
        *PAD.lock().unwrap_or_else(PoisonError::into_inner) = Pad {
            buttons: [buttons as u8, (buttons >> 8) as u8],
            sticks: [stick(look.0), stick(look.1), stick(walk.0), stick(walk.1)],
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_keys_take_up_a_slot() {
        let slot = |k: K| GAME.iter().find(|g| g.0 == Key::Board(k)).map(|g| g.2.split_once(' ').unwrap());
        let command = fod_mods::slots::COMMAND;
        let keys = [K::Digit1, K::Digit2, K::Digit3, K::Digit4, K::KeyG, K::Digit5];
        let slots = ["primary", "primaryb", "pistol", "grenade", "grenade", "smokegrenade"];
        assert_eq!(keys.map(slot), slots.map(|s| Some((command, s))));
    }
}
