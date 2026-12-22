//! Rooms on Infinity, as the game's network.
//!
//! A room the game keeps is listed on Beholder, with the key of its door. A player who wants in gets a path to the host
//! from Beholder (through the routers, or through the relay), and says hello on it with a token from the Identity
//! Provider, which only the host can read. The host checks it, and the two have an encrypted line. What the game sends
//! to that player or room goes on the line; what comes on it is given to the game as from an address of our own making
//! (100.64.0.0/10). Nothing else reaches the game, and nothing leaves it in the clear.

use crate::beholder::News;
use crate::http::{Http, Method, QUICK};
use crate::identity::{Session, Trouble};
use crate::line::{self, Hello, Line, Papers, Refusal, RoomKey};
use crate::listing::Listed;
use crate::scoreboard::{self, Board};
use crate::token::{self, Bad, Keyring, Player};
use crate::{GAME, listing, note, status};
use fod_plugin::rooms::{Address, Inbound, Provider, ROOM_HIDDEN, Room, ScoreAnswer, ScoreAsk, ScoreRow};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::SocketAddrV4;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long the game waits at a room's door, in milliseconds: a path through the relay and a sign-in take longer than
/// the local network.
pub const PATIENCE: u32 = 20_000;
const HELLO_AGAIN: Duration = Duration::from_millis(250);
/// How long a joiner says hello before it gives up on the host.
const HELLO_FOR: Duration = Duration::from_secs(10);
/// A line on which nothing came this long is over.
const QUIET: Duration = Duration::from_secs(30);
/// How long a host takes hellos from an address Beholder told it of.
const INTRODUCED: Duration = Duration::from_secs(60);
/// The most addresses a host takes hellos from at once, and the most players on lines to it.
const DOOR: usize = 32;
const LINES: usize = 64;
/// Datagrams of the game's kept while the line to a room is made.
const WAITING: usize = 64;
/// How soon the Identity Provider's keys are asked for again.
const KEYS_AGAIN: Duration = Duration::from_secs(60);
/// The most places a room says it has on Infinity.
pub const CAPACITY: u32 = 64;
/// The port of the addresses we make up.
const PORT: u16 = 28960;
/// How often the Identity Provider is asked for invitations, and for the friends again.
const INVITATIONS_EVERY: Duration = Duration::from_secs(6);
const FRIENDS_AGAIN: Duration = Duration::from_secs(60);
/// How long a room the player chose is looked for.
const CHOSEN_FOR: Duration = Duration::from_secs(30);
/// Invitations kept for the player at once.
const INVITATIONS: usize = 8;
/// An answer of the leaderboards nobody took in this long is dropped.
const ABANDONED: Duration = Duration::from_secs(120);
/// How many friends the menu shows.
pub const FRIENDS_SHOWN: usize = 8;
/// How long after a match ends its final scoreboard may be reported: the game records the match ten seconds after.
const BOARD_FRESH: Duration = Duration::from_secs(120);
/// How often, and for how long, the leaderboards are asked what became of the player's line in a match.
const VERDICT_EVERY: Duration = Duration::from_secs(4);
const VERDICT_FOR: Duration = Duration::from_secs(180);
/// What the player is told when a match they played does not count. It is true either way: the others gave other
/// numbers, or too few of them reported.
pub const DID_NOT_COUNT: &str = "This match didn't count: its final score couldn't be confirmed.";

/// What the mod needs of the world outside: the game's socket and rooms, and Beholder.
pub trait Outside: Send + Sync + 'static {
    /// Starts Beholder.
    fn start(&self);
    fn send(&self, data: &[u8], to: SocketAddrV4);
    fn found(&self, request: u32, rooms: &[(Room, Address)]);
    /// Answers a search with the one room the player chose.
    fn chosen(&self, request: u32, room: &Room, at: Address);
    fn unreachable(&self, at: Address, refused: bool);
    /// Lists our room on Beholder.
    fn host(&self, name: &str, capacity: u32, meta: &str, port: u16) -> bool;
    fn update(&self, players: u32, meta: Option<&str>);
    fn unhost(&self);
    /// Asks Beholder for a path to a room's host.
    fn join(&self, room: &str, name: &str, port: u16) -> bool;
    /// Asks Beholder for the rooms.
    fn refresh(&self);
    /// Whether a datagram is Beholder's own.
    fn heard(&self, data: &[u8], from: SocketAddrV4) -> bool;
    /// What Beholder told, having sent what it had to send.
    fn news(&self) -> Vec<News>;
}

/// Work done away from the network's thread: it waits on the Identity Provider or the leaderboards.
enum Job {
    SignIn,
    Token(Address, String),
    Keys,
    Friends,
    /// To these friends (all of them if none), the room with this code.
    Invite(Vec<String>, String),
    Invitations,
    /// What the player's friends see them do: in the room with this code, or nothing.
    Activity(Option<String>),
    /// What the game asks of the leaderboards, for the player with this name.
    Score(u32, ScoreAsk, String),
    /// A match's final scoreboard, by the match's id, on this board.
    Report(String, u32, Vec<scoreboard::Line>),
    /// What became of the player's line in the match with this id.
    Verdict(String),
}

enum Outcome {
    Token(Address, Result<String, Trouble>),
    Keys(Result<(), String>),
    Friends(Vec<String>),
    Invitations(Vec<Invitation>),
    Scored(u32, ScoreAnswer),
    /// The leaderboards' word on the player's line in a match: `{"state": "waiting" | "counted" | "refused", ...}`.
    Verdict(String, Result<Value, String>),
}

/// A match reported, while the player waits to hear what became of it.
struct Awaited {
    id: String,
    next: Instant,
    until: Instant,
}

/// A friend asks the player into their room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invitation {
    pub from: String,
    pub code: String,
}

/// A room someone else keeps, as a search found it.
struct Known {
    /// Its id on Beholder.
    room: String,
    key: [u8; 32],
}

/// The leaderboards: a server of Friends of Duty's own on Infinity (`fod-records`).
pub struct Records {
    pub url: String,
    pub http: Http,
}

/// The room we want into, while the line to its host is made.
struct Wanted {
    at: Address,
    token: Option<String>,
    path: Option<SocketAddrV4>,
    /// The hello, since when it is said, and when it is said again.
    hello: Option<(Hello, Instant, Instant)>,
    waiting: Vec<Vec<u8>>,
    key: [u8; 32],
}

/// Our line to the host of the room we are in.
struct ToHost {
    at: Address,
    path: SocketAddrV4,
    line: Line,
    heard: Instant,
}

/// A player on a line to our room.
struct Joiner {
    at: Address,
    /// Its number for the line, to know a hello said again.
    number: u32,
    line: Line,
    welcome: Vec<u8>,
    player: Player,
    heard: Instant,
}

