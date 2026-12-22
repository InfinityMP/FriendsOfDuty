//! The console's rooms, connections and sockets between players, over our own network (`fod-net`).
//!
//! The game asks for something and gets a number; the answer comes to a function of its own with a key, by which it
//! then fetches what there is to read. What happens in a room comes the same way. All of that runs on the thread that
//! asks the system for news.

use crate::guest::{bytes, give, read, write};
use crate::kernel::lock;
use crate::libraries::later;
use crate::machine::{self, Call, machine};
use crate::report;
use crate::syscalls::a;
use fod_net::provider::Provider;
use fod_net::room::{Attribute, Group, Listing, Member, Room, Settings, change};
use fod_net::{Cause, Event, Net, Refusal};
use fod_ppu::cpu::Cpu;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Only the same game finds itself: "FD", and a number that goes up when copies no longer understand each other.
const BUILD: u64 = 0x4644_0001;

const CONTEXT: u16 = 1;
const SERVER: u16 = 1;
const WORLD: u32 = 1;

const NOT_A_ROOM: u64 = 0x8002_2335;
const NO_EVENT: u64 = 0x8002_2339;
const NO_CONNECTION: u64 = 0x8002_A80E;
const TOO_SMALL: u64 = 0x8002_230A;

/// The first numbers of what the game writes about a room, by who may read it.
const SEARCHABLE: std::ops::Range<u16> = 0x54..0x55;

mod event {
    pub const WORLDS: u16 = 0x0002;
    pub const SET_EXTERNAL: u16 = 0x0004;
    pub const CREATE: u16 = 0x0101;
    pub const JOIN: u16 = 0x0102;
    pub const LEAVE: u16 = 0x0103;
    pub const KICK: u16 = 0x0105;
    pub const SEARCH: u16 = 0x0106;
    pub const SET_INTERNAL: u16 = 0x0109;
    pub const SET_MEMBER: u16 = 0x010B;
    pub const JOINED: u16 = 0x1101;
    pub const LEFT: u16 = 0x1102;
    pub const KICKED: u16 = 0x1103;
    pub const CLOSED: u16 = 0x1104;
    pub const ROOM: u16 = 0x1106;
    pub const MEMBER: u16 = 0x1107;
    pub const DEAD: u16 = 0x5101;
    pub const ESTABLISHED: u16 = 0x5102;
    pub const STARTED: u16 = 0x6F02;
}

/// A function of the game and the word it wants with every call.
type Function = (u32, u64);

#[derive(Default)]
struct State {
    request: u32,
    key: u32,
    /// What can be fetched by a key.
    data: HashMap<u32, Blob>,
    usual: Function,
    on_context: Function,
    on_room: Function,
    on_signal: Function,
    on_connection: Function,
    /// Searches and joins on their way: whom to tell, and what of the search the game wants.
    asked: HashMap<u32, (Function, Option<Search>)>,
    room: u64,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(lock(&STATE).get_or_insert_default())
}

/// Another network than the local one, as a plugin brings it.
static PROVIDER: OnceLock<Arc<dyn Provider>> = OnceLock::new();
/// The name a plugin gave the player.
static GIVEN_NAME: OnceLock<String> = OnceLock::new();

/// Has `provider` find rooms and carry what goes between players. Only before anybody wanted the network.
pub fn provide(provider: Arc<dyn Provider>) -> bool {
    NET.get().is_none() && PROVIDER.set(provider).is_ok()
}

/// The network a plugin brought, if one did: it may keep friends and leaderboards too.
pub(crate) fn provider() -> Option<&'static Arc<dyn Provider>> {
    PROVIDER.get()
}

/// The name others see for the player, instead of the one kept in their folder. Only before anybody wanted the
/// network.
pub fn rename(name: &str) -> bool {
    NET.get().is_none() && fod_net::room::name(name).is_some() && GIVEN_NAME.set(name.into()).is_ok()
}

/// The player's name: given by a plugin, or made up once and kept in their folder. It never is that of the computer's
/// user.
fn name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        if let Some(given) = GIVEN_NAME.get() {
            return given.clone();
        }
        let file = machine().user.join("name.txt");
        let kept = std::fs::read_to_string(&file).ok().and_then(|n| fod_net::room::name(n.trim()));
        kept.unwrap_or_else(|| {
            let new = fod_net::new_name();
            if let Err(e) = std::fs::write(&file, &new) {
                report::log(&format!("{}: {e}", file.display()));
            }
            new
        })
    })
}

