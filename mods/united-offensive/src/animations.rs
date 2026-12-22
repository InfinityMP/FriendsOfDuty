//! United Offensive's animations of players. The console's reader of them stops the game at a word it does not know,
//! so the parts for what the game does not have yet are left out: vehicles, binoculars, the flamethrower, and laying a
//! machine gun down. The light machine guns are of the console's class `mg` (weapons.rs), and their animations are
//! found by it.

use fod_plugin::Game;

const FILE: &str = "mp/playeranim.script";

/// Words of conditions, and names of sections, for what the game does not have yet.
const NOT_YET: [&str; 9] = [
    "vehicle",
    "vehicle_motion",
    "vehdriver",
    "vehgunner",
    "vehpassenger1",
    "spotter",
    "flamethrower",
    "lmg_deploy",
    "lmg_breakdown",
];

pub fn adapt(game: Game) -> Result<(), String> {
    let theirs = game.read_file(FILE).ok_or("United Offensive's animations of players are not there")?;
    let ours = adapted(&String::from_utf8_lossy(&theirs));
    match game.replace_file(FILE, ours.as_bytes()) {
        true => Ok(()),
        false => Err("United Offensive's animations of players could not be changed".into()),
    }
}

/// What a line says, without what is written after `//`.
fn code(line: &str) -> &str {
    line.split("//").next().unwrap_or("").trim()
}

fn not_yet(code: &str) -> bool {
    code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| NOT_YET.iter().any(|n| word.eq_ignore_ascii_case(n)))
}

fn adapted(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut n = 0;
    while n < lines.len() {
        let here = code(lines[n]);
        // The block a heading stands over.
        let block = (n + 1..lines.len()).find(|&k| !code(lines[k]).is_empty()).filter(|&k| code(lines[k]) == "{");
        if let Some(start) = block.filter(|_| here != "{" && here != "}" && not_yet(here)) {
            let mut depth = 0;
            n = start;
            while n < lines.len() {
                let c = code(lines[n]);
                depth += c.matches('{').count() as i32 - c.matches('}').count() as i32;
                n += 1;
                if depth <= 0 {
                    break;
                }
            }
            continue;
        }
        out += &lmg(lines[n]);
        n += 1;
    }
    out
}

/// `weaponclass lmg` as `weaponclass mg`. Not as `autofire`, which is `mg AND smg`: the submachine guns would be
/// held as the light machine guns, whose lines come first.
fn lmg(line: &str) -> String {
    let small = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let mut rest = 0;
    let mut from = 0;
    while let Some(at) = small[from..].find("weaponclass").map(|a| a + from) {
        let after = at + "weaponclass".len();
        let gap = small[after..].len() - small[after..].trim_start().len();
        let word = after + gap;
        let ends =
            small[word..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(small.len(), |e| e + word);
        if gap > 0 && &small[word..ends] == "lmg" {
            out += &line[rest..word];
            out += "mg";
            rest = ends;
        }
        from = ends.max(after);
    }
    out + &line[rest..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_there_yet_is_left_out() {
        let theirs = "STATE COMBAT\r\n{\r\n\tidle\r\n\t{\r\n\t\t// FLAK88\r\n\t\tmounted vehDriver, vehicle flak88\r\n\t\t{\r\n\
            \t\t\tboth standMG42_aim turretanim\r\n\t\t}\r\n\t\tWEAPONCLASS SPOTTER  // BINOCULARS\r\n\t\t{\r\n\t\t\tboth a\r\n\
            \t\t}\r\n\t\tweaponclass lmg, weapon_position ads\r\n\t\t{\r\n\t\t\tboth b\r\n\t\t}\r\n\t}\r\n}\r\nLMG_DEPLOY\r\n\
            {\r\n\tweapons x\r\n\t{\r\n\t\ttorso c\r\n\t}\r\n}\r\n";
        let ours = "STATE COMBAT\r\n{\r\n\tidle\r\n\t{\r\n\t\t// FLAK88\r\n\
            \t\tweaponclass mg, weapon_position ads\r\n\t\t{\r\n\t\t\tboth b\r\n\t\t}\r\n\t}\r\n}\r\n";
        assert_eq!(adapted(theirs), ours);
    }

    #[test]
    fn only_the_word_lmg_is_changed() {
        assert_eq!(
            lmg("WeaponClass LMG, weaponclass lmgx // weaponclass lmg"),
            "WeaponClass mg, weaponclass lmgx // weaponclass mg"
        );
        assert_eq!(lmg("weapons lmg"), "weapons lmg");
    }
}
