//! Infinity: playing Friends of Duty online. The base game plays on the local network; with this mod its rooms are
//! listed on Infinity's Beholder, players reach each other through any router (or Beholder's relay), every line is
//! encrypted, and every name is the player's Infinity gamertag, as the Identity Provider signed it.
//!
//! The player signs in once, in the Infinity Launcher; the mod reads that sign-in and never writes it.
//!
//! Built on NobodyPlaysLonelyNow by anarqz, https://github.com/InfinityMP/NobodyPlaysLonelyNow

pub mod account;
pub mod beholder;
pub mod http;
pub mod identity;
pub mod line;
pub mod listing;
pub mod online;
pub mod scoreboard;
pub mod token;

use fod_plugin::rooms::{Address, Network, Room};
use fod_plugin::{Align, Color, Game, Level, NOBODY, StateField, events};
use online::{FRIENDS_SHOWN, Online, Outside, Records};
use scoreboard::{Board, Gathering};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::net::SocketAddrV4;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// This game on Beholder.
pub const GAME: &str = "friendsofduty";
/// The Infinity Identity Provider.
pub const IDENTITY: &str = "https://id.anarqz.dev";
/// Its other public address: the same accounts and the same keys.
pub const IDENTITY_ALIAS: &str = "https://id.infinitymp.dev";
/// Another Identity Provider (one on this computer, for trying things).
const IDENTITY_VAR: &str = "INFINITY_IDENTITY";
/// Another Beholder.
const BEHOLDER_VAR: &str = "FOD_BEHOLDER";
/// Friends of Duty's leaderboards on Infinity (`fod-records`), and the setting for others ("off": none).
pub const RECORDS: &str = "https://friendsofduty.infinitymp.dev";
const RECORDS_VAR: &str = "FOD_RECORDS";
/// The room the Infinity Launcher asks the game to join, by its code.
const JOIN_VAR: &str = "FOD_INFINITY_JOIN";
/// The mod's menus, as the game reads them.
const MENUS: &str = "ui_mp/infinity.menu";
/// The id of the mode that is United Offensive.
const UNITED_OFFENSIVE: &str = "united-offensive";
const CREDIT: &str = "Built on NobodyPlaysLonelyNow by anarqz, https://github.com/InfinityMP/NobodyPlaysLonelyNow";
/// How long a word for the player stays on the menus.
const SHOWN: Duration = Duration::from_secs(8);
/// How long after the menus first show the Infinity Launcher's room is offered.
const LAUNCHER_AFTER: Duration = Duration::from_secs(4);
/// The game's `Cvar_VariableIntegerValue`.
const CVAR_INT: u32 = 0x8_7890;
/// Where the lobby asks it for `sv_maxclients`, to know whether enough players are ready for a Ranked Match to begin:
/// half of them must be. Each is the address after the call.
const RANKED_READY: [u32; 3] = [0x18_EAF0, 0x18_ECB4, 0x18_ECDC];
/// How many ready players a Ranked Match on Infinity begins with, where the game asked for four of eight.
const RANKED_LEAST: i64 = 2;
/// How players move once a match is over and its scoreboard final (the game's `PM_INTERMISSION`).
const INTERMISSION: i32 = 5;

/// An Identity Provider's address as the account store and the tokens are compared by: no trailing slash, no
/// `#identity` tag, lower case, and the official one under its first name.
pub fn canonical(address: &str) -> String {
    let a = address.trim();
    let a = a.strip_suffix("#identity").unwrap_or(a).trim_end_matches('/').to_ascii_lowercase();
    if a == IDENTITY_ALIAS { IDENTITY.to_string() } else { a }
}

/// Text from the network as the log may show it: no control characters, no edge spaces, at most `max` characters.
pub fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

/// Lines for the log, from any thread: the game's main thread writes them.
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// A word for the player, and since when it is shown: it may come while they play, and wait for the menus.
static STATUS: Mutex<Option<(String, Option<Instant>)>> = Mutex::new(None);

pub(crate) fn note(text: &str) {
    let mut n = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    if n.len() < 256 {
        n.push(text.to_string());
    }
}