static NET: OnceLock<Option<Net>> = OnceLock::new();

/// The network, from the first time somebody wants to play with others.
fn net() -> Option<&'static Net> {
    let provider = PROVIDER.get().cloned();
    let network = if provider.is_some() { "a mod's network" } else { "the local network" };
    let start = || match Net::start_with(name(), BUILD, provider) {
        Ok(n) => {
            report::log(&format!("on {network} as {}, port {}", n.name(), n.port()));
            if !n.is_found() && PROVIDER.get().is_none() {
                report::log("all our ports are taken by others: nobody will find a room made here");
            }
            Some(n)
        }
        Err(e) => {
            report::log(&format!("no network: {e}"));
            None
        }
    };
    NET.get_or_init(start).as_ref()
}

/// The program ends.
pub fn goodbye() {
    if let Some(Some(n)) = NET.get() {
        n.goodbye();
    }
}

/// Something with pointers in it, before it has a place in the game's memory.
#[derive(Default)]
struct Blob {
    bytes: Vec<u8>,
    pointers: Vec<(usize, usize)>,
}

impl Blob {
    /// Room for something, on a multiple of 8 as numbers of 8 bytes need.
    fn room(&mut self, size: usize) -> usize {
        let at = self.bytes.len().next_multiple_of(8);
        self.bytes.resize(at + size, 0);
        at
    }
    fn put(&mut self, at: usize, v: &[u8]) {
        self.bytes[at..at + v.len()].copy_from_slice(v);
    }
    fn u8(&mut self, at: usize, v: u8) {
        self.put(at, &[v]);
    }
    fn u16(&mut self, at: usize, v: u16) {
        self.put(at, &v.to_be_bytes());
    }
    fn u32(&mut self, at: usize, v: u32) {
        self.put(at, &v.to_be_bytes());
    }
    fn u64(&mut self, at: usize, v: u64) {
        self.put(at, &v.to_be_bytes());
    }
    fn pointer(&mut self, at: usize, to: usize) {
        self.pointers.push((at, to));
    }
    /// Some of the same kind, one after another, with the pointer to them and their number at `at`.
    fn array<T>(&mut self, at: usize, size: usize, all: &[T], each: impl Fn(&mut Self, usize, &T)) {
        self.u32(at + 4, all.len() as u32);
        if all.is_empty() {
            return;
        }
        let first = self.room(size * all.len());
        self.pointer(at, first);
        for (n, x) in all.iter().enumerate() {
            each(self, first + n * size, x);
        }
    }
    fn data(&mut self, at: usize, data: &[u8]) {
        if !data.is_empty() {
            let to = self.room(data.len());
            self.put(to, data);
            self.pointer(at, to);
            self.u32(at + 4, data.len() as u32);
        }
    }
    fn write(&self, at: u32) {
        bytes(at, self.bytes.len()).copy_from_slice(&self.bytes);
        for &(from, to) in &self.pointers {
            write(at + from as u32, at + to as u32);
        }
    }

    fn attribute(&mut self, at: usize, a: &Attribute) {
        self.u16(at, a.id);
        self.data(at + 4, &a.data);
    }

    /// Who somebody is: their name for the console, and the one it shows.
    fn user(&mut self, at: usize, name: &str) {
        self.put(at, &id_of(name));
        let shown = self.room(48);
        self.put(shown, name.as_bytes());
        self.pointer(at + 36, shown);
        let picture = self.room(128);
        self.pointer(at + 40, picture);
    }

    fn group(&mut self, at: usize, number: usize, g: &Group, players: u32) {
        self.u8(at, number as u8 + 1);
        self.u8(at + 2, g.label.is_some().into());
        self.put(at + 4, &g.label.unwrap_or_default());
        self.u32(at + 12, g.slots);
        self.u32(at + 16, players);
    }

    fn member(&mut self, at: usize, m: &Member, room: &Room) {
        self.user(at + 4, &m.name);
        self.u64(at + 48, m.since);
        self.u16(at + 56, m.id);
        self.u8(at + 58, m.team);
        if let Some(g) = room.settings.groups.get(usize::from(m.group)) {
            let group = self.room(20);
            self.group(group, m.group.into(), g, room.in_group(m.group.into()));
            self.pointer(at + 60, group);
        }
        self.u8(at + 64, 2); // an ordinary router
        self.u32(at + 68, m.flags | if m.id == room.owner { 0x8000_0000 } else { 0 });
        // The place for it is always there, also when they have written nothing.
        let nothing = [Attribute { id: 0x59, data: Vec::new() }];
        let all = if m.attributes.is_empty() { &nothing[..] } else { &m.attributes };
        self.array(at + 72, 24, all, |b, at, x| {
            b.u64(at, m.since);
            b.attribute(at + 8, x);
        });
    }

