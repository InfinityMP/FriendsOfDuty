//! Playing online on any network that has a `netplay.h` plugin. This mod knows none by name: it hands the game's rooms and
//! datagrams to the plugin it finds, and what the plugin says to the game.
//!
//! The plugin is the library that a launcher names in `NETPLAY_PROVIDER`, or one in this mod's folder `provider`. Without
//! one, or while the plugin has nothing to offer (nobody is signed in), the game plays on the local network.

mod abi;
mod boards;
mod scoreboard;

use abi::*;
use boards::{Boards, KILLS, Question};
use fod_plugin::rooms::{Address, Inbound, Network, Provider, ROOM_HIDDEN, Room, ScoreAnswer, ScoreAsk};
use fod_plugin::{Align, Color, Game, Level, NOBODY as EVERYBODY, StateField, events};
use scoreboard::{Board, Gathering};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const VARIABLE: &str = "NETPLAY_PROVIDER";
/// The id of the mode that is United Offensive.
const UNITED_OFFENSIVE: &str = "united-offensive";
/// How long the game waits at a room's door, in milliseconds: a network may have to find a path first.
const PATIENCE: u32 = 20_000;
/// The most places a room of the game has.
const PLACES: u32 = 64;
/// The longest datagram taken from the plugin.
const DATAGRAM: usize = 16 * 1024;
/// What a room's description carries: this shape, the room's number, its flags, and the rest deflated.
const FORM: u8 = 1;
/// The most bytes of it (netplay.h), and the longest rest taken from one.
const DATA: usize = 200;
const REST: usize = 16 * 1024;
/// How long after the menus first show the game goes to a room chosen outside it.
const SETTLED: Duration = Duration::from_secs(4);
/// How long the player is shown a word on the menus.
const SHOWN: Duration = Duration::from_secs(8);
/// The game's `Cvar_VariableIntegerValue`.
const CVAR_INT: u32 = 0x8_7890;
/// Where the lobby asks it for `sv_maxclients`, to know whether enough players are ready for a Ranked Match to begin:
/// half of them must be. Each is the address after the call.
const RANKED_READY: [u32; 3] = [0x18_EAF0, 0x18_ECB4, 0x18_ECDC];
/// How many ready players a Ranked Match begins with, where the game asked for four of eight.
const RANKED_LEAST: i64 = 2;
/// How players move once a match is over and its scoreboard final (the game's `PM_INTERMISSION`).
const INTERMISSION: i32 = 5;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', " ")).unwrap_or_default()
}

fn text(bytes: &[u8]) -> String {
    CStr::from_bytes_until_nul(bytes).map(|t| t.to_string_lossy().into_owned()).unwrap_or_default()
}

fn to_plugin(a: Address) -> NetplayAddress {
    NetplayAddress { ip: a.ip, port: a.port, zero: 0 }
}

fn to_game(a: NetplayAddress) -> Address {
    Address { ip: a.ip, port: a.port }
}

/// What others are told of a room, beside its owner's name and its places. None: it does not fit.
fn describe(room: &Room) -> Option<Vec<u8>> {
    let mut d = vec![FORM];
    d.extend(room.id.to_be_bytes());
    d.extend(room.flags.to_be_bytes());
    d.extend(miniz_oxide::deflate::compress_to_vec(&room.rest, 10));
    (d.len() <= DATA).then_some(d)
}

/// A room as the plugin found it. None: it is not one of this game's.
///
/// # Safety
/// The room's texts and bytes are there.
unsafe fn read(r: &NetplayRoom) -> Option<(Room, Address)> {
    if r.data.is_null() || r.name.is_null() {
        return None;
    }
    // SAFETY: the caller's promise.
    let (data, owner) = unsafe {
        (
            std::slice::from_raw_parts(r.data, r.data_size as usize),
            CStr::from_ptr(r.name).to_string_lossy().into_owned(),
        )
    };
    let (&[FORM], d) = data.split_first_chunk::<1>()? else { return None };
    let (id, d) = d.split_first_chunk::<8>()?;
    let (flags, d) = d.split_first_chunk::<4>()?;
    let rest = miniz_oxide::inflate::decompress_to_vec_with_limit(d, REST).ok()?;
    let (id, flags) = (u64::from_be_bytes(*id), u32::from_be_bytes(*flags));
    let room = Room { id, owner, players: r.players.min(PLACES), max: r.max_players.min(PLACES), flags, rest };
    Some((room, to_game(r.host)))
}

