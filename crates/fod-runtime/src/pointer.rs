//! The mouse in the game's menus.
//!
//! The console's version of the menus kept the rectangle of every item, but not the code that looks where the mouse is.
//! So we look, and let the game itself move the choice there, as if the controller had: with its sounds and all that
//! hangs on it. A click is then the controller's button for that item.

use crate::game::call;
use crate::guest::{read, text as text_at, write};
use crate::kernel::lock;
use fod_ppu::cpu::Cpu;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU16, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// How many menus are open, and where each of them is.
const OPEN: u32 = 0x206_E254;
const STACK: u32 = 0x221_3C84;
/// Moves the choice to the next or the previous item that can have it.
const NEXT: u32 = 0x202_8370;
const PREVIOUS: u32 = 0x202_83D8;
/// Whether a setting lets an item be used (1) or seen (4).
const ALLOWED: u32 = 0x202_5DD0;
/// Which of the game's modules runs, and which one the menus are: the main program asks when a module calls it.
const RUNNING: u32 = 0x9C_4730;
const MENUS: u32 = 0x16E_10F8;
/// Where the menus' module keeps what its R2 is: the second word of any of its functions' descriptors.
const TOC: u32 = 0x204_D920;

/// In a menu and in an item alike.
const FLAGS: u32 = 72;
const FOCUS: u32 = 2;
const VISIBLE: u32 = 4;
const DECORATION: u32 = 0x10;
/// In a menu.
const COUNT: u32 = 192;
const CHOSEN: u32 = 200;
const ITEMS: u32 = 1296;
/// In an item.
const KIND: u32 = 200;
const TEXT: u32 = 236;
const SETTINGS: u32 = 292;

const CROSS: u16 = 0x4000;

struct Mouse {
    /// In the menus' own measure, 640 by 480.
    at: Option<(f32, f32)>,
    moved: bool,
    /// Its button, going down and up.
    clicks: VecDeque<(bool, Instant)>,
}

static MOUSE: Mutex<Mouse> = Mutex::new(Mouse { at: None, moved: false, clicks: VecDeque::new() });
/// What the mouse holds down on the controller.
static HELD: AtomicU16 = AtomicU16::new(0);

/// The mouse is over this place of the picture, from 0 to 1 each way.
pub fn point(x: f64, y: f64) {
    let at = Some((x as f32 * 640.0, y as f32 * 480.0));
    let mut m = lock(&MOUSE);
    m.moved |= m.at != at;
    m.at = at;
}

/// Its button went down or up in a menu.
pub fn click(down: bool) {
    lock(&MOUSE).clicks.push_back((down, Instant::now()));
}

/// The buttons it holds down, as the controller has them.
pub(crate) fn held() -> u16 {
    HELD.load(Relaxed)
}

/// Once for each of the game's turns.
pub(crate) fn turn(c: &mut Cpu, menus: bool) {
    let (at, moved, click) = {
        let mut m = lock(&MOUSE);
        (m.at, std::mem::take(&mut m.moved), m.clicks.pop_front())
    };
    // While a map loads there are no turns, and what was clicked then was meant for something that is gone.
    let click = click.filter(|c| !c.0 || c.1.elapsed() < Duration::from_millis(300)).map(|c| c.0);
    if click == Some(false) {
        HELD.store(0, Relaxed);
    }
    if !menus || !(moved || click == Some(true)) {
        return;
    }
    let before = read::<u32>(RUNNING);
    write(RUNNING, read::<u32>(MENUS));
    let over = at.map_or(CROSS, |at| look(c, at));
    write(RUNNING, before);
    if click == Some(true) {
        HELD.store(over, Relaxed);
    }
}

#[derive(Clone, Copy)]
struct Item {
    number: u32,
    at: u32,
    place: [f32; 4],
    kind: u32,
    decoration: bool,
}

/// Rows of a list begin at the same place, but some of the game's are narrower than their own text. All get the widest.
fn even(items: &mut [Item]) {
    let rows: Vec<_> = items.iter().map(|i| (i.place[0], i.place[2])).collect();
    for i in items.iter_mut().filter(|i| i.place[3] < 40.0) {
        i.place[2] = rows.iter().filter(|r| r.0 == i.place[0]).fold(i.place[2], |w, r| w.max(r.1));
    }
}