    /// All there is to know about a room, for somebody in it. At its beginning is a pointer to it.
    fn inside(room: &Room, me: u16) -> Self {
        let mut b = Self::default();
        let start = b.room(40);
        let at = b.room(72);
        b.pointer(start, at);
        b.u16(at, SERVER);
        b.u32(at + 4, WORLD);
        b.u64(at + 16, room.id);
        b.u32(at + 32, room.settings.max);
        let members: Vec<_> = room.members.iter().map(|m| (m, b.room(80))).collect();
        for (n, (m, place)) in members.iter().enumerate() {
            b.member(*place, m, room);
            if let Some(next) = members.get(n + 1) {
                b.pointer(*place, next.1);
            }
            if n == 0 {
                b.pointer(at + 36, *place);
            }
            if m.id == me {
                b.pointer(at + 44, *place);
            }
            if m.id == room.owner {
                b.pointer(at + 48, *place);
            }
        }
        b.u32(at + 40, members.len() as u32);
        let groups: Vec<_> = room.settings.groups.iter().enumerate().collect();
        b.array(at + 52, 20, &groups, |b, at, (n, g)| b.group(at, *n, g, room.in_group(*n)));
        b.u32(at + 60, room.settings.flags);
        b.array(at + 64, 24, &room.settings.internal, |b, at, x| {
            b.u16(at + 8, room.owner);
            b.attribute(at + 12, x);
        });
        b
    }

    /// About one member. The same begins the news of who came, who went and who changed.
    fn about(m: &Member, room: &Room, cause: u8) -> Self {
        let mut b = Self::default();
        let start = b.room(40);
        let at = b.room(80);
        b.pointer(start, at);
        b.member(at, m, room);
        b.u8(start + 4, cause);
        b
    }

    fn found(list: &[Listing], s: &Search) -> Self {
        let mut b = Self::default();
        let start = b.room(16);
        let fitting: Vec<_> = list.iter().filter(|l| s.fits(l)).collect();
        let shown = fitting.iter().skip(s.first as usize - 1).take(s.most as usize).collect::<Vec<_>>();
        b.u32(start, s.first);
        b.u32(start + 4, fitting.len() as u32);
        b.u32(start + 8, shown.len() as u32);
        let mut before = start + 12;
        for l in shown {
            let at = b.room(88);
            b.pointer(before, at);
            before = at;
            b.u16(at + 4, SERVER);
            b.u32(at + 8, WORLD);
            b.u16(at + 12, l.max as u16);
            b.u64(at + 24, l.id);
            b.u16(at + 32, (l.max as u16).saturating_sub(l.players));
            b.u16(at + 34, l.max as u16);
            b.u16(at + 38, l.players);
            let owner = b.room(44);
            b.user(owner, &l.owner);
            b.pointer(at + 48, owner);
            let groups: Vec<_> = l.groups.iter().enumerate().collect();
            b.array(at + 52, 20, &groups, |b, at, (n, g)| b.group(at, *n, &g.0, g.1));
            b.u32(at + 60, l.flags);
            let numbers: Vec<_> = l.numbers.iter().filter(|x| s.wanted.contains(&x.0)).collect();
            b.array(at + 64, 8, &numbers, |b, at, x| {
                b.u16(at, x.0);
                b.u32(at + 4, x.1);
            });
            let (search, other): (Vec<_>, Vec<_>) =
                l.external.iter().filter(|x| s.wanted.contains(&x.id)).partition(|x| SEARCHABLE.contains(&x.id));
            b.array(at + 72, 12, &search, |b, at, x| b.attribute(at, x));
            b.array(at + 80, 12, &other, |b, at, x| b.attribute(at, x));
        }
        b
    }
}

/// Which rooms the game looks for, and what it wants to know of them.
struct Search {
    first: u32,
    most: u32,
    flags: (u32, u32),
    numbers: Vec<(u8, u16, u32)>,
    wanted: Vec<u16>,
}

