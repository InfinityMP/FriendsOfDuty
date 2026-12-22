//! United Offensive's menus that its scripts open were made for a computer's keys and mouse. They become the console's
//! kind: chosen with a controller, as its own are.
//!
//! - What is done at any key is left out: the console's reader of menus does not know it, and a menu it cannot read is
//!   not there when it is opened. They close with their own button, as the console's do, and with the key that goes
//!   back.
//! - The weapon menus lose the row of tabs at their top, which a controller would reach before the guns. What the tabs
//!   did is in the console's menu of a match, which going back opens. What has the focus is shown in the console's
//!   colour, and the buttons that choose and go back are told at the bottom.
//! - Each tells the console's game while it is open, as the console's menus do.

use fod_plugin::Game;

/// Those that tell of the server, one for each way to play.
const SERVER: [&str; 9] = ["bas", "bel", "ctf", "dm", "dom", "hq", "re", "sd", "tdm"];
/// Those to choose a gun in, one for each side or pair of sides.
const WEAPONS: [&str; 7] =
    ["american", "americangerman", "british", "britishgerman", "german", "russian", "russiangerman"];

/// What tells which buttons choose and go back, as the console's own menus do.
const HINTS: &str = "
\t\titemDef
\t\t{
\t\t\tname\t\t\t\"fod_hint_select\"
\t\t\tvisible\t\t\t1
\t\t\trect\t\t\t15 250 75 25
\t\t\torigin\t\t\tORIGIN_MENUWINDOW
\t\t\ttext\t\t\t\"@NEXTGEN_MENUSELECT\"
\t\t\ttextfont\t\tUI_FONT_NORMAL
\t\t\ttextscale\t\t.24
\t\t\ttextaligny\t\t24
\t\t\tdecoration
\t\t}
\t\titemDef
\t\t{
\t\t\tname\t\t\t\"fod_hint_back\"
\t\t\tvisible\t\t\t1
\t\t\trect\t\t\t110 250 75 25
\t\t\torigin\t\t\tORIGIN_MENUWINDOW
\t\t\ttext\t\t\t\"@NEXTGEN_MENUBACK\"
\t\t\ttextfont\t\tUI_FONT_NORMAL
\t\t\ttextscale\t\t.24
\t\t\ttextaligny\t\t24
\t\t\tdecoration
\t\t}
";

pub fn adapt(game: Game) -> Result<(), String> {
    let server = SERVER.map(|w| (format!("ui_mp/scriptmenus/serverinfo_{w}.menu"), false));
    let weapons = WEAPONS.map(|w| (format!("ui_mp/scriptmenus/weapon_{w}.menu"), true));
    for (file, guns) in server.into_iter().chain(weapons) {
        let Some(theirs) = game.read_file(&file) else { continue };
        let theirs = String::from_utf8_lossy(&theirs);
        let ours = if guns { for_guns(&theirs) } else { for_the_server(&theirs) };
        if !game.replace_file(&file, ours.as_bytes()) {
            return Err(format!("{file} could not be changed"));
        }
    }
    Ok(())
}

fn for_the_server(text: &str) -> String {
    shown(&left_out(text, "onAnyKey"))
}

fn for_guns(text: &str) -> String {
    let mut text = without_items(text, "ORIGIN_MENUTABS");
    if let Some(end) = items(&text).last().map(|&(_, end)| end) {
        text.insert_str(end, &HINTS.replace('\n', newline(&text)));
    }
    text = in_block(&text, "onEsc", "", "\t\t\topen multi_ingame_main;");
    if let Some(at) = word(&text, "onEsc") {
        let line = text[..at].rfind('\n').map_or(0, |n| n + 1);
        text.insert_str(line, &format!("\t\tfocusColor\t\tUI_FOCUS_COLOR{}", newline(&text)));
    }
    shown(&text)
}

/// Tells the game while the menu is open.
fn shown(text: &str) -> String {
    let text = in_block(text, "onOpen", "\t\t\tsetcvar multiIngameUI_displayed \"1\";", "");
    in_block(&text, "onClose", "\t\t\tsetcvar multiIngameUI_displayed \"0\";", "")
}

fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Where `word` is first written alone, outside of what is written after `//`.
fn word(text: &str, word: &str) -> Option<usize> {
    words(text, word).next()
}

fn words<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let small = text.to_ascii_lowercase();
    let word = word.to_ascii_lowercase();
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let found: Vec<usize> = small
        .match_indices(&word)
        .map(|(at, _)| at)
        .filter(|&at| {
            let ends = at + word.len();
            let line = &small[small[..at].rfind('\n').map_or(0, |n| n + 1)..at];
            !small[..at].ends_with(is_name) && !small[ends..].starts_with(is_name) && !line.contains("//")
        })
        .collect();
    found.into_iter()
}

