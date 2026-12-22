//! Near and far recordings of one sound. United Offensive gives many sounds, guns above all, recordings for near and
//! for far, and says from which distance to which each is heard (`lod_min` and `lod_max`). The console's reader of sound
//! files does not know those columns, so it takes them all as variants and picks one at random: about half the shots
//! close by sounded muffled, as if from far away. Here the distances are read along with the files, and when such a
//! sound plays, a recording for how far away it is takes the place of the game's pick.

use fod_plugin::abi::FileRead;
use fod_plugin::{Game, events, text};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Of the game's sound aliases in memory.
const SIZE: u32 = 0x48;
const FILE: u32 = 4;
/// The menus, what is seen, and the match each have their own.
const SYSTEMS: u32 = 3;

/// One recording of a sound, and from which distance to which it is heard.
#[derive(Clone, Debug, PartialEq)]
struct Band {
    file: String,
    near: f32,
    far: f32,
}

/// By the sound's name, in small letters: those that have recordings for some distances only.
static BANDS: Mutex<BTreeMap<String, Vec<Band>>> = Mutex::new(BTreeMap::new());

/// Where the game keeps what is needed here.
#[derive(Clone, Copy)]
struct Places {
    listener: u32,
    lists: u32,
    counts: u32,
}

pub fn choose(game: Game) -> Result<(), String> {
    game.after(events::FILE_READ, read);
    let play = game.address("main.SND_PlaySoundAlias");
    let places = Places {
        listener: game.address("place.snd_listener_origin"),
        lists: game.address("place.snd_aliases"),
        counts: game.address("place.snd_alias_counts"),
    };
    let found = [play, places.listener, places.lists, places.counts].iter().all(|&a| a != 0);
    if !found || !game.hook(play, 0, move |c| play_hook(game, c, places)) {
        return Err("the game's sounds could not be watched".into());
    }
    Ok(())
}

fn read(e: &mut FileRead) {
    if e.data.is_null() {
        return;
    }
    // SAFETY: the game's own name for the file.
    let path = unsafe { text(e.path) }.to_ascii_lowercase();
    if !(path.starts_with("soundaliases/") && path.ends_with(".csv")) {
        return;
    }
    // SAFETY: the file's bytes, as long as the event lasts.
    let data = unsafe { std::slice::from_raw_parts(e.data, e.length as usize) };
    let found = bands(&String::from_utf8_lossy(data));
    if !found.is_empty() {
        BANDS.lock().unwrap_or_else(|e| e.into_inner()).extend(found);
    }
}

/// The sounds of a file that have recordings for some distances only.
fn bands(text: &str) -> BTreeMap<String, Vec<Band>> {
    let mut columns = None;
    let mut all: BTreeMap<String, Vec<Band>> = BTreeMap::new();
    for line in text.lines() {
        let cells = cells(line);
        let first = cells.first().map(|c| c.trim()).unwrap_or_default();
        if first.is_empty() || first.starts_with('#') {
            continue;
        }
        if first.eq_ignore_ascii_case("name") {
            let at = |name: &str| cells.iter().position(|c| c.trim().eq_ignore_ascii_case(name));
            columns = at("file").zip(at("lod_min")).zip(at("lod_max")).map(|((f, n), x)| (f, n, x));
            continue;
        }
        let Some((file, near, far)) = columns else { continue };
        let cell = |n: usize| cells.get(n).map(|c| c.trim()).unwrap_or_default();
        all.entry(first.to_ascii_lowercase()).or_default().push(Band {
            file: path(cell(file)),
            near: cell(near).parse().unwrap_or(0.0),
            far: cell(far).parse().unwrap_or(f32::INFINITY),
        });
    }
    all.retain(|_, b| b.iter().any(|b| b.near > 0.0 || b.far.is_finite()));
    all
}