impl Search {
    fn read(r: u32) -> Self {
        let word = read::<u32>;
        let numbers = |n| word(r + 32) + n * 12;
        Self {
            first: word(r + 16).max(1),
            most: word(r + 20),
            flags: (word(r + 24), word(r + 28)),
            numbers: (0..word(r + 36)).map(numbers).map(|f| (read(f), read(f + 4), word(f + 8))).collect(),
            wanted: (0..word(r + 52)).map(|n| read(word(r + 48) + n * 2)).collect(),
        }
    }

    fn fits(&self, l: &Listing) -> bool {
        let number = |&(how, id, than): &(u8, u16, u32)| {
            l.numbers.iter().find(|n| n.0 == id).is_some_and(|&(_, is)| match how {
                1 => is == than,
                2 => is != than,
                3 => is < than,
                4 => is <= than,
                5 => is > than,
                6 => is >= than,
                _ => false,
            })
        };
        l.flags & self.flags.0 == self.flags.1 & self.flags.0 && self.numbers.iter().all(number)
    }
}

/// A name as the console carries it: 16 letters, an end, and what is not used.
fn id_of(name: &str) -> [u8; 36] {
    let mut id = [0; 36];
    id[..name.len()].copy_from_slice(name.as_bytes());
    id
}

fn name_of(id: u32) -> String {
    String::from_utf8_lossy(bytes(id, 16)).trim_end_matches('\0').into()
}

/// An address for each member that no other computer has: the game tells them apart by it.
const ADDRESSES: u32 = 0x6440_0000;

fn attributes(at: u32) -> Vec<Attribute> {
    let one = |n| {
        let at = read::<u32>(at) + n * 12;
        Attribute { id: read(at), data: bytes(read(at + 4), read::<u32>(at + 8) as usize).to_vec() }
    };
    (0..read::<u32>(at + 4)).map(one).collect()
}

fn numbers(at: u32) -> Vec<(u16, u32)> {
    let one = |n| {
        let at = read::<u32>(at) + n * 8;
        (read(at), read(at + 4))
    };
    (0..read::<u32>(at + 4)).map(one).collect()
}

fn label(at: u32) -> Option<[u8; 8]> {
    let at = read::<u32>(at);
    (at != 0).then(|| bytes(at, 8).try_into().expect("8 bytes"))
}

/// Keeps `blob` for the game to fetch, and gives its key and its size.
fn keep(blob: Option<Blob>) -> (u32, usize) {
    let Some(b) = blob else { return (0, 0) };
    state(|s| {
        s.key += 1;
        let size = b.bytes.len();
        s.data.insert(s.key, b);
        (s.key, size)
    })
}

fn answer(c: &mut Cpu, to: Function, request: u32, what: u16, error: u32, blob: Option<Blob>) {
    let (key, size) = keep(blob);
    if to.0 != 0 {
        let with = [CONTEXT.into(), request.into(), what.into(), key.into(), i64::from(error as i32) as u64];
        machine::call(c, to.0, &[&with[..], &[size as u64, to.1]].concat());
    }
}

fn room_news(c: &mut Cpu, room: u64, what: u16, error: u32, blob: Blob) {
    let (to, (key, size)) = (state(|s| s.on_room), keep(Some(blob)));
    if to.0 != 0 {
        let error = i64::from(error as i32) as u64;
        machine::call(c, to.0, &[CONTEXT.into(), room, what.into(), key.into(), error, size as u64, to.1]);
    }
}

fn signal(c: &mut Cpu, room: u64, member: u16, what: u16) {
    let to = state(|s| s.on_signal);
    if to.0 != 0 {
        machine::call(c, to.0, &[CONTEXT.into(), room, member.into(), what.into(), 0, to.1]);
    }
}

/// Takes a request of the game's: its number, and whom to tell.
fn request(c: &Cpu) -> (u32, Function) {
    let own = a(c, 2);
    let to = if own != 0 { (read(own), u64::from(read::<u32>(own + 4))) } else { (0, 0) };
    let (n, usual) = state(|s| {
        s.request += 1;
        (s.request, s.usual)
    });
    give(a(c, 3), n);
    (n, if to.0 != 0 { to } else { usual })
}

/// Takes a request and answers it with the next news.
fn at_once(c: &Cpu, what: u16, blob: Option<Blob>) -> u64 {
    let (n, to) = request(c);
    later(move |c| answer(c, to, n, what, 0, blob));
    0
}