impl Item {
    fn read(menu: u32, number: u32) -> Option<Self> {
        let word = read::<u32>;
        let at = word(menu + ITEMS + number * 4);
        let flags = if at == 0 { 0 } else { word(at + FLAGS) };
        (flags & VISIBLE != 0).then(|| Self {
            number,
            at,
            place: [0, 4, 8, 12].map(|o| f32::from_bits(word(at + o))),
            kind: word(at + KIND),
            decoration: flags & DECORATION != 0,
        })
    }

    /// Whether the choice can be on it: text and pictures cannot.
    fn usable(&self) -> bool {
        !self.decoration && !matches!(self.kind, 0 | 8)
    }

    fn covers(&self, (x, y): (f32, f32)) -> bool {
        let [left, top, width, height] = self.place;
        x >= left && x < left + width && y >= top && y < top + height
    }

    /// The setting this item depends on, if any, lets it be used and seen.
    fn allowed(&self, c: &mut Cpu, toc: u32) -> bool {
        let needs = read::<u32>(self.at + SETTINGS);
        [(3, 1), (0xC, 4)]
            .into_iter()
            .all(|(some, which)| needs & some == 0 || call(c, ALLOWED, toc, &[self.at.into(), which]) as u32 != 0)
    }
}

/// Texts such as "[~B] Back" name the button they are about, by its name on another console.
fn hint(text: &str) -> u16 {
    match text.split_once("[~").and_then(|t| t.1.chars().next()) {
        Some('A') => 0x4000,
        Some('B') => 0x2000,
        Some('X') => 0x8000,
        Some('Y') => 0x1000,
        _ => 0,
    }
}

/// Chooses what is at this place, and says which button a click there is.
fn look(c: &mut Cpu, at: (f32, f32)) -> u16 {
    let word = read::<u32>;
    let items = |menu| (0..word(menu + COUNT).min(256)).filter_map(move |n| Item::read(menu, n));
    let open: Vec<_> = (0..word(OPEN).min(64)).rev().map(|n| word(STACK + n * 4)).filter(|&m| m != 0).collect();
    let has = |m: u32, flags| word(m + FLAGS) & flags == flags;
    let Some(&menu) = open.iter().find(|&&m| has(m, FOCUS | VISIBLE)) else { return 0 };
    let toc = word(TOC);
    // The hints may belong to a menu this one opened from.
    for i in open.iter().filter(|&&m| has(m, VISIBLE)).flat_map(|&m| items(m)).filter(|i| !i.usable() && i.covers(at)) {
        let text = word(i.at + TEXT);
        let button = if text == 0 { 0 } else { hint(&text_at(text)) };
        if button != 0 && i.allowed(c, toc) {
            return button;
        }
    }
    let mut items: Vec<_> = items(menu).filter(Item::usable).collect();
    even(&mut items);
    items.retain(|i| i.covers(at));
    // The smallest first: some menus have an item over all of the picture behind the others.
    items.sort_by(|a, b| (a.place[2] * a.place[3]).total_cmp(&(b.place[2] * b.place[3])));
    for i in items {
        if word(menu + CHOSEN) == i.number && word(i.at + FLAGS) & FOCUS != 0 {
            return CROSS;
        }
        if !i.allowed(c, toc) {
            continue;
        }
        let (from, step) = if i.number == 0 { (1, PREVIOUS) } else { (i.number - 1, NEXT) };
        write(menu + CHOSEN, from);
        call(c, step, toc, &[menu.into()]);
        return if word(menu + CHOSEN) == i.number { CROSS } else { 0 };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: u32, place: [f32; 4]) -> Item {
        Item { number: 0, at: 0, place, kind, decoration: false }
    }

    #[test]
    fn rows_of_a_list_are_as_wide_as_the_widest() {
        let mut list = [
            item(1, [385.0, 185.0, 250.0, 15.0]),
            item(1, [385.0, 205.0, 80.0, 15.0]),
            item(1, [10.0, 0.0, 30.0, 15.0]),
        ];
        assert!(!list[1].covers((500.0, 210.0)));
        even(&mut list);
        assert!(list[1].covers((500.0, 210.0)) && !list[1].covers((500.0, 220.0)));
        assert_eq!(list[2].place[2], 30.0);
    }

    #[test]
    fn hints_name_their_button() {
        assert_eq!([hint("[~A] Select"), hint("Press [~B]"), hint("Settings"), hint("[~")], [0x4000, 0x2000, 0, 0]);
    }
}