/// The cells of a line of a CSV file, where a cell in quotes may hold commas.
fn cells(line: &str) -> Vec<String> {
    let (mut out, mut cell, mut quoted) = (Vec::new(), String::new(), false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    out.push(cell);
    out
}

fn path(file: &str) -> String {
    file.to_ascii_lowercase().replace('\\', "/")
}

fn play_hook(game: Game, c: &fod_plugin::Hooked, places: Places) {
    let (alias, origin) = (c.int(0) as u32, c.int(2) as u32);
    if alias != 0
        && let Some(better) = nearer(game, alias, origin, places)
    {
        c.set_int(0, better.into());
    }
    c.next();
}

/// Another of the sound's recordings, if the game's pick is not one for how far away it is.
fn nearer(game: Game, alias: u32, origin: u32, places: Places) -> Option<u32> {
    let name = game.u32_at(alias);
    let bands = BANDS.lock().unwrap_or_else(|e| e.into_inner());
    let bands = bands.get(&game.text_at(name).to_ascii_lowercase())?;
    let distance = if origin == 0 { 0.0 } else { apart(game, origin, places.listener) };
    let heard = |entry: u32| {
        let file = path(&game.text_at(game.u32_at(entry + FILE)));
        let band = bands.iter().find(|b| file.ends_with(&b.file) || b.file.ends_with(&file));
        band.is_none_or(|b| b.near <= distance && distance < b.far)
    };
    if heard(alias) {
        return None;
    }
    // The recordings of one sound lie side by side, and share the one name.
    let (first, end) = list(game, alias, places)?;
    let mut start = alias;
    while start >= first + SIZE && game.u32_at(start - SIZE) == name {
        start -= SIZE;
    }
    let mut stop = alias + SIZE;
    while stop < end && game.u32_at(stop) == name {
        stop += SIZE;
    }
    let fitting: Vec<u32> = (start..stop).step_by(SIZE as usize).filter(|&e| heard(e)).collect();
    (!fitting.is_empty()).then(|| fitting[next() as usize % fitting.len()])
}

/// How far a place is from where the sound is heard.
fn apart(game: Game, origin: u32, listener: u32) -> f32 {
    (0..3).map(|n| game.f32_at(origin + n * 4) - game.f32_at(listener + n * 4)).map(|d| d * d).sum::<f32>().sqrt()
}

/// The list of sound aliases this one is in: where it starts and ends.
fn list(game: Game, alias: u32, places: Places) -> Option<(u32, u32)> {
    (0..SYSTEMS).find_map(|s| {
        let first = game.u32_at(places.lists + s * 4);
        let end = first + game.u32_at(places.counts + s * 4) * SIZE;
        (first <= alias && alias < end).then_some((first, end))
    })
}

/// A number that changes at each call, to pick among recordings.
fn next() -> u32 {
    static STATE: AtomicU32 = AtomicU32::new(0x9E37_79B9);
    let mut x = STATE.load(Relaxed);
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    STATE.store(x, Relaxed);
    x
}

#[cfg(test)]
mod tests {
    use super::{Band, bands, cells};

    #[test]
    fn a_quoted_cell_keeps_its_commas() {
        assert_eq!(cells(r#"a,"b, c",d"#), ["a", "b, c", "d"]);
    }

    #[test]
    fn only_sounds_with_distances_are_kept() {
        let file = "# comment\n\
            name,sequence,file,vol_min,lod_min,lod_max\n\
            weap_sten_fire,1,weapons\\sten\\sten_01.wav,1,0,1800\n\
            weap_sten_fire,2,weapons/sten/sten_01_distant.wav,1,1800,8500\n\
            weap_click,1,weapons/click.wav,1,,\n";
        let found = bands(file);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["weap_sten_fire"]);
        assert_eq!(
            found["weap_sten_fire"],
            [
                Band { file: "weapons/sten/sten_01.wav".into(), near: 0.0, far: 1800.0 },
                Band { file: "weapons/sten/sten_01_distant.wav".into(), near: 1800.0, far: 8500.0 },
            ]
        );
    }

    #[test]
    fn files_without_distances_give_nothing() {
        assert!(bands("name,sequence,file\nhello,1,a.wav\n").is_empty());
    }
}
