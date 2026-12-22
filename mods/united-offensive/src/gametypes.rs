//! United Offensive's ways to play, with the console's menu of a match: where a player goes back to, changes side or gun,
//! sees the map, changes options or leaves. The scripts name it and have it loaded with the others, and what it asks
//! is answered as the team menu's own asking: that menu changes gun and shows the map already.

use fod_plugin::Game;

const WAYS: [&str; 9] = ["bas", "bel", "ctf", "dm", "dom", "hq", "re", "sd", "tdm"];

/// After what, with the same indentation, what is added.
const ADDED: [(&str, &[&str]); 3] = [
    (
        "game[\"menu_callvote\"] = \"callvote\";",
        &[
            "game[\"menu_multi_ingame_main\"] = \"multi_ingame_main\";",
            "game[\"menu_multi_ingame_options\"] = \"multi_ingame_options\";",
        ],
    ),
    (
        "precacheMenu(game[\"menu_callvote\"]);",
        &["precacheMenu(game[\"menu_multi_ingame_main\"]);", "precacheMenu(game[\"menu_multi_ingame_options\"]);"],
    ),
    (
        "self waittill(\"menuresponse\", menu, response);",
        &[
            "",
            "// Friends of Duty: the console's menu of a match asks as the team menu does.",
            "if(menu == game[\"menu_multi_ingame_main\"])",
            "{",
            "\tif(response == \"team\")",
            "\t{",
            "\t\tself openMenu(game[\"menu_team\"]);",
            "\t\tcontinue;",
            "\t}",
            "\tmenu = game[\"menu_team\"];",
            "}",
        ],
    ),
];

/// Battle rank shows the player's rank beside where the compass is on a computer. On the console the compass is
/// there itself: the rank goes beside the figure of how the player stands, which is to the right of the compass.
const RANK: &str = "maps/mp/gametypes/_rank_gmi.gsc";
const RANK_PLACE: (&str, &str) = ("self.rank_hud_icon.x = 119;", "self.rank_hud_icon.x = 200;");

pub fn adapt(game: Game) -> Result<(), String> {
    if let Some(theirs) = game.read_file(RANK) {
        match moved(&String::from_utf8_lossy(&theirs), RANK_PLACE) {
            Some(ours) if game.replace_file(RANK, ours.as_bytes()) => {}
            Some(_) => return Err(format!("{RANK} could not be changed")),
            None => game.log(&format!("{RANK} is not as expected: the rank stays where it was")),
        }
    }
    for way in WAYS {
        let file = format!("maps/mp/gametypes/{way}.gsc");
        let Some(theirs) = game.read_file(&file) else { continue };
        let Some(ours) = with_the_menu(&String::from_utf8_lossy(&theirs)) else {
            game.log(&format!("{file} is not as expected: the console's menu of a match is not there in it"));
            continue;
        };
        if !game.replace_file(&file, ours.as_bytes()) {
            return Err(format!("{file} could not be changed"));
        }
    }
    Ok(())
}

/// The script with one line changed, if it is there once.
fn moved(text: &str, (from, to): (&str, &str)) -> Option<String> {
    (text.matches(from).count() == 1).then(|| text.replacen(from, to, 1))
}

/// The script with what is added, if every place it goes is there once.
fn with_the_menu(text: &str) -> Option<String> {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = text.to_string();
    for (after, lines) in ADDED {
        let mut found = text.match_indices(after).map(|(at, _)| at);
        let (Some(at), None) = (found.next(), found.next()) else { return None };
        let line = text[..at].rfind('\n').map_or(0, |n| n + 1);
        let indent = text[line..at].to_string();
        let more: String =
            lines.iter().map(|l| if l.is_empty() { nl.to_string() } else { format!("{nl}{indent}{l}") }).collect();
        text.insert_str(at + after.len(), &more);
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_is_named_loaded_and_answered() {
        let theirs = "\tgame[\"menu_callvote\"] = \"callvote\";\r\n\tprecacheMenu(game[\"menu_callvote\"]);\r\n\
            \t\tself waittill(\"menuresponse\", menu, response);\r\n";
        let ours = with_the_menu(theirs).unwrap();
        assert!(ours.contains(
            "\"callvote\";\r\n\tgame[\"menu_multi_ingame_main\"] = \"multi_ingame_main\";\r\n\tgame[\"menu_multi_"
        ));
        assert!(ours.contains("callvote\"]);\r\n\tprecacheMenu(game[\"menu_multi_ingame_main\"]);\r\n\tprecacheMenu"));
        assert!(ours.contains("response);\r\n\r\n\t\t// Friends of Duty"));
        assert!(ours.contains(
            "\r\n\t\t\t\tself openMenu(game[\"menu_team\"]);\r\n\t\t\t\tcontinue;\r\n\t\t\t}\r\n\t\t\tmenu = "
        ));
        assert_eq!(ours.matches('{').count(), ours.matches('}').count());
        assert!(with_the_menu("precacheMenu(game[\"menu_callvote\"]);").is_none(), "not all places are there");
    }

    #[test]
    fn the_rank_moves_once() {
        let theirs = "\tself.rank_hud_icon.x = 119;\r\n\tself.rank_hud_icon.y = 405;\r\n";
        assert_eq!(
            moved(theirs, RANK_PLACE).unwrap(),
            "\tself.rank_hud_icon.x = 200;\r\n\tself.rank_hud_icon.y = 405;\r\n"
        );
        assert!(moved("", RANK_PLACE).is_none());
        assert!(moved(&theirs.repeat(2), RANK_PLACE).is_none());
    }
}