/// Shows the player a word on the menus for a while; an empty one takes the last away.
pub(crate) fn status(text: &str) {
    let word = (!text.is_empty()).then(|| (text.to_string(), None));
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = word;
}

/// What a joiner's game must be to play in a room of ours.
fn build(version: &str) -> [u8; 32] {
    Sha256::new().chain_update(b"friends-of-duty/infinity\n").chain_update(version).finalize().into()
}

/// The world outside, as it really is: the game's network and Beholder's library.
struct Real {
    network: Network,
    version: String,
    folder: std::path::PathBuf,
    url: String,
}

fn address(a: SocketAddrV4) -> Address {
    Address { ip: a.ip().octets(), port: a.port() }
}

impl Outside for Real {
    fn start(&self) {
        if !beholder::start(&self.folder, &self.url) {
            note("Beholder's library could not start");
        }
    }
    fn send(&self, data: &[u8], to: SocketAddrV4) {
        self.network.send(data, address(to));
    }
    fn found(&self, request: u32, rooms: &[(Room, Address)]) {
        self.network.found(request, rooms);
    }
    fn chosen(&self, request: u32, room: &Room, at: Address) {
        if !self.network.chosen(request, room, at) {
            self.network.found(request, &[(room.clone(), at)]);
        }
    }
    fn unreachable(&self, at: Address, refused: bool) {
        self.network.unreachable(at, refused);
    }
    fn host(&self, name: &str, capacity: u32, meta: &str, port: u16) -> bool {
        beholder::host(GAME, name, &self.version, capacity, meta, port)
    }
    fn update(&self, players: u32, meta: Option<&str>) {
        beholder::update(players, meta);
    }
    fn unhost(&self) {
        beholder::unhost();
    }
    fn join(&self, room: &str, name: &str, port: u16) -> bool {
        beholder::join(GAME, room, &self.version, name, port)
    }
    fn refresh(&self) {
        beholder::refresh(GAME);
    }
    fn heard(&self, data: &[u8], from: SocketAddrV4) -> bool {
        beholder::heard(data, from.into())
    }
    fn news(&self) -> Vec<beholder::News> {
        beholder::to_send(|data, to| {
            if let std::net::SocketAddr::V4(to) = to {
                self.network.send(data, address(to));
            }
        });
        beholder::news()
    }
}

fn setting(name: &str, otherwise: &str) -> String {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| otherwise.into())
}

fn load(game: Game) -> Result<(), String> {
    let identity = canonical(&setting(IDENTITY_VAR, IDENTITY));
    let player = match account::load(&identity) {
        account::Lookup::SignedIn(a) => a,
        account::Lookup::SignedOut => return Err(identity::Trouble::SignedOut.words()),
        account::Lookup::Unreadable(why) => return Err(format!("the Infinity sign-in cannot be read: {why}")),
    };
    let network = game.network().ok_or("this version of the game cannot carry its rooms on another network")?;
    if !game.set_player_name(&player.name) {
        game.log_as(Level::Warning, "the game did not take the Infinity gamertag as the player's name");
    }
    let (mode, mode_name) = match game.has_mod(UNITED_OFFENSIVE) {
        true => (listing::UNITED_OFFENSIVE, "uo"),
        false => (listing::CLASSIC, "classic"),
    };
    // The version as the Infinity Launcher knows it: the mode is in each listing, and in what a joiner must be.
    let version = env!("CARGO_PKG_VERSION").to_string();
    let folder = game.data_folder();
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let url = setting(BEHOLDER_VAR, beholder_client::DEFAULT_URL);
    let outside = Arc::new(Real { network, version: version.clone(), folder, url });
    let http = http::Http::default();
    let session = Arc::new(identity::Session::new(http, &identity));
    let records = match setting(RECORDS_VAR, RECORDS) {
        off if off.eq_ignore_ascii_case("off") => None,
        url => Some(Records { url: url.trim_end_matches('/').into(), http: http::Http::default() }),
    };
    let keyring = token::Keyring::new(&identity);
    let built = build(&format!("{version}+{mode_name}"));
    let online = Arc::new(Online::new(&player.name, built, mode, outside, session, keyring, records));
    if !game.provide(online.clone(), online::PATIENCE) {
        return Err("another mod carries the game's rooms already".into());
    }
    game.log(&format!("playing online on Infinity as {}, version {version}, {mode_name}", player.name));
    menus(game, &online);
    ranked(game);
    scoreboards(game, &online);
    let join = std::env::var(JOIN_VAR).ok().and_then(|c| listing::read_code(&c));
    let joining = Arc::new(Mutex::new(join));
    game.after(events::FRAME, move |_| write_notes(game));
    game.after(events::MENU_DRAW, move |_| draw(game, &online, &joining));
    Ok(())
}