/// Tells the game what happened on the network since the last time.
pub(crate) fn news(c: &mut Cpu) {
    let Some(Some(net)) = NET.get() else { return };
    for e in net.events() {
        let room = state(|s| s.room);
        match e {
            Event::Found(n, list) => {
                if let Some((to, Some(search))) = state(|s| s.asked.remove(&n)) {
                    report::log(&format!("rooms found: {}", list.len()));
                    answer(c, to, n, event::SEARCH, 0, Some(Blob::found(&list, &search)));
                }
            }
            Event::Chosen(n, listing) => {
                if let Some((to, Some(search))) = state(|s| s.asked.remove(&n)) {
                    report::log("the room the player chose was found");
                    let any =
                        Search { first: 1, most: search.most.max(1), flags: (0, 0), numbers: Vec::new(), ..search };
                    answer(c, to, n, event::SEARCH, 0, Some(Blob::found(&[listing], &any)));
                }
            }
            Event::Entered(n, room, me) => {
                report::log(&format!("in a room with {} players", room.members.len()));
                if let Some((to, _)) = state(|s| {
                    s.room = room.id;
                    s.asked.remove(&n)
                }) {
                    answer(c, to, n, event::JOIN, 0, Some(Blob::inside(&room, me)));
                }
            }
            Event::Refused(n, why) => {
                report::log(&format!("the room was not entered: {why:?}"));
                let error = match why {
                    Refusal::Full => 0x8002_2B19,
                    Refusal::Kicked | Refusal::NotAllowed => 0x8002_2B08,
                    Refusal::NoAnswer => 0x8002_233C,
                    Refusal::NoSuchRoom | Refusal::OtherVersion | Refusal::NameTaken => 0x8002_2B13,
                };
                if let Some((to, _)) = state(|s| s.asked.remove(&n)) {
                    answer(c, to, n, event::JOIN, error, None);
                }
            }
            Event::Joined(m) => about(c, net, room, event::JOINED, &m, 0),
            Event::Left(m, cause) => {
                if cause == Cause::Lost {
                    signal(c, room, m.id, event::DEAD);
                }
                about(c, net, room, event::LEFT, &m, cause_of(cause));
            }
            Event::Member(m, _) => about(c, net, room, event::MEMBER, &m, 0),
            Event::Room(r, _) => {
                let me = net.room().map_or(r.owner, |r| r.1);
                room_news(c, room, event::ROOM, 0, Blob::inside(&r, me));
            }
            Event::Kicked => gone(c, room, event::KICKED, Cause::Kicked),
            Event::Closed(cause) => gone(c, room, event::CLOSED, cause),
            Event::Connected(member) => signal(c, room, member, event::ESTABLISHED),
        }
    }
}

fn cause_of(c: Cause) -> u8 {
    match c {
        Cause::Left => 1,
        Cause::Kicked => 2,
        Cause::Lost => 5,
    }
}

fn about(c: &mut Cpu, net: &Net, room: u64, what: u16, m: &Member, cause: u8) {
    // We may be out of it by now. Then the game, which does not know yet, hears of the end next.
    if let Some((r, _)) = net.room() {
        report::log(&format!("in the room: {} ({what:#x}), now {}", m.name, r.members.len()));
        room_news(c, room, what, 0, Blob::about(m, &r, cause));
    }
}

fn gone(c: &mut Cpu, room: u64, what: u16, cause: Cause) {
    report::log(&format!("out of the room: {cause:?}"));
    state(|s| s.room = 0);
    let mut b = Blob::default();
    let start = b.room(40);
    b.u8(start, cause_of(cause));
    room_news(c, room, what, 0, b);
}

fn create(c: &mut Cpu) -> u64 {
    let r = a(c, 1);
    let word = read::<u32>;
    let group = |n| {
        let g = word(r + 60) + n * 16;
        let label = bytes(g + 5, 8).try_into().expect("8 bytes");
        Group { label: (read::<u8>(g + 4) != 0).then_some(label), slots: word(g) }
    };
    let settings = Settings {
        max: word(r + 16),
        flags: word(r + 20),
        groups: (0..word(r + 64)).map(group).collect(),
        internal: attributes(r + 24),
        numbers: numbers(r + 32),
        external: [attributes(r + 40), attributes(r + 48)].concat(),
    };
    let Some(net) = net() else { return NOT_A_ROOM };
    let room = net.create(settings, read(r + 100), attributes(r + 92), label(r + 88));
    report::log(&format!("made a room for {} players", room.settings.max));
    state(|s| s.room = room.id);
    at_once(c, event::CREATE, Some(Blob::inside(&room, room.owner)))
}