/// What the plugin calls. It lives as long as the program.
struct Heard {
    network: Network,
    /// Lines for the log, which the game's main thread writes.
    notes: Mutex<Vec<String>>,
    /// A room the player chose outside the game, until the game goes there.
    chosen: Mutex<Option<(Room, Address)>>,
    /// The longest description of a room so far.
    longest: AtomicUsize,
    /// Never locked while the plugin is called: it answers from inside.
    boards: Mutex<Boards>,
    /// A word for the player, and since when they see it.
    word: Mutex<Option<(&'static str, Option<Instant>)>>,
}

impl Heard {
    fn note(&self, line: &str) {
        let mut n = lock(&self.notes);
        if n.len() < 256 {
            n.push(line.into());
        }
    }
}

/// # Safety
/// `ctx` is the one in the game's table.
unsafe fn heard<'a>(ctx: *mut c_void) -> &'a Heard {
    // SAFETY: the caller's promise.
    unsafe { &*ctx.cast::<Heard>() }
}

/// # Safety
/// `rooms` has `count` rooms, or is null.
unsafe fn rooms<'a>(rooms: *const NetplayRoom, count: u32) -> impl Iterator<Item = &'a NetplayRoom> {
    // SAFETY: the caller's promise. A newer plugin's rooms may be longer than ours: each says how long it is.
    let step = if rooms.is_null() || count == 0 { 0 } else { unsafe { (*rooms).size as usize } };
    let count = if step < size_of::<NetplayRoom>() { 0 } else { count as usize };
    // SAFETY: as above.
    (0..count).map(move |n| unsafe { &*rooms.byte_add(n * step) })
}

// The plugin's side gives back `ctx` and what lives until the function returns, by the header.

unsafe extern "C" fn log(ctx: *mut c_void, line: *const c_char) {
    // SAFETY: as above.
    unsafe { heard(ctx).note(&CStr::from_ptr(line).to_string_lossy()) }
}

unsafe extern "C" fn rooms_found(ctx: *mut c_void, request: u32, all: *const NetplayRoom, count: u32) {
    // SAFETY: as above.
    unsafe {
        let found: Vec<_> =
            rooms(all, count).filter_map(|r| read(r)).filter(|r| r.0.flags & ROOM_HIDDEN == 0).collect();
        heard(ctx).network.found(request, &found);
    }
}

unsafe extern "C" fn join_room(ctx: *mut c_void, room: *const NetplayRoom) {
    // SAFETY: as above.
    let (h, room) = unsafe { (heard(ctx), rooms(room, 1).next().and_then(|r| read(r))) };
    match room {
        Some(r) => *lock(&h.chosen) = Some(r),
        // The game cannot enter a room it knows nothing about.
        None => h.note("the room the player chose is not there any more"),
    }
}

unsafe extern "C" fn join_failed(ctx: *mut c_void, host: NetplayAddress, why: u32) {
    // SAFETY: as above.
    unsafe { heard(ctx) }.network.unreachable(to_game(host), matches!(why, REFUSED | FULL | OTHER_VERSION));
}

unsafe extern "C" fn scores_found(ctx: *mut c_void, request: u32, rows: *const NetplayScore, count: u32, total: u32) {
    // SAFETY: as above. A newer plugin's rows may be longer than ours: each says how long it is.
    unsafe {
        let step = if rows.is_null() || count == 0 { 0 } else { (*rows).size as usize };
        let count = if step < size_of::<NetplayScore>() { 0 } else { count as usize };
        let all: Vec<NetplayScore> = (0..count).map(|n| *rows.byte_add(n * step)).collect();
        lock(&heard(ctx).boards).found(request, (!rows.is_null()).then_some(&all), total);
    }
}

unsafe extern "C" fn counted(ctx: *mut c_void, _: *const c_char, counts: c_int) {
    // SAFETY: as above.
    let h = unsafe { heard(ctx) };
    if counts == 1 {
        h.note("the match counts on the leaderboards");
    } else {
        h.note("the match does not count: its final score could not be confirmed");
        *lock(&h.word) = Some((boards::DID_NOT_COUNT, None));
    }
}

unsafe extern "C" fn send(ctx: *mut c_void, data: *const u8, length: u32, to: NetplayAddress) -> c_int {
    // SAFETY: as above.
    unsafe { heard(ctx).network.send(std::slice::from_raw_parts(data, length as usize), to_game(to)).into() }
}

/// The plugin's table. The header has it called from one thread at a time; the game has two.
struct Plugin(Mutex<&'static NetplayProvider>);
// SAFETY: the header lets the game call it from any thread, one at a time: the lock sees to that.
unsafe impl Send for Plugin {}
// SAFETY: as above.
unsafe impl Sync for Plugin {}

/// Calls a function of the plugin, if it has it.
macro_rules! ask {
    ($plugin:expr, $function:ident($($with:expr),*), $otherwise:expr) => {{
        let p = lock(&$plugin.0);
        match p.$function {
            // SAFETY: the plugin's own function, with its own `user` and what lives until it returns.
            Some(f) => unsafe { f(p.user, $($with),*) },
            None => $otherwise,
        }
    }};
}

struct Online {
    plugin: Plugin,
    heard: &'static Heard,
    /// The game's network is there, and has the plugin work.
    started: AtomicBool,
}

impl Online {
    /// The player who is signed in, if anybody is.
    fn player(&self) -> Option<NetplayPlayer> {
        let mut who = NOBODY;
        (ask!(self.plugin, player(&mut who), 0) == 1).then_some(who)
    }

    fn question(&self, q: Question) {
        if ask!(self.plugin, scores(q.request, KILLS.as_ptr(), q.which, q.first, q.count), 0) == 0 {
            lock(&self.heard.boards).none(q.request);
        }
    }

    /// The match the game records goes to the leaderboards as its host counted it. Every player's game does this, and
    /// a player's line counts when the others tell the same.
    fn report(&self, me: &str) {
        let board = lock(&self.heard.boards).recorded(me);
        let board = match board {
            Ok(b) => b,
            Err(why) => return self.heard.note(why),
        };
        let lines: Vec<NetplayScore> = board.lines.iter().map(|l| boards::result(l, me)).collect();
        let id = c(&board.id_text());
        self.heard
            .note(&format!("the match's final scoreboard goes to the leaderboards, as match {}", board.id_text()));
        ask!(self.plugin, report(KILLS.as_ptr(), id.as_ptr(), lines.as_ptr(), lines.len() as u32), ());
    }
}

const NOBODY: NetplayPlayer =
    NetplayPlayer { size: size_of::<NetplayPlayer>() as u32, proven: 0, name: [0; 48], id: [0; 64] };

impl Provider for Online {
    fn start(&self, port: u16) {
        self.started.store(true, Relaxed);
        ask!(self.plugin, start(port), ());
    }

    fn inbound(&self, data: &[u8], from: Address) -> Inbound {
        let (mut at, mut out, mut length) = (to_plugin(from), vec![0; DATAGRAM], 0);
        let (bytes, count) = (data.as_ptr(), data.len() as u32);
        let what =
            ask!(self.plugin, inbound(bytes, count, &mut at, out.as_mut_ptr(), DATAGRAM as u32, &mut length), PASS);
        match what {
            PASS => Inbound::Pass,
            REPLACED if length as usize <= DATAGRAM => {
                out.truncate(length as usize);
                Inbound::Give(out, to_game(at))
            }
            _ => Inbound::Taken,
        }
    }

    fn outbound(&self, data: &[u8], to: Address) -> bool {
        ask!(self.plugin, outbound(data.as_ptr(), data.len() as u32, to_plugin(to)), 0) == 1
    }

    fn tick(&self) {
        ask!(self.plugin, tick(), ());
    }

    fn search(&self, request: u32) -> bool {
        if let Some((room, at)) = lock(&self.heard.chosen).take() {
            return self.heard.network.chosen(request, &room, at);
        }
        ask!(self.plugin, search(request), 0) == 1
    }

    fn keeping(&self, room: Option<Room>) {
        let Some(room) = room else { return ask!(self.plugin, hosting(std::ptr::null()), ()) };
        let Some(data) = describe(&room) else {
            return self.heard.note("the game says more about this room than a network's list holds: nobody finds it");
        };
        // The real size is known only from the game: once for each longer one.
        if self.heard.longest.fetch_max(data.len(), Relaxed) < data.len() {
            self.heard.note(&format!("what the game says of its room takes {} of {DATA} bytes", data.len()));
        }
        let name = c(&room.owner);
        let told = NetplayRoom {
            size: size_of::<NetplayRoom>() as u32,
            players: room.players,
            max_players: room.max.clamp(1, PLACES),
            hidden: (room.flags & ROOM_HIDDEN != 0).into(),
            name: name.as_ptr(),
            data: data.as_ptr(),
            data_size: data.len() as u32,
            host: NetplayAddress::default(),
        };
        ask!(self.plugin, hosting(&told), ());
    }

    fn admit(&self, from: Address, name: &str) -> bool {
        let mut who = NOBODY;
        if ask!(self.plugin, admit(to_plugin(from), &mut who), 1) != 1 {
            return false;
        }
        // The name in the game is the one the network vouches for, whatever its letters' case.
        who.proven == 0 || text(&who.name).eq_ignore_ascii_case(name)
    }

    fn gone(&self, from: Address, kicked: bool) {
        ask!(self.plugin, left(to_plugin(from), kicked.into()), ());
    }

    /// The header has no list of friends, but its leaderboards know those who are on them: the ones the game wants. With
    /// no list at all the game takes the player for signed out, and says so with an error.
    fn friends(&self) -> Option<Vec<String>> {
        self.player()?;
        let (names, question) = lock(&self.heard.boards).friends();
        if let Some(q) = question {
            self.question(q);
        }
        Some(names)
    }

    /// With no answer at all the game takes the player for signed out, and says so with an error.
    fn score(&self, ask: ScoreAsk) -> Option<u32> {
        let me = self.player().map(|p| text(&p.name)).unwrap_or_default();
        // What the game records of the player's career goes nowhere: a match counts by its final scoreboard.
        if matches!(ask, ScoreAsk::Record { .. }) {
            self.report(&me);
        }
        let (ticket, question) = lock(&self.heard.boards).ask(ask, &me);
        if let Some(q) = question {
            self.question(q);
        }
        Some(ticket)
    }

    fn scored(&self, ticket: u32) -> Option<ScoreAnswer> {
        lock(&self.heard.boards).take(ticket)
    }

    fn invite(&self) -> bool {
        ask!(self.plugin, open_page(c"invite".as_ptr()), 0) == 1
    }
}

/// The plugin a launcher names, or the first in the mod's folder.
fn library(folder: &Path) -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(VARIABLE).filter(|v| !v.is_empty()) {
        return Some(named.into());
    }
    let end = std::env::consts::DLL_EXTENSION;
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder.join("provider")).ok()?.flatten().map(|e| e.path()).collect();
    all.retain(|p| p.extension().is_some_and(|e| e == end));
    all.sort();
    all.into_iter().next()
}

