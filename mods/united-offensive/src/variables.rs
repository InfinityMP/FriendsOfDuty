//! Variables of the console that scripts make "server info" are sent to every player in places of their own, so that
//! the menus show the match's settings. The console's game has 64 of those places and stops when they run out; United
//! Offensive's scripts make 83 such variables, most of them for its own menus, which are not used here. Only those the
//! console's menus read are sent. The others are kept as plain variables, with the same first values.

use fod_plugin::{Game, Script, ScriptType};

/// What the console's menus read: the weapons a player may choose, a match's limits, and what may be voted on.
const READ_BY_MENUS: [&str; 45] = [
    "scr_layoutimage",
    "ui_allow_bar",
    "ui_allow_bren",
    "ui_allow_enfield",
    "ui_allow_fg42",
    "ui_allow_kar98k",
    "ui_allow_kar98ksniper",
    "ui_allow_m1carbine",
    "ui_allow_m1garand",
    "ui_allow_mp40",
    "ui_allow_mp44",
    "ui_allow_nagant",
    "ui_allow_nagantsniper",
    "ui_allow_panzerfaust",
    "ui_allow_ppsh",
    "ui_allow_springfield",
    "ui_allow_sten",
    "ui_allow_thompson",
    "ui_allowvote",
    "ui_allowvotekick",
    "ui_allowvotemap",
    "ui_allowvotemaprestart",
    "ui_allowvotemaprotate",
    "ui_allowvotetempbanuser",
    "ui_allowvotetypemap",
    "ui_bel_scorelimit",
    "ui_bel_timelimit",
    "ui_dm_scorelimit",
    "ui_dm_timelimit",
    "ui_friendlyfire",
    "ui_hostname",
    "ui_hq_scorelimit",
    "ui_hq_timelimit",
    "ui_hqt_scorelimit",
    "ui_hqt_timelimit",
    "ui_killcam",
    "ui_motd",
    "ui_re_roundlimit",
    "ui_re_scorelimit",
    "ui_re_timelimit",
    "ui_sd_roundlimit",
    "ui_sd_scorelimit",
    "ui_sd_timelimit",
    "ui_tdm_scorelimit",
    "ui_tdm_timelimit",
];

pub fn add(game: Game) -> Result<(), String> {
    let theirs = game.address("function.makecvarserverinfo");
    let added = theirs != 0 && game.script_function("makecvarserverinfo", move |s| make(game, s, theirs));
    match added {
        true => Ok(()),
        false => Err("the game's makecvarserverinfo could not be changed".into()),
    }
}

/// `makecvarserverinfo(name, first value)`.
fn make(game: Game, s: &Script, theirs: u32) {
    let name = s.text(0);
    if READ_BY_MENUS.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
        // The game's own reads what the script gave it, which is still there.
        game.call(theirs, &[]);
        return;
    }
    let first = match s.kind(1) {
        k if k == ScriptType::Int as u32 => s.int(1).to_string(),
        k if k == ScriptType::Float as u32 => s.float(1).to_string(),
        _ => s.text(1),
    };
    if game.variable_text(&name).is_empty() {
        game.set_variable(&name, &first);
    }
}