fn search(c: &mut Cpu) -> u64 {
    let Some(net) = net() else { return NOT_A_ROOM };
    let wanted = Search::read(a(c, 1));
    let (n, to) = request(c);
    state(|s| s.asked.insert(n, (to, Some(wanted))));
    net.search(n);
    0
}

fn join(c: &mut Cpu) -> u64 {
    let Some(net) = net() else { return NOT_A_ROOM };
    let r = a(c, 1);
    let (n, to) = request(c);
    state(|s| s.asked.insert(n, (to, None)));
    net.join(n, read(r), read(r + 44), &attributes(r + 16), label(r + 12));
    0
}

fn leave(c: &mut Cpu) -> u64 {
    let id = read::<u64>(a(c, 1));
    if let Some(Some(net)) = NET.get() {
        net.leave();
    }
    state(|s| s.room = 0);
    let mut b = Blob::default();
    let at = b.room(8);
    b.u64(at, id);
    at_once(c, event::LEAVE, Some(b))
}

fn set_external(c: &mut Cpu) -> u64 {
    let r = a(c, 1);
    let Some((net, _)) = here(read(r)) else { return NOT_A_ROOM };
    let (new, more) = (numbers(r + 8), [attributes(r + 16), attributes(r + 24)].concat());
    net.change_room(|s| {
        for n in new {
            s.numbers.retain(|o| o.0 != n.0);
            s.numbers.push(n);
        }
        change(&mut s.external, &more);
    });
    at_once(c, event::SET_EXTERNAL, None)
}

fn set_internal(c: &mut Cpu) -> u64 {
    let r = a(c, 1);
    let Some((net, _)) = here(read(r)) else { return NOT_A_ROOM };
    let (which, flags, new) = (read::<u32>(r + 8), read::<u32>(r + 12), attributes(r + 16));
    net.change_room(|s| {
        s.flags = s.flags & !which | flags & which;
        change(&mut s.internal, &new);
    });
    at_once(c, event::SET_INTERNAL, None)
}

fn set_member(c: &mut Cpu) -> u64 {
    let r = a(c, 1);
    let Some((net, _)) = here(read(r)) else { return NOT_A_ROOM };
    let team = read::<u8>(r + 10);
    net.change_me((read(r + 16), read(r + 20)), (team != 0).then_some(team), &attributes(r + 24));
    at_once(c, event::SET_MEMBER, None)
}

fn kick(c: &mut Cpu) -> u64 {
    let r = a(c, 1);
    let Some((net, _)) = here(read(r)) else { return NOT_A_ROOM };
    net.kick(read(r + 8));
    at_once(c, event::KICK, None)
}

/// The room we are in, if it is the one the game means.
fn here(id: u64) -> Option<(&'static Net, Room)> {
    let net = NET.get()?.as_ref()?;
    net.room().filter(|r| r.0.id == id).map(|r| (net, r.0))
}

fn worlds(c: &mut Cpu) -> u64 {
    let mut b = Blob::default();
    let start = b.room(8);
    b.array(start, 60, &[WORLD], |b, at, w| b.u32(at, *w));
    at_once(c, event::WORLDS, Some(b))
}

fn fetch(c: &mut Cpu) -> u64 {
    let (key, at, size) = (a(c, 1), a(c, 2), a(c, 3) as usize);
    let Some(b) = state(|s| s.data.remove(&key)) else { return NO_EVENT };
    if b.bytes.len() > size {
        report::log(&format!("the game has room for {size} of the {} bytes of an answer", b.bytes.len()));
        return TOO_SMALL;
    }
    b.write(at);
    b.bytes.len() as u64
}

fn register(c: &Cpu, set: impl FnOnce(&mut State, Function)) -> u64 {
    let f = (a(c, 1), c.gpr[5]);
    state(|s| set(s, f));
    0
}

/// Connections have the number of the member at their other end, and one more bit so that it never is 0.
const CONNECTION: u32 = 0x1_0000;

fn connect(c: &mut Cpu) -> u64 {
    let (who, out) = (name_of(a(c, 1)), a(c, 2));
    let id = here(state(|s| s.room)).and_then(|r| r.1.members.iter().find(|m| m.name == who).map(|m| m.id));
    let Some(id) = id else { return NO_CONNECTION };
    let number = CONNECTION | u32::from(id);
    write(out, number);
    later(move |c| {
        let to = state(|s| s.on_connection);
        if to.0 != 0 {
            machine::call(c, to.0, &[1, number.into(), 1, 0, to.1]);
        }
    });
    0
}

