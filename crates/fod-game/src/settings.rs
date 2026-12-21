//! Our options: kept in a file, followed by the rest of the program, and changed by whatever the player holds.

use crate::input::{Key, button};
use crate::sound;
use fod_overlay::buttons::Look;
use fod_overlay::chord::Chord;
use fod_overlay::figures::Figures;
use fod_overlay::{Answer, Ask, Input, Overlay, Picture, Settings};
use fod_runtime::{game, gcm, libraries, load, report, rooms};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use winit::event::MouseButton;
use winit::keyboard::KeyCode as K;
use winit::window::{Fullscreen, Window};

static OPTIONS: LazyLock<Arc<Mutex<Overlay>>> = LazyLock::new(|| Arc::new(Mutex::new(Overlay::default())));
/// The options or a message have what the player does, and not the game.
static OPEN: AtomicBool = AtomicBool::new(false);
static FRONT: AtomicBool = AtomicBool::new(true);
/// The game has read its own settings, so ours come after them.
static READY: AtomicBool = AtomicBool::new(false);
static WINDOW: OnceLock<Arc<Window>> = OnceLock::new();
static FILE: OnceLock<PathBuf> = OnceLock::new();
/// When they were last changed, if the file does not know yet.
static CHANGED: Mutex<Option<Instant>> = Mutex::new(None);
/// Keys that went down while the options were open. The game must not see them, even after.
static HELD: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Mutex::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads the file in the player's folder. `scale` and `full` come from the command line.
pub fn load(user: &Path, scale: Option<f32>, full: bool) {
    let path = user.join("settings.json");
    let mut s = Settings::default();
    match std::fs::read(&path) {
        Ok(b) => match serde_json::from_slice::<Settings>(&b) {
            Ok(read) => s = read.checked(),
            Err(e) => report::log(&format!("{} is not understood and not used: {e}", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => report::log(&format!("{}: {e}", path.display())),
    }
    if let Some(scale) = scale {
        s.lines = (scale * 720.0).round() as u32;
        s = s.checked();
    }
    s.full_screen |= full;
    let _ = FILE.set(path);
    *lock(&OPTIONS) = Overlay::new(s.clone());
    follow(&s);
    libraries::show_messages();
}

/// Writes the file, if it is behind.
pub fn keep() {
    if lock(&CHANGED).take().is_none() {
        return;
    }
    let (Some(path), s) = (FILE.get(), lock(&OPTIONS).settings.clone()) else { return };
    // Complete or not at all.
    let new = path.with_extension("new");
    let text = serde_json::to_string_pretty(&s).expect("plain numbers and words");
    if let Err(e) = std::fs::write(&new, text + "\n").and_then(|()| std::fs::rename(&new, path)) {
        report::log(&format!("{}: {e}", path.display()));
    }
}

/// For the renderer, which looks at them for every picture.
pub fn shared() -> Arc<Mutex<Overlay>> {
    OPTIONS.clone()
}

/// The window is there.
pub fn window(w: Arc<Window>) {
    let _ = WINDOW.set(w);
}

/// The game has started and read its own settings.
pub fn ready() {
    READY.store(true, Relaxed);
    let s = lock(&OPTIONS).settings.clone();
    follow(&s);
}

/// The window is in front of the others, or not.
pub fn front(yes: bool) {
    FRONT.store(yes, Relaxed);
    if !yes {
        lock(&HELD).clear();
    }
    let s = lock(&OPTIONS).settings.clone();
    loud(&s);
}

pub fn open() -> bool {
    OPEN.load(Relaxed)
}

/// Whether the menus are as wide as the window.
pub fn wide() -> bool {
    let s = &lock(&OPTIONS).settings;
    s.picture == Picture::Fill && s.wide_hud
}

fn loud(s: &Settings) {
    let heard = FRONT.load(Relaxed) || !s.quiet_behind;
    sound::VOLUME.store(if heard { s.volume } else { 0 }, Relaxed);
}

/// Makes everything as the settings say, besides what the renderer sees by itself.
fn follow(s: &Settings) {
    loud(s);
    load::watch(s.figures == Figures::All);
    gcm::set_rate(s.rate);
    if READY.load(Relaxed) {
        game::set_mouse_speed(f64::from(s.mouse) / 100.0);
        // The game holds itself back too, in whole milliseconds. It must not: each of its turns waits for a picture of
        // ours to be shown, and one that began a little early would then be late.
        game::command(format!("com_maxfps {}", s.rate * 4 / 3));
    }
    if let Some(w) = WINDOW.get()
        && w.fullscreen().is_some() != s.full_screen
    {
        w.set_fullscreen(s.full_screen.then_some(Fullscreen::Borderless(None)));
    }
}

fn give(i: Input) {
    let (answer, takes, s) = {
        let mut o = lock(&OPTIONS);
        let answer = o.give(i);
        // While the lock is held, so that `messages` does not bring back the one that is answered.
        if matches!(answer, Answer::Yes | Answer::No) {
            libraries::answer(answer == Answer::Yes);
        }
        (answer, o.takes(), o.settings.clone())
    };
    take(takes);
    match answer {
        Answer::Nothing | Answer::Yes | Answer::No => {}
        Answer::Changed => changed(&s),
        Answer::Quit => quit(),
    }
}

/// Ends the program as the player wants it.
pub fn quit() -> ! {
    keep();
    report::log("the player closed the game");
    rooms::goodbye();
    std::process::exit(0);
}

/// What the player does is for us, or for the game.
fn take(yes: bool) {
    if OPEN.swap(yes, Relaxed) != yes && yes {
        // A key that is held repeats itself, which must do nothing here.
        let held = crate::input::let_go();
        lock(&HELD).extend(held);
    }
}

/// Shows what the console would tell the player now.
fn messages() {
    let takes = {
        let mut o = lock(&OPTIONS);
        let message = libraries::message().map(|(text, ask)| {
            let ask = match ask {
                libraries::Ask::Nothing => Ask::Nothing,
                libraries::Ask::Fine => Ask::Fine,
                libraries::Ask::YesOrNo => Ask::YesOrNo,
            };
            (text, ask)
        });
        o.tell(message, Instant::now());
        o.menu = game::menu();
        o.takes()
    };
    take(takes);
}

fn changed(s: &Settings) {
    *lock(&CHANGED) = Some(Instant::now());
    follow(s);
}

/// Fills the screen, or stops that.
pub fn full_screen() {
    let s = {
        let mut o = lock(&OPTIONS);
        o.settings.full_screen = !o.settings.full_screen;
        o.settings.clone()
    };
    changed(&s);
}

/// What the player has in hand.
pub fn used(look: Look) {
    lock(&OPTIONS).device = look;
}

fn input(k: Key) -> Option<Input> {
    Some(match k {
        Key::Mouse(MouseButton::Left) => Input::Press,
        Key::Mouse(MouseButton::Right) => Input::Back,
        Key::Board(k) => match k {
            K::ArrowUp | K::KeyW => Input::Up,
            K::ArrowDown | K::KeyS => Input::Down,
            K::ArrowLeft | K::KeyA => Input::Left,
            K::ArrowRight | K::KeyD => Input::Right,
            K::Enter | K::NumpadEnter | K::Space => Input::Accept,
            K::Escape | K::Backspace => Input::Back,
            K::KeyQ | K::PageUp => Input::Before,
            K::KeyE | K::PageDown => Input::Next,
            _ => return None,
        },
        _ => return None,
    })
}

/// A key goes down, again if it is held, or up. Gives whether it was for us.
pub fn key(k: Key, down: bool) -> bool {
    if !down {
        let ours = lock(&HELD).remove(&k);
        if ours && k == Key::Mouse(MouseButton::Left) {
            give(Input::Release);
        }
        return ours;
    }
    used(Look::Keyboard);
    let again = lock(&HELD).contains(&k);
    let what = match k {
        Key::Board(K::F1) => Some(Input::Toggle),
        Key::Board(K::F2) => Some(Input::Figures),
        _ => input(k).filter(|_| open()),
    };
    if again {
        if let Some(i @ (Input::Up | Input::Down | Input::Left | Input::Right)) = what {
            give(i);
        }
        return true;
    }
    if !open() && what.is_none() {
        return false;
    }
    lock(&HELD).insert(k);
    if let Some(i) = what {
        give(i);
    }
    true
}

/// The mouse's wheel. Gives whether it was for us.
pub fn wheel(up: bool) -> bool {
    if open() {
        give(if up { Input::Up } else { Input::Down });
    }
    open()
}

/// The mouse is at this point of the window. Gives whether that is for us.
pub fn point(x: f64, y: f64) -> bool {
    used(Look::Keyboard);
    // A message may come later, and be under it.
    give(Input::Point(x as f32, y as f32));
    open()
}

/// The same with parts of the window's size, for scripts.
pub fn point_part(x: f64, y: f64) -> bool {
    let size = WINDOW.get().map(|w| w.inner_size()).unwrap_or_default();
    point(x * f64::from(size.width), y * f64::from(size.height))
}

/// What is held on a controller.
#[derive(Default)]
pub struct Held {
    chord: Chord,
    /// What was down the last time.
    before: u16,
    /// Went down while the options were open; the game sees it only after it was up.
    ours: u16,
    /// A direction that is held, and when it counts again.
    again: Option<(Input, Instant)>,
}

const WAYS: [(u16, Input); 4] =
    [(button::UP, Input::Up), (button::DOWN, Input::Down), (button::LEFT, Input::Left), (button::RIGHT, Input::Right)];
const BUTTONS: [(u16, Input); 4] = [
    (button::L1, Input::Before),
    (button::R1, Input::Next),
    (button::CROSS, Input::Accept),
    (button::CIRCLE, Input::Back),
];

impl Held {
    /// What the player does with `pad` in the options, and what the game may see of it. `toggled` is for START and
    /// SELECT together.
    fn next(&mut self, pad: u16, stick: (f64, f64), open: bool, now: Instant) -> (Vec<Input>, u16) {
        let both = [button::START, button::SELECT];
        let (seen, toggled) = self.chord.next(both.map(|b| pad & b != 0), now);
        let shown = (0..2).filter(|&n| seen[n]).fold(pad & !(both[0] | both[1]), |p, n| p | both[n]);
        let mut out = Vec::new();
        if toggled {
            out.push(Input::Toggle);
        }
        // Both sticks pressed; the game sees neither of them then.
        let sticks = button::L3 | button::R3;
        let figures = pad & sticks == sticks;
        if figures && self.before & sticks != sticks {
            out.push(Input::Figures);
        }
        let shown = if figures { shown & !sticks } else { shown };
        if open {
            let mut ways = pad;
            for (far, less, more) in [(stick.0, button::LEFT, button::RIGHT), (stick.1, button::UP, button::DOWN)] {
                ways |= if far < -0.6 { less } else { 0 } | if far > 0.6 { more } else { 0 };
            }
            let fresh = pad & !self.before;
            out.extend(BUTTONS.iter().filter(|b| fresh & b.0 != 0).map(|b| b.1));
            let way = WAYS.iter().find(|w| ways & w.0 != 0).map(|w| w.1);
            let wait = match (way, self.again) {
                (Some(w), Some((held, due))) if w == held => (now >= due).then_some(90),
                (Some(_), _) => Some(350),
                (None, _) => None,
            };
            if let (Some(w), Some(ms)) = (way, wait) {
                out.push(w);
                self.again = Some((w, now + Duration::from_millis(ms)));
            } else if way.is_none() {
                self.again = None;
            }
            self.ours |= pad;
        } else {
            self.again = None;
            self.ours &= pad;
        }
        self.before = pad;
        (out, if open || toggled { 0 } else { shown & !self.ours })
    }
}

/// Takes what is down on a controller, many times a second, and gives what of it the game may see.
pub fn pad(held: &mut Held, down: u16, stick: (f64, f64)) -> u16 {
    messages();
    let (inputs, shown) = held.next(down, stick, open(), Instant::now());
    inputs.into_iter().for_each(give);
    if lock(&CHANGED).is_some_and(|c| c.elapsed() > Duration::from_millis(700)) {
        keep();
    }
    if open() { 0 } else { shown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_controller_in_the_options() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (mut h, still) = (Held::default(), (0.0, 0.0));
        assert_eq!(h.next(button::CROSS, still, false, at(0)), (vec![], button::CROSS));
        let both = button::START | button::SELECT;
        assert_eq!(h.next(both, still, false, at(10)), (vec![Input::Toggle], 0));
        assert_eq!(h.next(both, still, true, at(20)), (vec![], 0));
        assert_eq!(h.next(button::DOWN, still, true, at(30)), (vec![Input::Down], 0));
        assert_eq!(h.next(button::DOWN, still, true, at(200)), (vec![], 0));
        assert_eq!(h.next(0, (0.0, 0.9), true, at(400)), (vec![Input::Down], 0), "the stick goes on");
        assert_eq!(h.next(0, still, true, at(420)), (vec![], 0));
        assert_eq!(h.next(button::CIRCLE, still, true, at(500)), (vec![Input::Back], 0));
        // Both sticks pressed change the figures once, whatever is open, and the game does not see them.
        assert_eq!(Held::default().next(button::L3 | button::R3, still, true, at(500)).0, vec![Input::Figures]);
        // Closed now, and the button is still down.
        assert_eq!(h.next(button::CIRCLE, still, false, at(510)), (vec![], 0));
        assert_eq!(h.next(0, still, false, at(520)), (vec![], 0));
        assert_eq!(h.next(button::CIRCLE, still, false, at(530)), (vec![], button::CIRCLE));
        let sticks = button::L3 | button::R3;
        assert_eq!(h.next(button::L3, still, false, at(600)), (vec![], button::L3));
        assert_eq!(h.next(sticks, still, false, at(610)), (vec![Input::Figures], 0));
        assert_eq!(h.next(sticks, still, false, at(620)), (vec![], 0));
    }

    #[test]
    fn the_file_may_lack_or_have_more() {
        let s: Settings = serde_json::from_str(r#"{ "volume": 40, "buttons": "xbox", "later": 1 }"#).expect("read");
        assert_eq!((s.volume, s.rate), (40, 60));
        let text = serde_json::to_string(&s).expect("written");
        assert_eq!(serde_json::from_str::<Settings>(&text).expect("read"), s);
    }
}