type Symbol = unsafe extern "C" fn(*const NetplayGame) -> *const NetplayProvider;

fn load(game: Game) -> Result<(), String> {
    let Some(path) = library(&game.folder()) else {
        game.log("no netplay plugin: the game plays on the local network");
        return Ok(());
    };
    let network = game.network().ok_or("this version of the game cannot carry its rooms on another network")?;
    let mode = if game.has_mod(UNITED_OFFENSIVE) { "uo" } else { "classic" };
    let build = c(&format!("{}+{mode}", env!("CARGO_PKG_VERSION")));
    let folder = game.data_folder();
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let data = c(&folder.to_string_lossy());
    let heard: &'static Heard = Box::leak(Box::new(Heard {
        network,
        notes: Mutex::default(),
        chosen: Mutex::default(),
        longest: AtomicUsize::new(0),
        boards: Mutex::default(),
        word: Mutex::default(),
    }));
    // The plugin may keep the table, so it stays, as its texts do.
    let table = Box::leak(Box::new(NetplayGame {
        size: size_of::<NetplayGame>() as u32,
        version: VERSION,
        ctx: std::ptr::from_ref(heard).cast_mut().cast(),
        id: c"friendsofduty".as_ptr(),
        build: build.into_raw(),
        shape: ROOMS,
        max_players: PLACES,
        data_folder: data.into_raw(),
        log: Some(log),
        player_changed: None,
        rooms_found: Some(rooms_found),
        join_room: Some(join_room),
        join_failed: Some(join_failed),
        send: Some(send),
        join_server: None,
        scores_found: Some(scores_found),
        counted: Some(counted),
    }));
    let wrong = |e: libloading::Error| format!("{}: {e}", path.display());
    // SAFETY: the player or their launcher put this program there to be run. It stays for as long as the game runs.
    let library = Box::leak(Box::new(unsafe { libloading::Library::new(&path) }.map_err(wrong)?));
    // SAFETY: the header's function, with the header's table.
    let plugin = unsafe { library.get::<Symbol>(b"netplay_provider\0").map_err(wrong)?(table).as_ref() };
    let plugin = plugin
        .filter(|p| p.version == VERSION && p.size as usize >= size_of::<NetplayProvider>())
        .ok_or_else(|| format!("{} cannot serve this game", path.display()))?;
    // SAFETY: a text of the plugin's, which stays.
    let name = if plugin.name.is_null() {
        "a plugin".into()
    } else {
        unsafe { CStr::from_ptr(plugin.name) }.to_string_lossy()
    };
    let online = Arc::new(Online { plugin: Plugin(Mutex::new(plugin)), heard, started: AtomicBool::new(false) });
    // The name others see is the one this player has there. The game takes it only now.
    match online.player().map(|p| text(&p.name)) {
        Some(player) if game.set_player_name(&player) => game.log(&format!("playing on {name} as {player}")),
        Some(player) => game.log_as(Level::Warning, &format!("\"{player}\" cannot be a name in this game")),
        None => game.log(&format!("playing on {name}, when a player signs in")),
    }
    if !game.provide(online.clone(), PATIENCE) {
        return Err("another mod carries the game's rooms already".into());
    }
    ranked(game);
    scoreboards(game, heard);
    game.after(events::FRAME, move |_| write(game, heard));
    game.after(events::MENU_DRAW, move |_| {
        // The game's network is there only from the first search or room on. Until then the plugin works here: the player
        // may have chosen a room outside the game.
        if !online.started.load(Relaxed) {
            online.tick();
        }
        write(game, heard);
        go(game, heard);
        show(game, heard);
    });
    Ok(())
}