/// Lets a Ranked Match begin once two players are ready. The game waits for half of the room's places, four of eight:
/// more than there may be on Infinity at one time, and leaderboards come only of ranked matches.
fn ranked(game: Game) {
    let hooked = game.hook(CVAR_INT, 0, move |call| {
        // There it must be asked for that setting, or this is another build of the game.
        let asked = RANKED_READY.contains(&call.caller()) && game.text_at(call.int(0) as u32) == "sv_maxclients";
        call.next();
        if asked {
            call.set_result(call.result().min(2 * RANKED_LEAST));
        }
    });
    if !hooked {
        game.log_as(Level::Warning, "ranked matches still wait for half of the room");
    }
}

/// A match counts on the leaderboards when its players agree on it: when it is over, the host's game sends the final
/// scoreboard to every player's, and each reports it when the game records the match.
fn scoreboards(game: Game, online: &Arc<Online>) {
    // Whether this map's scoreboard went out.
    let sent = Rc::new(Cell::new(false));
    let s = sent.clone();
    game.after(events::MAP_START, move |_| s.set(false));
    let o = online.clone();
    game.after(events::SERVER_FRAME, move |_| {
        if sent.get() || !game.hosting() {
            return;
        }
        let players: Vec<_> = game.all_players().collect();
        let moving = |p| game.state(p).map(|s| s.int(StateField::MoveType));
        if !players.iter().any(|&p| moving(p) == Some(INTERMISSION)) {
            return;
        }
        sent.set(true);
        let number = |n: i32| n.clamp(0, i32::from(u16::MAX)) as u16;
        let line_of = |p| {
            let ((score, deaths), name) = (game.score(p)?, game.player_name(p));
            let l = scoreboard::Line { name, kills: number(score), deaths: number(deaths) };
            account::name_ok(&l.name).then_some(l)
        };
        let playing = players.into_iter().filter(|&p| game.team(p) != "spectator");
        let lines = playing.filter_map(line_of).take(scoreboard::MOST_LINES).collect();
        let board = Board { id: line::random(), lines };
        if !board.parts().iter().all(|part| game.send_to_player(NOBODY, part)) {
            game.log_as(Level::Warning, "the match's final scoreboard did not reach every player");
        }
        o.final_board(board);
    });
    let (gathering, o) = (RefCell::new(Gathering::default()), online.clone());
    let heard = game.on_message(move |_, data| {
        // On the host, its own players' games send nothing of the kind.
        if !game.hosting()
            && let Some(board) = gathering.borrow_mut().take(data)
        {
            o.final_board(board);
        }
    });
    if !heard {
        game.log_as(Level::Warning, "final scoreboards cannot be heard: matches will not count on the leaderboards");
    }
}

/// The invitation menus, and the commands their buttons run.
fn menus(game: Game, online: &Arc<Online>) {
    if !game.replace_file(MENUS, include_bytes!("../menus/infinity.menu")) || !game.add_menu_file(MENUS) {
        game.log_as(Level::Warning, "the invitation menus could not be added");
    }
    let shown: Arc<Mutex<Vec<String>>> = Arc::default();
    let (o, friends) = (online.clone(), shown.clone());
    game.command("infinity_invite", move |line| {
        let which = line.split_whitespace().nth(1).unwrap_or_default();
        let friends = friends.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match which.parse::<usize>().ok().and_then(|n| friends.get(n)) {
            Some(name) => o.send_invitation(vec![name.clone()]),
            None if which == "all" => o.send_invitation(Vec::new()),
            None => game.print("infinity_invite <number of a friend in the menu, or all>\n"),
        }
    });
    let o = online.clone();
    game.command("infinity_accept", move |_| {
        let code = game.variable_text("ui_infinity_invitation_code");
        if let Some(code) = listing::read_code(&code) {
            join(game, &o, &code);
        }
    });
    *INVITE_MENU.lock().unwrap_or_else(|e| e.into_inner()) = Some(shown);
}