/// The block that the word at `at` is followed by: where its `{` is, and where it has ended.
fn block(text: &str, at: usize) -> Option<(usize, usize)> {
    let open = text[at..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map(|o| at + o)?;
    let open = text[open..].find(|c: char| !c.is_whitespace()).map(|o| open + o)?;
    if !text[open..].starts_with('{') {
        return None;
    }
    let mut depth = 0;
    let end = text[open..].char_indices().find_map(|(n, c)| {
        depth += match c {
            '{' => 1,
            '}' => -1,
            _ => 0,
        };
        (depth == 0).then_some(open + n + 1)
    });
    Some((open, end.unwrap_or(text.len())))
}

/// `first` put at the start of the block of the first `word`, and `last` at its end, each on a line of its own.
fn in_block(text: &str, word: &str, first: &str, last: &str) -> String {
    let Some((open, end)) = self::word(text, word).and_then(|at| block(text, at)) else { return text.to_string() };
    let nl = newline(text);
    let close = end - 1;
    let before = text[..close].trim_end_matches([' ', '\t']).len();
    let mut out = String::with_capacity(text.len() + first.len() + last.len() + 8);
    out += &text[..=open];
    if !first.is_empty() {
        out += nl;
        out += first;
    }
    out += &text[open + 1..before];
    if !last.is_empty() {
        out += last;
        out += nl;
    }
    out += &text[before..];
    out
}

/// Every item: where it begins and where it has ended.
fn items(text: &str) -> Vec<(usize, usize)> {
    words(text, "itemDef").filter_map(|at| block(text, at).map(|(_, end)| (at, end))).collect()
}

fn without_items(text: &str, saying: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, end) in items(text).into_iter().filter(|&(at, end)| word(&text[at..end], saying).is_some()) {
        out += &text[from..at];
        from = end;
    }
    out + &text[from..]
}

/// The text without what `word` says, from the word to the end of its block.
fn left_out(text: &str, word: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, end) in words(text, word).filter_map(|at| block(text, at).map(|(_, end)| (at, end))) {
        if at >= from {
            out += &text[from..at];
            from = end;
        }
    }
    out + &text[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_done_at_any_key_is_left_out() {
        let theirs = "\t\tonEsc\r\n\t\t{\r\n\t\t\tclose a;\r\n\t\t}\r\n\t\tonAnyKey\r\n\t\t{\r\n\t\t\tscriptMenuResponse \"close\";\r\n\
            \t\t\tclose a;\r\n\t\t}\r\n// onAnyKey { kept }\r\n\t\tmyOnAnyKeys { kept }\r\n";
        let ours = "\t\tonEsc\r\n\t\t{\r\n\t\t\tclose a;\r\n\t\t}\r\n\t\t\r\n// onAnyKey { kept }\r\n\t\tmyOnAnyKeys { kept }\r\n";
        assert_eq!(left_out(theirs, "onAnyKey"), ours);
    }

    #[test]
    fn a_weapon_menu_for_a_controller() {
        let theirs = "{\n\tmenuDef\n\t{\n\t\tname \"weapon_x\"\n\t\tonEsc\n\t\t{\n\t\t\tclose weapon_x;\n\t\t}\n\
            \t\tonOpen\n\t\t{\n\t\t\tshow a;\n\t\t}\n\t\tonClose\n\t\t{\n\t\t\thide a;\n\t\t}\n\
            \t\titemDef\n\t\t{\n\t\t\tname \"tab\"\n\t\t\torigin ORIGIN_MENUTABS\n\t\t\taction { open main; }\n\t\t}\n\
            \t\titemDef\n\t\t{\n\t\t\tname \"gun\"\n\t\t\torigin ORIGIN_MENUWINDOW\n\t\t}\n\t}\n}\n";
        let ours = for_guns(theirs);
        assert!(!ours.contains("ORIGIN_MENUTABS") && !ours.contains("open main;"), "{ours}");
        assert!(ours.contains("\t\tfocusColor\t\tUI_FOCUS_COLOR\n\t\tonEsc\n"), "{ours}");
        assert!(ours.contains("\t\t\tclose weapon_x;\n\t\t\topen multi_ingame_main;\n\t\t}"), "{ours}");
        assert!(ours.contains("\t\t{\n\t\t\tsetcvar multiIngameUI_displayed \"1\";\n\t\t\tshow a;"), "{ours}");
        assert!(ours.contains("\t\t{\n\t\t\tsetcvar multiIngameUI_displayed \"0\";\n\t\t\thide a;"), "{ours}");
        let gun = ours.find("\"gun\"").unwrap();
        let hint = ours.find("fod_hint_select").unwrap();
        assert!(gun < hint && hint < ours.rfind("\t}\n}").unwrap(), "{ours}");
        assert_eq!(ours.matches('{').count(), ours.matches('}').count());
    }
}