/// Lets a Ranked Match begin once two players are ready. The game waits for half of the room's places, four of eight:
/// more than there may be on a network at one time, and leaderboards come only of ranked matches.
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

/// When a match is over, the host's game sends the final scoreboard to every player's, and each reports it when the game
/// records the match.
fn scoreboards(game: Game, heard: &'static Heard) {
    let ended = |board: Board| {
        heard.note(&format!("the match is over: a final scoreboard of {} players", board.lines.len()));
        lock(&heard.boards).ended(board);
    };
    // Whether this map's scoreboard went out.
    let sent = Rc::new(Cell::new(false));
    let s = sent.clone();
    game.after(events::MAP_START, move |_| s.set(false));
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
            scoreboard::name_ok(&l.name).then_some(l)
        };
        let playing = players.into_iter().filter(|&p| game.team(p) != "spectator");
        let lines = playing.filter_map(line_of).take(scoreboard::MOST_LINES).collect();
        let board = Board { id: scoreboard::new_id(), lines };
        if !board.parts().iter().all(|part| game.send_to_player(EVERYBODY, part)) {
            game.log_as(Level::Warning, "the match's final scoreboard did not reach every player");
        }
        ended(board);
    });
    let gathering = RefCell::new(Gathering::default());
    let hears = game.on_message(move |_, data| {
        // On the host, its own players' games send nothing of the kind.
        if !game.hosting()
            && let Some(board) = gathering.borrow_mut().take(data)
        {
            ended(board);
        }
    });
    if !hears {
        game.log_as(Level::Warning, "final scoreboards cannot be heard: matches will not count on the leaderboards");
    }
}