/// The room we keep.
struct Hosting {
    key: RoomKey,
    audience: String,
    code: String,
    /// What the game last said of it.
    room: Room,
    /// The players and texts Beholder was last told of; None while it is not listed.
    told: Option<(u32, String)>,
    introduced: HashMap<SocketAddrV4, Instant>,
    joiners: HashMap<SocketAddrV4, Joiner>,
    /// The accounts put out of the room.
    kicked: HashSet<String>,
}

#[derive(Default)]
struct State {
    port: u16,
    /// Addresses made up so far.
    made: u32,
    known: HashMap<Address, Known>,
    by_room: HashMap<String, Address>,
    searches: Vec<u32>,
    wanted: Option<Wanted>,
    host: Option<ToHost>,
    hosting: Option<Hosting>,
    keys_asked: Option<Instant>,
    keys_failed: bool,
    /// Beholder refused a listing with the room's code: it is listed without one.
    no_code: bool,
    /// The code of the room the player chose, since when, and the searches that look for it.
    chosen: Option<(String, Instant)>,
    chosen_searches: Vec<u32>,
    /// The player's friends, as last heard, and when they were asked for.
    friends: Option<Vec<String>>,
    friends_asked: Option<Instant>,
    /// The player asked to invite friends: the menu is shown once the friends are known.
    inviting: bool,
    invitations: VecDeque<Invitation>,
    invitations_asked: Option<Instant>,
    /// What the player's friends were last told they do.
    activity: Option<String>,
    /// Answers for the leaderboards, by ticket (None while there is none yet), and since when it is asked.
    scores: HashMap<u32, (Option<ScoreAnswer>, Instant)>,
    tickets: u32,
    /// The last match's final scoreboard, and when it came: reported when the game records the match.
    final_board: Option<(Board, Instant)>,
    awaited: Option<Awaited>,
}

impl State {
    fn make_up(&mut self) -> Address {
        self.made += 1;
        let [_, a, b, c] = self.made.to_be_bytes();
        Address { ip: [100, 64 | (a & 0x3F), b, c], port: PORT }
    }
}

fn v4(a: Address) -> SocketAddrV4 {
    SocketAddrV4::new(a.ip.into(), a.port)
}

fn unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub struct Online {
    /// The player's name, what a joiner's game must be, and the game's mode.
    name: String,
    build: [u8; 32],
    mode: u8,
    outside: Arc<dyn Outside>,
    keyring: Keyring,
    jobs: Sender<Job>,
    outcomes: Arc<Mutex<Vec<Outcome>>>,
    state: Mutex<State>,
    leaderboards: bool,
}

/// The names in the Identity Provider's list of friends: those playing or online first, as it gives them.
fn friend_names(answer: &Value) -> Vec<String> {
    let all = answer["friends"].as_array().into_iter().flatten();
    all.filter_map(|f| f["name"].as_str()).filter(|n| crate::account::name_ok(n)).map(String::from).take(100).collect()
}

/// What the Identity Provider holds for the player, from friends: who asks them into which room.
fn invitations(answer: &Value) -> Vec<Invitation> {
    let all = answer["invites"].as_array().into_iter().flatten();
    let one = |i: &Value| {
        let from = i["from"].as_str().filter(|n| crate::account::name_ok(n))?;
        let data = i["data"].as_str().filter(|d| d.len() == 2 * listing::CODE)?;
        let bytes: Option<Vec<u8>> =
            (0..data.len()).step_by(2).map(|n| u8::from_str_radix(data.get(n..n + 2)?, 16).ok()).collect();
        let code = listing::read_code(&String::from_utf8(bytes?).ok()?)?;
        Some(Invitation { from: from.into(), code })
    };
    all.filter_map(one).take(INVITATIONS).collect()
}

/// A room as the Identity Provider carries it in what friends see the player do: an address with the room's code.
pub fn server_of(code: &str) -> String {
    format!("https://{}.friendsofduty.invalid", code.to_ascii_lowercase())
}

