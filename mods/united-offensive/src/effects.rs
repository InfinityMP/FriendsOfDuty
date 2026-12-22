//! What is shown where something hits. United Offensive tells bullets apart by the kind of gun, and has explosions of
//! its own; the console knows small and large bullets, and stops at a kind it does not know. Its small bullets look as
//! those of submachine guns, and its large ones as those of rifles. United Offensive's own explosions are left out here:
//! they are shown in other ways.

use fod_plugin::Game;

const FILE: &str = "fx/gmi_impacts.csv";

/// What the console calls United Offensive's kinds.
const NAMED: [(&str, &str); 4] = [
    ("bullet_smg_normal", "bullet_small_normal"),
    ("bullet_smg_reflect", "bullet_small_reflect"),
    ("bullet_rifle_normal", "bullet_large_normal"),
    ("bullet_rifle_reflect", "bullet_large_reflect"),
];

/// Every kind the console knows.
const KNOWN: [&str; 9] = [
    "bullet_small_normal",
    "bullet_small_reflect",
    "bullet_large_normal",
    "bullet_large_reflect",
    "grenade_bounce",
    "grenade_explode",
    "rocket_explode",
    "molotov_explode_normal",
    "molotov_explode_reflect",
];

pub fn adapt(game: Game) -> Result<(), String> {
    let theirs = game.read_file(FILE).ok_or("United Offensive's effects of hits are not there")?;
    let ours = adapted(&String::from_utf8_lossy(&theirs));
    match game.replace_file(FILE, ours.as_bytes()) {
        true => Ok(()),
        false => Err("United Offensive's effects of hits could not be changed".into()),
    }
}

fn adapted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (kind, rest) = line.split_once(',').unwrap_or((line, ""));
        let kind = kind.trim();
        if kind.is_empty() || kind.trim_start_matches('"').starts_with('#') {
            out += line;
        } else if let Some((_, ours)) = NAMED.iter().find(|(theirs, _)| theirs.eq_ignore_ascii_case(kind)) {
            out += &format!("{ours},{rest}");
        } else if KNOWN.iter().any(|k| k.eq_ignore_ascii_case(kind)) {
            out += line;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_the_console_s_names() {
        let theirs = "# The impact type is one of: a, b\r\n\"# quoted\",,\r\n,,\r\nbullet_smg_normal,dirt,fx\\a.efx\r\n\
            bullet_pistol_normal,dirt,fx\\b.efx\r\nmortar_explode,dirt,fx\\c.efx\r\nBULLET_RIFLE_REFLECT,metal,fx\\d.efx\r\n\
            grenade_bounce,dirt,fx\\e.efx";
        let ours = "# The impact type is one of: a, b\r\n\"# quoted\",,\r\n,,\r\nbullet_small_normal,dirt,fx\\a.efx\r\n\
            bullet_large_reflect,metal,fx\\d.efx\r\ngrenade_bounce,dirt,fx\\e.efx";
        assert_eq!(adapted(theirs), ours);
    }
}