/// A word for the player, on the menus for a while.
fn show(game: Game, heard: &Heard) {
    let mut word = lock(&heard.word);
    let Some((text, since)) = &mut *word else { return };
    if since.get_or_insert_with(Instant::now).elapsed() < SHOWN {
        game.text(text, 634.0, 462.0, 10.0, Align::Right, Color::new(1.0, 0.85, 0.4, 1.0));
    } else {
        *word = None;
    }
}

fn write(game: Game, heard: &Heard) {
    for line in std::mem::take(&mut *lock(&heard.notes)) {
        game.log(&line);
    }
}

/// To the room the player chose outside the game, once the menus have settled: the game searches as for a Player Match,
/// and is shown that room alone.
fn go(game: Game, heard: &Heard) {
    static MENUS: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    static ASKED: Mutex<Option<u64>> = Mutex::new(None);
    if MENUS.get_or_init(Instant::now).elapsed() < SETTLED {
        return;
    }
    let Some(id) = lock(&heard.chosen).as_ref().map(|r| r.0.id) else { return };
    if lock(&ASKED).replace(id) != Some(id) {
        game.open_menu("alreadyinprog_popup");
        game.run("findandjoingame\n");
    }
}

fod_plugin::plugin!(load);

#[cfg(test)]
mod tests {
    use super::*;