fn connection(c: &mut Cpu) -> u64 {
    let member = a(c, 1) as u16;
    let there = here(state(|s| s.room)).is_some_and(|r| r.1.member(member).is_some());
    give(a(c, 2), if there { 2u32 } else { 0 });
    if there {
        give(a(c, 3), ADDRESSES | u32::from(member));
        give(a(c, 4), 3658u16);
    }
    0
}

/// The only socket there is: between players.
const SOCKET: u32 = 1;

fn send(c: &mut Cpu) -> u64 {
    let (data, len, to) = (a(c, 1), a(c, 2) as usize, a(c, 4));
    if a(c, 0) != SOCKET || to == 0 {
        return u64::MAX;
    }
    let address = read::<u32>(to + 4);
    if let Some(Some(net)) = NET.get()
        && address & 0xFFFF_0000 == ADDRESSES
    {
        net.send(address as u16, bytes(data, len));
    }
    len as u64
}

fn receive(c: &mut Cpu) -> u64 {
    let (data, len, from, size) = (a(c, 1), a(c, 2) as usize, a(c, 4), a(c, 5));
    let Some((member, packet)) = NET.get().and_then(Option::as_ref).and_then(Net::receive) else { return u64::MAX };
    let n = packet.len().min(len);
    bytes(data, n).copy_from_slice(&packet[..n]);
    if from != 0 {
        bytes(from, 16).fill(0);
        write(from, 16u8);
        write(from + 1, 2u8);
        write(from + 2, 3658u16);
        write(from + 4, ADDRESSES | u32::from(member));
        write(from + 8, 28960u16);
        give(size, 16u32);
    }
    n as u64
}