/// The friends the invitation menu last showed, in its order.
static INVITE_MENU: Mutex<Option<Arc<Mutex<Vec<String>>>>> = Mutex::new(None);

/// Into the room with this code: the game searches as for a Player Match, and finds that room alone.
fn join(game: Game, online: &Online, code: &str) {
    note(&format!("joining room {code}"));
    online.choose(code);
    game.open_menu("alreadyinprog_popup");
    game.run("findandjoingame\n");
}

/// The lines for the log since the last time, on the game's main thread: in a match each frame, on the menus each
/// picture of them.
fn write_notes(game: Game) {
    for line in std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner())) {
        game.log(&line);
    }
}

/// On the menus: whose work this is built on, the last word for the player, the friends to invite, a friend's
/// invitation, and the room the Infinity Launcher wants the game in.
fn draw(game: Game, online: &Online, joining: &Mutex<Option<String>>) {
    online.on_menus();
    write_notes(game);
    if let Some(friends) = online.take_inviting() {
        let shown: Vec<String> = friends.into_iter().take(FRIENDS_SHOWN).collect();
        for n in 0..FRIENDS_SHOWN {
            game.set_variable(&format!("ui_infinity_friend{n}"), shown.get(n).map_or("", String::as_str));
        }
        game.set_variable("ui_infinity_friends", &shown.len().to_string());
        let title = if shown.is_empty() { "No friends on Infinity yet" } else { "Invite friends to this room" };
        game.set_variable("ui_infinity_friends_title", title);
        if let Some(menu) = INVITE_MENU.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            *menu.lock().unwrap_or_else(|e| e.into_inner()) = shown;
        }
        game.open_menu("infinity_friends");
    }
    // The Infinity Launcher's room, once the menus have settled, and as a friend's invitation would be: the player says
    // whether to join.
    static MENUS_SINCE: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let settled = MENUS_SINCE.get_or_init(Instant::now).elapsed() > LAUNCHER_AFTER;
    let launcher = if settled { joining.lock().unwrap_or_else(|e| e.into_inner()).take() } else { None };
    let asked = match launcher {
        Some(code) => Some((format!("Join room {code}, as the Infinity Launcher asks?"), code)),
        None => online.take_invitation().map(|i| (format!("{} invites you to play", i.from), i.code)),
    };
    if let Some((words, code)) = asked {
        game.set_variable("ui_infinity_invitation", &words);
        game.set_variable("ui_infinity_invitation_code", &code);
        game.open_menu("infinity_invite");
    }
    game.text(CREDIT, 634.0, 474.0, 8.0, Align::Right, Color::new(0.75, 0.75, 0.75, 0.8));
    let word = match &mut *STATUS.lock().unwrap_or_else(|e| e.into_inner()) {
        Some((text, since)) => (since.get_or_insert_with(Instant::now).elapsed() < SHOWN).then(|| text.clone()),
        None => None,
    };
    if let Some(text) = word {
        let shown = format!("Infinity: {text}");
        game.text(&shown, 634.0, 462.0, 10.0, Align::Right, Color::new(1.0, 0.85, 0.4, 1.0));
    }
}

fod_plugin::plugin!(load);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_identity_providers_compare_as_one() {
        assert_eq!(canonical(" https://ID.infinitymp.dev/#identity"), IDENTITY);
        assert_eq!(canonical("http://127.0.0.1:7999/"), "http://127.0.0.1:7999");
        assert_eq!(clean("  a\u{7}b  ", 10), "ab");
    }

    #[test]
    fn a_build_is_its_version_and_mode() {
        assert_ne!(build("0.1.0+classic"), build("0.1.0+uo"));
        assert_eq!(build("0.1.0+uo"), build("0.1.0+uo"));
    }
}