    fn room(rest: Vec<u8>) -> Room {
        Room { id: 0x0123_4567_89AB_CDEF, owner: "Ann".into(), players: 3, max: 16, flags: 5, rest }
    }

    #[test]
    fn a_room_goes_through_its_description() {
        // As the game writes them: short texts in places much longer than they are.
        let mut rest = vec![0; 600];
        rest[..18].copy_from_slice(b"mp_carentan\0dm\0Ann");
        rest[300..305].copy_from_slice(b"\x01\x02\x03\x04\x05");
        let (one, name) = (room(rest), c("Ann"));
        let data = describe(&one).unwrap();
        let at = NetplayAddress { ip: [100, 65, 0, 0], port: 9, zero: 0 };
        let mut told = NetplayRoom {
            size: size_of::<NetplayRoom>() as u32,
            players: 3,
            max_players: 16,
            hidden: 0,
            name: name.as_ptr(),
            data: data.as_ptr(),
            data_size: data.len() as u32,
            host: at,
        };
        // SAFETY: what it points to lives here.
        unsafe {
            assert_eq!(read(&told), Some((one, to_game(at))));
            told.data_size -= 1;
            assert_eq!(read(&told), None, "damaged");
            told.data_size = 0;
            assert_eq!(read(&told), None, "nothing is known about it");
        }
        let noise: Vec<u8> = (0..400u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        assert!(describe(&room(noise)).is_none());
    }

    #[test]
    fn rooms_of_a_newer_plugin_are_longer() {
        #[repr(C)]
        struct Newer(NetplayRoom, u64);
        let one = |players| {
            let size = size_of::<Newer>() as u32;
            let host = NetplayAddress::default();
            let (name, data) = (c"x".as_ptr(), std::ptr::null());
            Newer(NetplayRoom { size, players, max_players: 4, hidden: 0, name, data, data_size: 0, host }, 7)
        };
        let all = [one(1), one(2), one(3)];
        // SAFETY: as above.
        let players: Vec<u32> = unsafe { rooms(all.as_ptr().cast(), 3) }.map(|r| r.players).collect();
        assert_eq!(players, [1, 2, 3]);
        // SAFETY: as above.
        assert_eq!(unsafe { rooms(std::ptr::null(), 3) }.count(), 0);
    }
}