/// The room code in an address [`server_of`] made.
pub fn code_of(server: &str) -> Option<String> {
    listing::read_code(server.strip_prefix("https://")?.strip_suffix(".friendsofduty.invalid")?)
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

/// A row of the leaderboards, as the game keeps it: the kills are the score, and the deaths the first word kept
/// beside it.
fn score_row(r: &Value) -> Option<ScoreRow> {
    let number = |k: &str| r[k].as_u64();
    let name = r["name"].as_str().filter(|n| crate::account::name_ok(n))?;
    let deaths = number("deaths")?.min(u64::from(u32::MAX)) as u32;
    let mut info = deaths.to_be_bytes().to_vec();
    info.resize(64, 0);
    Some(ScoreRow {
        name: name.into(),
        place: number("place")?.try_into().ok()?,
        rank: number("rank")?.try_into().ok()?,
        score: number("kills")?.try_into().ok()?,
        info,
        at: number("at")?.saturating_mul(1000),
    })
}

/// Asks the leaderboards, and reads their answer. What the game records of the player's career goes nowhere: a match
/// counts by its final scoreboard, which every player's game reports ([`report_match`]). The game hears the player's
/// rank as it is.
fn ask_records(records: &Records, ask: ScoreAsk, name: &str) -> ScoreAnswer {
    let url = |path: &str| format!("{}{path}", records.url);
    let reply = match &ask {
        ScoreAsk::Record { board, .. } => {
            let path = format!("/v1/boards/{board}/players?names={name}");
            records.http.send(Method::Get, &url(&path), &[], None, QUICK)
        }
        ScoreAsk::Range { board, first, count } => {
            let path = format!("/v1/boards/{board}?first={first}&count={count}");
            records.http.send(Method::Get, &url(&path), &[], None, QUICK)
        }
        ScoreAsk::Players { board, names } => {
            let names: Vec<&str> = names.iter().map(String::as_str).filter(|n| crate::account::name_ok(n)).collect();
            if names.is_empty() {
                return ScoreAnswer::Rows { rows: Vec::new(), total: 0 };
            }
            let path = format!("/v1/boards/{board}/players?names={}", names.join(","));
            records.http.send(Method::Get, &url(&path), &[], None, QUICK)
        }
    };
    let body = match reply {
        Ok(r) if r.ok() => r.body,
        Ok(r) => {
            note(&format!("the leaderboards said no: {} ({})", r.status, r.code()));
            return ScoreAnswer::Failed;
        }
        Err(e) => {
            note(&format!("the leaderboards cannot be reached: {e}"));
            return ScoreAnswer::Failed;
        }
    };
    match ask {
        ScoreAsk::Record { .. } => ScoreAnswer::Recorded { rank: body["rows"][0]["rank"].as_u64().unwrap_or(0) as u32 },
        ScoreAsk::Range { .. } => {
            let rows = body["rows"].as_array().into_iter().flatten().filter_map(score_row).map(Some).collect();
            ScoreAnswer::Rows { rows, total: body["total"].as_u64().unwrap_or(0) as u32 }
        }
        ScoreAsk::Players { names, .. } => {
            // One for each name asked, in that order, whatever came back.
            let given: Vec<ScoreRow> = body["rows"].as_array().into_iter().flatten().filter_map(score_row).collect();
            let rows = names.iter().map(|n| given.iter().find(|r| r.name.eq_ignore_ascii_case(n)).cloned()).collect();
            ScoreAnswer::Rows { rows, total: body["total"].as_u64().unwrap_or(0) as u32 }
        }
    }
}

/// Sends the leaderboards a match's final scoreboard. Their answer is what became of the player's line so far.
fn report_match(
    records: &Records,
    session: &Session,
    id: &str,
    board: u32,
    lines: &[scoreboard::Line],
) -> Result<Value, String> {
    let token = session.token_for(&records.url).map_err(|t| format!("no token for the leaderboards: {}", t.words()))?;
    let lines: Vec<Value> =
        lines.iter().map(|l| json!({"name": l.name, "kills": l.kills, "deaths": l.deaths})).collect();
    let body = json!({"match": id, "board": board, "lines": lines}).to_string();
    let auth = format!("Bearer {token}");
    let url = format!("{}/v1/matches", records.url);
    let reply =
        records.http.send(Method::Post, &url, &[("Authorization", auth.as_str())], Some(body.as_bytes()), QUICK);
    answered(reply)
}

/// What became of the player's line in a match.
fn ask_verdict(records: &Records, session: &Session, id: &str) -> Result<Value, String> {
    let token = session.token_for(&records.url).map_err(|t| format!("no token for the leaderboards: {}", t.words()))?;
    let auth = format!("Bearer {token}");
    let url = format!("{}/v1/matches/{id}", records.url);
    answered(records.http.send(Method::Get, &url, &[("Authorization", auth.as_str())], None, QUICK))
}

fn answered(reply: Result<crate::http::Reply, String>) -> Result<Value, String> {
    match reply {
        Ok(r) if r.ok() => Ok(r.body),
        Ok(r) => Err(format!("the leaderboards said no: {} ({})", r.status, r.code())),
        Err(e) => Err(format!("the leaderboards cannot be reached: {e}")),
    }
}

/// The work of the Infinity thread: what waits on the Identity Provider and the leaderboards.
fn work(job: Job, session: &Session, ring: &Keyring, records: Option<&Records>) -> Option<Outcome> {
    Some(match job {
        Job::SignIn => {
            if let Err(t) = session.signed() {
                status(&t.words());
            }
            return None;
        }
        Job::Token(at, audience) => Outcome::Token(at, session.token_for(&audience)),
        Job::Keys => Outcome::Keys(session.fetch_keys(ring)),
        Job::Friends => match session.call(Method::Get, "/friends", None, QUICK) {
            Ok(a) => Outcome::Friends(friend_names(&a)),
            Err(t) => {
                note(&format!("the friends could not be had: {}", t.words()));
                Outcome::Friends(Vec::new())
            }
        },
        Job::Invite(to, code) => {
            let body = json!({"to": to, "data": hex(&code), "game": GAME});
            match session.call(Method::Post, "/invites", Some(&body), QUICK) {
                Ok(a) => {
                    let sent = a["sent"].as_array().map_or(0, Vec::len);
                    note(&format!("an invitation to room {code} went to {sent} friends"));
                    status(&match sent {
                        0 => "None of those friends could be invited.".to_string(),
                        1 => "Your friend is invited.".into(),
                        n => format!("{n} friends are invited."),
                    });
                }
                Err(t) => {
                    note(&format!("the invitation did not go: {}", t.words()));
                    status(&t.words());
                }
            }
            return None;
        }
        Job::Invitations => match session.call(Method::Get, &format!("/invites?game={GAME}"), None, QUICK) {
            Ok(a) => Outcome::Invitations(invitations(&a)),
            Err(_) => return None,
        },
        Job::Activity(code) => {
            let r = match &code {
                Some(c) => {
                    let body = json!({"game": GAME, "server": server_of(c), "joinable": true});
                    session.call(Method::Put, "/presence/activity", Some(&body), QUICK)
                }
                None => session.call(Method::Delete, "/presence/activity", None, QUICK),
            };
            if let Err(t) = r {
                note(&format!("friends could not be told what the player does: {}", t.words()));
            }
            return None;
        }
        Job::Score(ticket, ask, name) => {
            Outcome::Scored(ticket, records.map_or(ScoreAnswer::Failed, |r| ask_records(r, ask, &name)))
        }
        Job::Report(id, board, lines) => {
            Outcome::Verdict(id.clone(), report_match(records?, session, &id, board, &lines))
        }
        Job::Verdict(id) => Outcome::Verdict(id.clone(), ask_verdict(records?, session, &id)),
    })
}

impl Online {
    /// `records`: the leaderboards, if there are any.
    pub fn new(
        name: &str,
        build: [u8; 32],
        mode: u8,
        outside: Arc<dyn Outside>,
        session: Arc<Session>,
        keyring: Keyring,
        records: Option<Records>,
    ) -> Self {
        let (jobs, work_to_do) = channel::<Job>();
        let outcomes: Arc<Mutex<Vec<Outcome>>> = Arc::default();
        let (done, ring, leaderboards) = (outcomes.clone(), keyring.clone(), records.is_some());
        let worker = move || {
            for job in work_to_do {
                if let Some(outcome) = work(job, &session, &ring, records.as_ref()) {
                    done.lock().unwrap_or_else(|e| e.into_inner()).push(outcome);
                }
            }
            session.end();
        };
        if std::thread::Builder::new().name("infinity".into()).spawn(worker).is_err() {
            note("the Infinity thread could not start");
        }
        let state = Mutex::default();
        Self { name: name.into(), build, mode, outside, keyring, jobs, outcomes, state, leaderboards }
    }

    // What the player does on the menus, from the game's main thread.

    /// The friends to show, once the player asked to invite some and they are known.
    pub fn take_inviting(&self) -> Option<Vec<String>> {
        let mut s = self.lock();
        if !s.inviting || s.friends.is_none() {
            return None;
        }
        s.inviting = false;
        s.friends.clone()
    }

    /// Invites these friends (all of them if none) into the room we are in.
    pub fn send_invitation(&self, to: Vec<String>) {
        let code = self.room_code(&self.lock());
        match code {
            Some(code) => self.ask(Job::Invite(to, code)),
            None => status("Get into a room before you invite friends."),
        }
    }

    /// The next invitation for the player.
    pub fn take_invitation(&self) -> Option<Invitation> {
        self.lock().invitations.pop_front()
    }

    /// The player chose the room with this code: the game's next search finds it alone.
    pub fn choose(&self, code: &str) {
        self.lock().chosen = Some((code.into(), Instant::now()));
    }

    /// The code of the room we are in, if we are in one.
    fn room_code(&self, s: &State) -> Option<String> {
        if let Some(h) = &s.hosting {
            return Some(h.code.clone());
        }
        let at = s.host.as_ref()?.at;
        s.known.get(&at).map(|k| listing::code(&k.key))
    }

    /// The Identity Provider's and the leaderboards' answers.
    fn take_outcomes(&self, s: &mut State) {
        let outcomes = std::mem::take(&mut *self.outcomes.lock().unwrap_or_else(|e| e.into_inner()));
        for o in outcomes {
            self.outcome(s, o);
        }
    }

    /// What goes on away from the network: answers taken, invitations asked for, friends told what the player does.
    /// On the network's thread, and on the menus, as the game starts its network only when it first wants it.
    fn idle(&self, s: &mut State, now: Instant) {
        self.take_outcomes(s);
        if s.invitations_asked.is_none_or(|at| now.duration_since(at) > INVITATIONS_EVERY) {
            s.invitations_asked = Some(now);
            self.ask(Job::Invitations);
        }
        if s.chosen.as_ref().is_some_and(|c| now.duration_since(c.1) > CHOSEN_FOR) {
            s.chosen = None;
        }
        // Answers the game no longer waits for.
        s.scores.retain(|_, (_, since)| now.duration_since(*since) < ABANDONED);
        self.tell_activity(s);
        self.ask_verdict(s, now);
    }

    /// Asks again what became of the player's line in the match reported, until the leaderboards decide.
    fn ask_verdict(&self, s: &mut State, now: Instant) {
        let Some(a) = &mut s.awaited else { return };
        if now >= a.until {
            note("the leaderboards did not say in time what became of the match");
            s.awaited = None;
        } else if now >= a.next {
            a.next = now + VERDICT_EVERY;
            self.ask(Job::Verdict(a.id.clone()));
        }
    }

    /// The final scoreboard of the match that just ended, from the host's game, or ours as the host.
    pub fn final_board(&self, board: Board) {
        note(&format!("the match is over: a final scoreboard of {} players", board.lines.len()));
        self.lock().final_board = Some((board, Instant::now()));
    }

    /// Reports the final scoreboard of the match the game records, if the player is on it. The game also records a
    /// match the player leaves, which has no final scoreboard: nothing is reported then.
    fn report(&self, s: &mut State, board: u32) {
        let fresh = s.final_board.take().filter(|(_, at)| at.elapsed() < BOARD_FRESH);
        let Some((b, _)) = fresh else {
            note("the match is recorded with no final scoreboard: it is not reported");
            return;
        };
        if !b.lines.iter().any(|l| l.name.eq_ignore_ascii_case(&self.name)) {
            note("the player is not on the match's final scoreboard: it is not reported");
            return;
        }
        let (id, now) = (b.id_text(), Instant::now());
        note(&format!("the match's final scoreboard goes to the leaderboards, as match {id}"));
        s.awaited = Some(Awaited { id: id.clone(), next: now + VERDICT_EVERY, until: now + VERDICT_FOR });
        self.ask(Job::Report(id, board, b.lines));
    }

    /// The same, from the menus.
    pub fn on_menus(&self) {
        self.idle(&mut self.lock(), Instant::now());
    }

    /// Tells friends which room we are in, when that changed.
    fn tell_activity(&self, s: &mut State) {
        let now = self.room_code(s);
        if now != s.activity {
            s.activity = now.clone();
            self.ask(Job::Activity(now));
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn ask(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    fn ask_keys(&self, s: &mut State, now: Instant) {
        if s.keys_asked.is_none_or(|at| now.duration_since(at) > KEYS_AGAIN) {
            s.keys_asked = Some(now);
            self.ask(Job::Keys);
        }
    }

    // The joiner's side.

    /// The game sends to a room we found: Beholder is asked for a path to its host, and the Identity Provider for a
    /// token for it.
    fn want(&self, s: &mut State, at: Address, first: &[u8]) {
        let Some(known) = s.known.get(&at) else { return };
        let (room, key) = (known.room.clone(), known.key);
        if let Some(mut old) = s.host.take() {
            self.outside.send(&old.line.end(), old.path);
        }
        if !self.outside.join(&room, &self.name, s.port) {
            self.outside.unreachable(at, false);
            return;
        }
        self.ask(Job::Token(at, token::audience(&key)));
        s.wanted = Some(Wanted { at, token: None, path: None, hello: None, waiting: vec![first.to_vec()], key });
        note(&format!("joining room {room} on Infinity"));
        status("Joining through Infinity...");
    }

    fn give_up(&self, s: &mut State, refused: bool, words: &str) {
        if let Some(w) = s.wanted.take() {
            self.outside.unreachable(w.at, refused);
            note(&format!("could not get into the room: {words}"));
            status(words);
        }
    }

    fn answered(&self, s: &mut State, answer: Result<Line, Refusal>, now: Instant) {
        match answer {
            Err(why) => self.give_up(s, true, why.words()),
            Ok(mut line) => {
                let Some(w) = s.wanted.take() else { return };
                let Some(path) = w.path else { return };
                for d in &w.waiting {
                    for piece in line.seal(d).unwrap_or_default() {
                        self.outside.send(&piece, path);
                    }
                }
                s.host = Some(ToHost { at: w.at, path, line, heard: now });
                note("on an encrypted line to the room's host");
                status("");
            }
        }
    }

    fn say_hello(&self, s: &mut State, now: Instant) {
        let Some(w) = &mut s.wanted else { return };
        if let (None, Some(token), Some(_)) = (&w.hello, &w.token, w.path) {
            let papers = Papers { build: self.build, token: token.clone() };
            match Hello::new(&w.key, &papers) {
                Some(h) => w.hello = Some((h, now, now)),
                None => return self.give_up(s, false, "Infinity gave a sign-in that is too long."),
            }
        }
        let Some((hello, since, next)) = &mut w.hello else { return };
        if now.duration_since(*since) > HELLO_FOR {
            return self.give_up(s, false, "The host does not answer.");
        }
        if now >= *next {
            *next = now + HELLO_AGAIN;
            if let Some(path) = w.path {
                self.outside.send(hello.bytes(), path);
            }
        }
    }

    /// The rooms of Beholder's list that are ours to show: of this mode, not our own, and not hidden unless it is the
    /// one with the code `wanted`. Our own are also those our name listed from another computer, or before the game
    /// was stopped, which Beholder keeps a while.
    fn rooms(&self, s: &mut State, json: &str, wanted: Option<&str>) -> Vec<(Room, Address)> {
        let all: Value = serde_json::from_str(json).unwrap_or_default();
        let mine = s.hosting.as_ref().map(|h| h.key.public());
        let mut out = Vec::new();
        for item in all["items"].as_array().into_iter().flatten().take(500) {
            let (Some(room), Some(name)) = (item["id"].as_str(), item["name"].as_str()) else { continue };
            let Some(Listed { key, mode, id, flags, rest }) = listing::read(&item["meta"]) else { continue };
            let shown = match wanted {
                Some(code) => listing::code(&key) == code,
                None => flags & ROOM_HIDDEN == 0,
            };
            let ours = Some(key) == mine || name.eq_ignore_ascii_case(&self.name);
            if !shown || mode != self.mode || ours || !crate::account::name_ok(name) {
                continue;
            }
            let number = |k: &str| item[k].as_u64().map_or(0, |n| n.min(u64::from(CAPACITY)) as u32);
            let at = match s.by_room.get(room) {
                Some(at) => *at,
                None => {
                    let at = s.make_up();
                    s.by_room.insert(room.into(), at);
                    at
                }
            };
            s.known.insert(at, Known { room: room.into(), key });
            let players = number("players");
            out.push((Room { id, owner: name.into(), players, max: number("capacity"), flags, rest }, at));
        }
        out
    }

    // The host's side.

    fn hello(&self, s: &mut State, data: &[u8], from: SocketAddrV4, now: Instant) {
        let Some(h) = &mut s.hosting else { return };
        if let Some(j) = h.joiners.get(&from)
            && Some(j.number) == line::joiner_of(data)
        {
            // It did not hear the welcome.
            return self.outside.send(&j.welcome, from);
        }
        if !h.introduced.contains_key(&from) {
            return;
        }
        let Some(opening) = h.key.open(data) else { return };
        let refuse = |why: Refusal| {
            note(&format!("a player was not let in: {why:?}"));
            self.outside.send(&opening.refuse(why), from);
        };
        if opening.papers.build != self.build {
            return refuse(Refusal::OtherBuild);
        }
        if h.joiners.len() >= LINES && !h.joiners.contains_key(&from) {
            return refuse(Refusal::Crowded);
        }
        let player = match self.keyring.check(&opening.papers.token, &h.audience, unix()) {
            Ok(p) => p,
            Err(Bad::UnknownKey) if !s.keys_failed => {
                // The joiner says hello again in a moment; the keys may be here by then.
                return self.ask_keys(s, now);
            }
            Err(Bad::UnknownKey) => return refuse(Refusal::Busy),
            Err(Bad::OtherRoom) => return refuse(Refusal::OtherRoom),
            Err(Bad::Expired) => return refuse(Refusal::Expired),
            Err(Bad::Invalid) => return refuse(Refusal::NotSignedIn),
        };
        if h.kicked.contains(&player.subject) {
            return refuse(Refusal::Kicked);
        }
        let (line, welcome) = opening.accept();
        self.outside.send(&welcome, from);
        let at = s.make_up();
        let Some(h) = &mut s.hosting else { return };
        h.introduced.remove(&from);
        note(&format!("{} is on an encrypted line to our room", player.name));
        let joiner = Joiner { at, number: opening.joiner, line, welcome, player, heard: now };
        h.joiners.insert(from, joiner);
    }

    fn keep(&self, s: &mut State, room: &Room) {
        let port = s.port;
        if s.hosting.is_none() {
            // How much of a listing the game's words take: the real size is known only from the game.
            note(&format!("the room takes {} of the {} bytes a listing holds", listing::size(room), listing::MOST));
        }
        let with_code = !s.no_code;
        let h = s.hosting.get_or_insert_with(|| {
            let key = RoomKey::default();
            let (audience, code) = (token::audience(&key.public()), listing::code(&key.public()));
            note(&format!("the room's code is {code}"));
            Hosting {
                key,
                audience,
                code,
                room: room.clone(),
                told: None,
                introduced: HashMap::new(),
                joiners: HashMap::new(),
                kicked: HashSet::new(),
            }
        });
        h.room = room.clone();
        let Some(meta) = listing::meta(&h.key.public(), self.mode, room, with_code) else {
            note(&format!(
                "the room is not listed on Infinity: what the game says of it takes {} bytes, a listing holds {}",
                listing::size(room),
                listing::MOST
            ));
            if h.told.take().is_some() {
                self.outside.unhost();
            }
            return status("This room is too big for Infinity's list.");
        };
        let meta = meta.to_string();
        let players = room.players.min(CAPACITY);
        // What changed: the players, the texts.
        match h.told.as_ref().map(|(p, m)| (*p != players, *m != meta)) {
            None => {
                if self.outside.host(&room.owner, room.max.clamp(1, CAPACITY), &meta, port) {
                    if players > 1 {
                        self.outside.update(players, None);
                    }
                    h.told = Some((players, meta));
                }
            }
            Some((_, true)) => {
                self.outside.update(players, Some(&meta));
                h.told = Some((players, meta));
            }
            Some((true, false)) => {
                self.outside.update(players, None);
                h.told = Some((players, meta));
            }
            Some((false, false)) => {}
        }
        if self.keyring.is_empty() {
            self.ask_keys(s, Instant::now());
        }
    }

    fn news(&self, s: &mut State, news: News, now: Instant) {
        match news {
            News::Hosting(room) => {
                note(&format!("the room is listed on Infinity as {room}"));
                status("Your room is on Infinity.");
            }
            News::HostError(e) => {
                note(&format!("Beholder did not list the room: {e}"));
                if !s.no_code
                    && let Some(h) = &mut s.hosting
                {
                    // A Beholder that does not take the code yet: the room is listed without it, so the Infinity
                    // Launcher does not show it, but the game finds it.
                    note("listing the room again, without its code");
                    s.no_code = true;
                    h.told = None;
                    let room = h.room.clone();
                    self.outside.unhost();
                    return self.keep(s, &room);
                }
                status("Infinity could not list your room. It tries again.");
            }
            News::Incoming(from) => {
                if let Some(h) = &mut s.hosting {
                    h.introduced.retain(|_, since| now.duration_since(*since) < INTRODUCED);
                    if h.introduced.len() < DOOR {
                        h.introduced.insert(from, now);
                    }
                }
            }
            News::Ready(path, relay) => {
                if let Some(w) = &mut s.wanted {
                    note(if relay { "a path to the host, through the relay" } else { "a path to the host" });
                    w.path = Some(path);
                }
            }
            News::JoinFailed(e) => {
                note(&format!("Beholder found no path to the host: {e}"));
                self.give_up(s, false, "The host cannot be reached.");
            }
            News::Rooms(json) => {
                let rooms = self.rooms(s, &json, None);
                for request in std::mem::take(&mut s.searches) {
                    self.outside.found(request, &rooms);
                }
                let chosen = std::mem::take(&mut s.chosen_searches);
                if let Some((code, _)) = s.chosen.take().filter(|_| !chosen.is_empty()) {
                    let room = self.rooms(s, &json, Some(&code)).pop();
                    if room.is_none() {
                        note(&format!("room {code} is not on Infinity"));
                        status("That room is no longer on Infinity.");
                    }
                    for request in chosen {
                        match &room {
                            Some((r, at)) => self.outside.chosen(request, r, *at),
                            None => self.outside.found(request, &[]),
                        }
                    }
                }
            }
            News::RoomsFailed(e) => {
                note(&format!("the rooms could not be listed: {e}"));
                status("Infinity's list of rooms cannot be reached.");
                for request in std::mem::take(&mut s.searches).into_iter().chain(std::mem::take(&mut s.chosen_searches))
                {
                    self.outside.found(request, &[]);
                }
            }
        }
    }

    fn outcome(&self, s: &mut State, outcome: Outcome) {
        match outcome {
            Outcome::Token(at, token) => {
                if s.wanted.as_ref().is_none_or(|w| w.at != at) {
                    return;
                }
                match token {
                    Ok(t) => s.wanted.iter_mut().for_each(|w| w.token = Some(t.clone())),
                    Err(t) => self.give_up(s, false, &t.words()),
                }
            }
            Outcome::Keys(Ok(())) => s.keys_failed = false,
            Outcome::Keys(Err(e)) => {
                note(&format!("the Identity Provider's keys could not be fetched: {e}"));
                s.keys_failed = true;
            }
            Outcome::Friends(names) => s.friends = Some(names),
            Outcome::Invitations(list) => {
                for i in list {
                    // A newer one from the same friend takes the older one's place.
                    s.invitations.retain(|o| !o.from.eq_ignore_ascii_case(&i.from));
                    note(&format!("{} invites the player into room {}", i.from, i.code));
                    s.invitations.push_back(i);
                }
                while s.invitations.len() > INVITATIONS {
                    s.invitations.pop_front();
                }
            }
            Outcome::Scored(ticket, answer) => {
                if let Some(slot) = s.scores.get_mut(&ticket) {
                    slot.0 = Some(answer);
                }
            }
            Outcome::Verdict(id, answer) => {
                if s.awaited.as_ref().is_none_or(|a| a.id != id) {
                    return;
                }
                let v = match answer {
                    Ok(v) => v,
                    Err(e) => {
                        note(&format!("what became of the match on the leaderboards is not known: {e}"));
                        s.awaited = None;
                        return;
                    }
                };
                match v["state"].as_str().unwrap_or_default() {
                    "waiting" => {}
                    "counted" => {
                        let (kills, deaths, rank) = (&v["kills"], &v["deaths"], &v["rank"]);
                        note(&format!("the match counts: {kills} kills and {deaths} deaths, rank {rank}"));
                        s.awaited = None;
                    }
                    "refused" => {
                        note("the match does not count: its final score could not be confirmed");
                        status(DID_NOT_COUNT);
                        s.awaited = None;
                    }
                    other => {
                        note(&format!("the leaderboards said something new of the match: {}", crate::clean(other, 40)));
                        s.awaited = None;
                    }
                }
            }
        }
    }
}

impl Provider for Online {
    fn start(&self, port: u16) {
        self.lock().port = port;
        self.outside.start();
        self.ask(Job::SignIn);
    }

    fn inbound(&self, data: &[u8], from: Address) -> Inbound {
        let from = v4(from);
        if self.outside.heard(data, from) {
            return Inbound::Taken;
        }
        let (mut guard, now) = (self.lock(), Instant::now());
        let s = &mut *guard;
        if line::is_hello(data) {
            self.hello(s, data, from, now);
            return Inbound::Taken;
        }
        if let Some(h) = s.host.as_mut().filter(|h| h.path == from) {
            if let Some(d) = h.line.open(data, now) {
                h.heard = now;
                return Inbound::Give(d, h.at);
            }
            if h.line.ended() {
                note("the room's host ended the line");
                s.host = None;
                return Inbound::Taken;
            }
        }
        if let Some(w) = s.wanted.as_ref().filter(|w| w.path == Some(from))
            && let Some(answer) = w.hello.as_ref().and_then(|h| h.0.answer(data))
        {
            self.answered(s, answer, now);
            return Inbound::Taken;
        }
        if let Some(h) = &mut s.hosting
            && let Some(j) = h.joiners.get_mut(&from)
        {
            if let Some(d) = j.line.open(data, now) {
                j.heard = now;
                return Inbound::Give(d, j.at);
            }
            if j.line.ended() {
                // The game notices the silence, and says so in `gone`.
                h.joiners.remove(&from);
            }
        }
        Inbound::Taken
    }

    fn outbound(&self, data: &[u8], to: Address) -> bool {
        let mut guard = self.lock();
        let s = &mut *guard;
        let seal = |line: &mut Line, path| {
            for piece in line.seal(data).unwrap_or_default() {
                self.outside.send(&piece, path);
            }
        };
        if let Some(h) = s.host.as_mut().filter(|h| h.at == to) {
            seal(&mut h.line, h.path);
        } else if let Some((path, j)) = s.hosting.as_mut().and_then(|h| h.joiners.iter_mut().find(|j| j.1.at == to)) {
            seal(&mut j.line, *path);
        } else if let Some(w) = s.wanted.as_mut().filter(|w| w.at == to) {
            if w.waiting.len() < WAITING {
                w.waiting.push(data.to_vec());
            }
        } else if s.known.contains_key(&to) {
            self.want(s, to, data);
        }
        // Anything else stays here: nothing leaves in the clear.
        true
    }

    fn tick(&self) {
        let news = self.outside.news();
        let (mut guard, now) = (self.lock(), Instant::now());
        let s = &mut *guard;
        for n in news {
            self.news(s, n, now);
        }
        self.idle(s, now);
        self.say_hello(s, now);
        if s.host.as_ref().is_some_and(|h| now.duration_since(h.heard) > QUIET) {
            s.host = None;
        }
        if let Some(h) = &mut s.hosting {
            h.joiners.retain(|_, j| now.duration_since(j.heard) < QUIET);
        }
    }

    fn search(&self, request: u32) -> bool {
        let mut s = self.lock();
        if s.chosen.is_some() {
            s.chosen_searches.push(request);
        } else {
            s.searches.push(request);
        }
        drop(s);
        self.outside.refresh();
        true
    }

    fn invite(&self) -> bool {
        let mut s = self.lock();
        if self.room_code(&s).is_none() {
            return false;
        }
        s.inviting = true;
        s.friends_asked = Some(Instant::now());
        self.ask(Job::Friends);
        true
    }

    fn friends(&self) -> Option<Vec<String>> {
        let mut s = self.lock();
        let now = Instant::now();
        if s.friends_asked.is_none_or(|at| now.duration_since(at) > FRIENDS_AGAIN) {
            s.friends_asked = Some(now);
            self.ask(Job::Friends);
        }
        // Nobody yet, until the Identity Provider answers.
        Some(s.friends.clone().unwrap_or_default())
    }

    fn score(&self, ask: ScoreAsk) -> Option<u32> {
        if !self.leaderboards {
            return None;
        }
        let mut s = self.lock();
        if s.scores.len() >= 64 {
            return None;
        }
        s.tickets = s.tickets % 0xFFFF + 1;
        let ticket = s.tickets;
        s.scores.insert(ticket, (None, Instant::now()));
        if let ScoreAsk::Record { board, .. } = &ask {
            self.report(&mut s, *board);
        }
        self.ask(Job::Score(ticket, ask, self.name.clone()));
        Some(ticket)
    }

    fn scored(&self, ticket: u32) -> Option<ScoreAnswer> {
        let mut s = self.lock();
        self.take_outcomes(&mut s);
        let answer = s.scores.get_mut(&ticket)?.0.take()?;
        s.scores.remove(&ticket);
        Some(answer)
    }

    fn keeping(&self, room: Option<Room>) {
        let mut guard = self.lock();
        let s = &mut *guard;
        match room {
            Some(room) => self.keep(s, &room),
            None => {
                let Some(mut h) = s.hosting.take() else { return };
                for (path, j) in &mut h.joiners {
                    self.outside.send(&j.line.end(), *path);
                }
                if h.told.is_some() {
                    self.outside.unhost();
                    note("the room is no longer listed on Infinity");
                }
            }
        }
    }

    fn admit(&self, from: Address, name: &str) -> bool {
        let s = self.lock();
        let joiner = s.hosting.as_ref().and_then(|h| h.joiners.values().find(|j| j.at == from));
        // The name in the game is the one the Identity Provider signed: names are one whatever their letters' case.
        joiner.is_some_and(|j| j.player.name.eq_ignore_ascii_case(name))
    }

    fn gone(&self, from: Address, kicked: bool) {
        let mut s = self.lock();
        let Some(h) = &mut s.hosting else { return };
        let Some(path) = h.joiners.iter().find(|j| j.1.at == from).map(|j| *j.0) else { return };
        let Some(mut j) = h.joiners.remove(&path) else { return };
        self.outside.send(&j.line.end(), path);
        if kicked {
            h.kicked.insert(j.player.subject);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::{Account, Lookup, Secret};
    use crate::http::Http;
    use crate::identity::tests::serve;
    use crate::token::test_issuer::Issuer;
    use serde_json::json;

    /// Beholder and the internet between three computers: 0 keeps the room, the others want in.
    #[derive(Default)]
    struct World {
        wire: Vec<(usize, SocketAddrV4, Vec<u8>)>,
        listed: Option<(String, u32, String, u32)>,
        news: [Vec<News>; 3],
        found: Vec<(u32, Vec<(Room, Address)>)>,
        chosen: Vec<(u32, Room, Address)>,
        unreachable: Vec<(usize, Address, bool)>,
        /// Beholder finds no path for joiners.
        cut: bool,
    }

    fn at(side: usize) -> SocketAddrV4 {
        SocketAddrV4::new([198, 51, 100, side as u8 + 1].into(), 28960)
    }

    struct Fake(usize, Arc<Mutex<World>>);

    impl Fake {
        fn world(&self) -> MutexGuard<'_, World> {
            self.1.lock().unwrap()
        }
    }

    impl Outside for Fake {
        fn start(&self) {}
        fn send(&self, data: &[u8], to: SocketAddrV4) {
            let side = (0..3).find(|n| at(*n) == to).expect("only to the three");
            assert!(data.len() <= line::WIRE, "a datagram of {} bytes", data.len());
            self.world().wire.push((side, at(self.0), data.to_vec()));
        }
        fn found(&self, request: u32, rooms: &[(Room, Address)]) {
            self.world().found.push((request, rooms.to_vec()));
        }
        fn chosen(&self, request: u32, room: &Room, at: Address) {
            self.world().chosen.push((request, room.clone(), at));
        }
        fn unreachable(&self, made_up: Address, refused: bool) {
            let me = self.0;
            self.world().unreachable.push((me, made_up, refused));
        }
        fn host(&self, name: &str, capacity: u32, meta: &str, _: u16) -> bool {
            let mut w = self.world();
            w.listed = Some((name.into(), capacity, meta.into(), 1));
            w.news[0].push(News::Hosting("room1".into()));
            true
        }
        fn update(&self, players: u32, meta: Option<&str>) {
            if let Some(l) = &mut self.world().listed {
                l.3 = players;
                if let Some(m) = meta {
                    l.2 = m.into();
                }
            }
        }
        fn unhost(&self) {
            self.world().listed = None;
        }
        fn join(&self, room: &str, _: &str, _: u16) -> bool {
            let (me, mut w) = (self.0, self.world());
            if w.cut || room != "room1" || w.listed.is_none() {
                w.news[me].push(News::JoinFailed("no path".into()));
            } else {
                w.news[0].push(News::Incoming(at(me)));
                w.news[me].push(News::Ready(at(0), false));
            }
            true
        }
        fn refresh(&self) {
            let (me, mut w) = (self.0, self.world());
            let items: Vec<_> = w
                .listed
                .iter()
                .map(|(name, capacity, meta, players)| {
                    let meta: serde_json::Value = serde_json::from_str(meta).unwrap();
                    json!({"id": "room1", "name": name, "version": "v", "players": players, "capacity": capacity,
                    "meta": meta})
                })
                .collect();
            w.news[me].push(News::Rooms(json!({ "items": items }).to_string()));
        }
        fn heard(&self, _: &[u8], _: SocketAddrV4) -> bool {
            false
        }
        fn news(&self) -> Vec<News> {
            let me = self.0;
            std::mem::take(&mut self.world().news[me])
        }
    }

    /// An Identity Provider on this computer that signs in anybody and signs their tokens.
    fn identity() -> String {
        let issuer = Arc::new(Issuer::new("http://placeholder", 1));
        let (url, _) = serve(Arc::new(move |seen| {
            let body: serde_json::Value = serde_json::from_slice(&seen.body).unwrap_or_default();
            match seen.line.as_str() {
                "POST /identity/v1/presence" => {
                    let name = body["name"].as_str().unwrap_or_default();
                    (200, json!({"token": format!("t-{name}"), "name": name}), "")
                }
                "POST /identity/v1/tokens" => {
                    let name = seen.head.lines().find_map(|h| h.split_once("Bearer t-")).map(|(_, n)| n.trim());
                    let token = issuer.sign(name.unwrap_or_default(), body["aud"].as_str().unwrap_or_default(), unix());
                    (200, json!({"token": token, "name": name}), "")
                }
                "GET /identity/v1/keys" => (200, issuer.keys(), ""),
                _ => (404, json!({"error": {"code": "NOT_FOUND"}}), ""),
            }
        }));
        url
    }

    fn player(side: usize, name: &'static str, build: u8, world: &Arc<Mutex<World>>, identity: &str) -> Online {
        let who = move || Lookup::SignedIn(Account { name: name.into(), secret: Secret::new("123456") });
        let session = Arc::new(Session::with_reader(Http::default(), identity, Box::new(who)));
        // Tokens are signed in the issuer's name, which is not the made-up service's address.
        let ring = Keyring::new("http://placeholder");
        let outside = Arc::new(Fake(side, world.clone()));
        let online = Online::new(name, [build; 32], listing::CLASSIC, outside, session, ring, None);
        online.start(28960);
        online
    }

    /// The datagrams the game was given, by computer.
    type Given = Vec<Vec<(Vec<u8>, Address)>>;

    /// Lets the three run until `done` says so.
    fn run(
        all: &[&Online],
        world: &Arc<Mutex<World>>,
        given: &mut Given,
        what: &str,
        done: impl Fn(&World, &Given) -> bool,
    ) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(&world.lock().unwrap(), given) {
            assert!(Instant::now() < end, "never: {what}");
            for o in all {
                o.tick();
            }
            let wire = std::mem::take(&mut world.lock().unwrap().wire);
            for (side, from, data) in wire {
                let from = Address { ip: from.ip().octets(), port: from.port() };
                if let Inbound::Give(d, made_up) = all[side].inbound(&data, from) {
                    given[side].push((d, made_up));
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn players_meet_on_an_encrypted_line() {
        let (world, identity) = (Arc::new(Mutex::new(World::default())), identity());
        let host = player(0, "Host", 7, &world, &identity);
        let ann = player(1, "Ann", 7, &world, &identity);
        let old = player(2, "Old", 6, &world, &identity);
        let all = [&host, &ann, &old];
        let mut given: Given = vec![Vec::new(); 3];

        // The host's room is listed, and found; its own computer does not list it.
        let room = Room { id: 77, owner: "Host".into(), players: 1, max: 8, flags: 0, rest: b"mp_harbor".to_vec() };
        host.keeping(Some(room.clone()));
        ann.search(1);
        run(&all, &world, &mut given, "found", |w, _| !w.found.is_empty());
        let (request, rooms) = world.lock().unwrap().found.remove(0);
        assert_eq!((request, rooms.len()), (1, 1));
        let (seen, door) = rooms[0].clone();
        assert_eq!(seen, room);
        assert_eq!(door.ip[..2], [100, 64]);
        host.search(2);
        run(&all, &world, &mut given, "the host's search", |w, _| !w.found.is_empty());
        assert!(world.lock().unwrap().found.remove(0).1.is_empty());

        // Ann asks to come in: the line is made, and what the game sent goes on it.
        assert!(ann.outbound(b"JOIN Ann", door));
        assert!(ann.outbound(b"and more", door));
        run(&all, &world, &mut given, "Ann's join", |_, g| g[0].len() == 2);
        let ann_at = given[0][0].1;
        assert_eq!(given[0].iter().map(|g| g.0.as_slice()).collect::<Vec<_>>(), [&b"JOIN Ann"[..], b"and more"]);
        assert!(given[0].iter().all(|g| g.1 == ann_at) && ann_at.ip[..2] == [100, 64]);
        assert!(host.admit(ann_at, "ann") && !host.admit(ann_at, "Bob"));
        // Nothing went in the clear.
        assert!(world.lock().unwrap().wire.is_empty());

        // Long datagrams, both ways.
        let long: Vec<u8> = (0..3000u32).map(|n| n as u8).collect();
        assert!(host.outbound(&long, ann_at) && ann.outbound(&long, door));
        run(&all, &world, &mut given, "long ones", |_, g| g[0].len() == 3 && g[1].len() == 1);
        assert_eq!((given[0][2].clone(), given[1][0].clone()), ((long.clone(), ann_at), (long, door)));

        // The room changes: Beholder hears of it.
        host.keeping(Some(Room { players: 2, ..room.clone() }));
        assert_eq!(world.lock().unwrap().listed.as_ref().map(|l| l.3), Some(2));

        // Another build of the game is not let in.
        old.search(3);
        run(&all, &world, &mut given, "Old's search", |w, _| !w.found.is_empty());
        let old_door = world.lock().unwrap().found.remove(0).1[0].1;
        old.outbound(b"JOIN Old", old_door);
        run(&all, &world, &mut given, "Old's refusal", |w, _| !w.unreachable.is_empty());
        assert_eq!(world.lock().unwrap().unreachable.remove(0), (2, old_door, true));

        // Ann is put out: her line ends, and she is not let in again.
        host.gone(ann_at, true);
        run(&all, &world, &mut given, "the end of Ann's line", |w, _| w.wire.is_empty());
        assert!(ann.lock().host.is_none());
        ann.outbound(b"JOIN Ann", door);
        run(&all, &world, &mut given, "Ann's refusal", |w, _| !w.unreachable.is_empty());
        assert_eq!(world.lock().unwrap().unreachable.remove(0), (1, door, true));
        assert_eq!(given[0].len(), 3, "the host's game heard nothing more of her");

        // Without a path, a join ends at once.
        world.lock().unwrap().cut = true;
        ann.outbound(b"JOIN Ann", door);
        run(&all, &world, &mut given, "no path", |w, _| !w.unreachable.is_empty());
        assert_eq!(world.lock().unwrap().unreachable.remove(0), (1, door, false));

        // The room closes.
        host.keeping(None);
        assert!(world.lock().unwrap().listed.is_none());
    }
}