pub const LIST: &[(&str, Call)] = &[
    ("sceNpManagerGetStatus", |c| {
        write(a(c, 0), 3u32); // signed in: a name is all it takes here
        0
    }),
    ("sceNpManagerGetNpId", |c| {
        bytes(a(c, 0), 36).copy_from_slice(&id_of(name()));
        0
    }),
    ("sceNpManagerGetChatRestrictionFlag", |c| {
        write(a(c, 0), 0u32);
        0
    }),
    ("sceNpManagerGetContentRatingFlag", |c| {
        write(a(c, 0), 0u32);
        write(a(c, 1), 18u32);
        0
    }),
    ("sceNpMatching2Init2", |_| 0),
    ("sceNpMatching2Term2", |_| 0),
    ("sceNpMatching2CreateContext", |c| {
        write(a(c, 3), CONTEXT);
        0
    }),
    ("sceNpMatching2DestroyContext", |_| 0),
    ("sceNpMatching2ContextStart", |_| {
        later(|c| {
            let to = state(|s| s.on_context);
            if to.0 != 0 {
                machine::call(c, to.0, &[CONTEXT.into(), event::STARTED.into(), 11, 0, to.1]);
            }
        });
        0
    }),
    ("sceNpMatching2RegisterContextCallback", |c| register(c, |s, f| s.on_context = f)),
    ("sceNpMatching2RegisterRoomEventCallback", |c| register(c, |s, f| s.on_room = f)),
    ("sceNpMatching2RegisterSignalingCallback", |c| register(c, |s, f| s.on_signal = f)),
    ("sceNpMatching2SetDefaultRequestOptParam", |c| {
        let o = a(c, 1);
        state(|s| s.usual = (read(o), read::<u32>(o + 4).into()));
        0
    }),
    ("sceNpMatching2GetServerIdListLocal", |c| {
        if a(c, 1) != 0 && a(c, 2) > 0 {
            write(a(c, 1), SERVER);
        }
        1
    }),
    ("sceNpMatching2GetWorldInfoList", worlds),
    ("sceNpMatching2GetEventData", fetch),
    ("sceNpMatching2CreateJoinRoom", create),
    ("sceNpMatching2SearchRoom", search),
    ("sceNpMatching2JoinRoom", join),
    ("sceNpMatching2LeaveRoom", leave),
    ("sceNpMatching2KickoutRoomMember", kick),
    ("sceNpMatching2SetRoomDataExternal", set_external),
    ("sceNpMatching2SetRoomDataInternal", set_internal),
    ("sceNpMatching2SetRoomMemberDataInternal", set_member),
    ("sceNpSignalingCreateCtx", |c| {
        let f = (a(c, 1), c.gpr[5]);
        state(|s| s.on_connection = f);
        write(a(c, 3), 1u32);
        0
    }),
    ("sceNpSignalingDestroyCtx", |_| 0),
    ("sceNpSignalingActivateConnection", connect),
    ("sceNpSignalingGetConnectionStatus", connection),
    // The line itself goes with the room.
    ("sceNpSignalingTerminateConnection", |_| 0),
    ("socket", |c| if a(c, 1) == 6 { SOCKET.into() } else { u64::MAX }),
    ("bind", |_| 0),
    ("setsockopt", |_| 0),
    ("sendto", send),
    ("recvfrom", receive),
    ("socketclose", |_| 0),
    // Shows how the console signs in, which it did already.
    ("cellNetCtlNetStartDialogLoadAsync", |_| {
        crate::libraries::system_event(0x0801, 0);
        crate::libraries::system_event(0x0802, 0);
        0
    }),
    ("cellNetCtlNetStartDialogUnloadAsync", |c| {
        give(a(c, 0) + 4, 0u32);
        crate::libraries::system_event(0x0803, 0);
        0
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn word(b: &Blob, at: usize) -> usize {
        u32::from_be_bytes(b.bytes[at..at + 4].try_into().unwrap()) as usize
    }

    fn follow(b: &Blob, at: usize) -> usize {
        b.pointers.iter().find(|p| p.0 == at).expect("a pointer").1
    }

    fn room() -> Room {
        let member = |id, name: &str, group| Member {
            id,
            name: name.into(),
            team: 0,
            group,
            flags: 0,
            attributes: vec![Attribute { id: 0x59, data: vec![0, 0, 0, id as u8] }],
            since: 5,
        };
        let groups = vec![Group { label: Some(*b"players\0"), slots: 7 }, Group { label: None, slots: 1 }];
        let internal = vec![Attribute { id: 87, data: vec![9; 20] }];
        let numbers = vec![(76, 2), (77, 4)];
        let external = vec![Attribute { id: 85, data: b"host".to_vec() }, Attribute { id: 84, data: vec![1] }];
        let settings = Settings { max: 8, groups, internal, numbers, external, ..Default::default() };
        Room { id: 0xABCD, settings, owner: 1, members: vec![member(1, "Ann", 0), member(4, "Bob", 1)] }
    }

    #[test]
    fn a_room_lies_as_the_game_reads_it() {
        let b = Blob::inside(&room(), 4);
        let r = follow(&b, 0);
        assert_eq!((word(&b, r + 20), word(&b, r + 32), word(&b, r + 40)), (0xABCD, 8, 2));
        let first = follow(&b, r + 36);
        let second = follow(&b, first);
        assert_eq!((follow(&b, r + 48), follow(&b, r + 44)), (first, second));
        assert_eq!((&b.bytes[second + 4..][..4], b.bytes[second + 57]), (&b"Bob\0"[..], 4));
        assert_eq!(&b.bytes[follow(&b, second + 40)..][..4], b"Bob\0");
        assert_eq!(word(&b, follow(&b, second + 60) + 12), 1);
        assert_eq!(word(&b, first + 68), 0x8000_0000);
        let mine = follow(&b, second + 72);
        assert_eq!((word(&b, second + 76), b.bytes[follow(&b, mine + 12) + 3]), (1, 4));
        assert_eq!(b.bytes[follow(&b, follow(&b, r + 64) + 16)..][..20], [9; 20]);
    }

    #[test]
    fn a_search_finds_what_fits() {
        let mut search =
            Search { first: 1, most: 20, flags: (0, 0), numbers: vec![(1, 76, 2)], wanted: vec![77, 84, 85] };
        let list = [room().listing()];
        let b = Blob::found(&list, &search);
        let r = follow(&b, 12);
        assert_eq!((word(&b, 4), word(&b, 8), word(&b, r + 28)), (1, 1, 0xABCD));
        assert_eq!((word(&b, r + 68), word(&b, r + 76), word(&b, r + 84)), (1, 1, 1));
        assert_eq!(word(&b, follow(&b, r + 64) + 4), 4);
        assert_eq!(&b.bytes[follow(&b, follow(&b, r + 80) + 4)..][..4], b"host");
        search.numbers.push((5, 77, 4));
        assert_eq!(word(&Blob::found(&list, &search), 8), 0);
    }
}
