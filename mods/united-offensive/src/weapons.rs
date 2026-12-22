//! Words in United Offensive's weapon files that the console's game does not know. Its reader stops the game at any of
//! them, so each is read as the nearest word it knows. What United Offensive meant is kept for what plays it.

use fod_plugin::Game;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

/// The kinds of word, as the reader numbers them.
const TYPE: i64 = 8;
const CLASS: i64 = 9;
const SLOT: i64 = 11;
const EXPLOSION: i64 = 13;

/// United Offensive's words, and the console's nearest.
const NEAREST: [(i64, &str, &str); 10] = [
    // Binoculars, and the flamethrower.
    (TYPE, "spotter", "bullet"),
    (TYPE, "gas", "bullet"),
    (CLASS, "spotter", "non-player"),
    (CLASS, "lmg", "mg"),
    (CLASS, "flamethrower", "mg"),
    // A slot of their own: out of the way, until the mode gives them one.
    (SLOT, "binocular", "none"),
    (SLOT, "satchel", "none"),
    (EXPLOSION, "artillery", "rocket"),
    (EXPLOSION, "tank", "rocket"),
    (EXPLOSION, "smoke", "grenade"),
];

/// What United Offensive meant, by weapon: the kind of word, and the word.
pub static MEANT: Mutex<BTreeMap<String, Vec<(i64, String)>>> = Mutex::new(BTreeMap::new());

/// Has the reader of the match and that of what is seen of it read United Offensive's words.
pub fn words(game: Game) -> Result<(), String> {
    for name in ["BG_ParseWeaponDefSpecificFieldType", "client.BG_ParseWeaponDefSpecificFieldType"] {
        let function = game.address(name);
        if function == 0 || !game.hook(function, 0, move |c| read(game, c)) {
            return Err(format!("the game's {name} could not be watched"));
        }
    }
    Ok(())
}

fn read(game: Game, c: &fod_plugin::Hooked) {
    // The console's words, in the game's memory once it runs.
    static OURS: OnceLock<Vec<u32>> = OnceLock::new();
    let (weapon, text, kind) = (c.int(0) as u32, c.int(1) as u32, c.int(2));
    let word = game.text_at(text);
    let theirs = NEAREST.iter().position(|&(k, theirs, _)| k == kind && word.eq_ignore_ascii_case(theirs));
    if let Some(n) = theirs {
        let ours = OURS.get_or_init(|| NEAREST.iter().map(|&(_, _, ours)| put_text(game, ours)).collect());
        c.set_int(1, ours[n].into());
        let name = game.text_at(game.u32_at(weapon + 4));
        let mut meant = MEANT.lock().unwrap_or_else(|e| e.into_inner());
        let list = meant.entry(name).or_default();
        if !list.iter().any(|(k, _)| *k == kind) {
            list.push((kind, word));
        }
    }
    c.next();
}

/// A text of ours in the game's memory, for good.
fn put_text(game: Game, text: &str) -> u32 {
    let at = game.room(text.len() as u32 + 1);
    text.bytes().zip(0..).for_each(|(b, n)| game.set_u8(at + n, b));
    at
}
