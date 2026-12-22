//! Players, rooms and what goes between them.
//!
//! Without any plugin that is the local network: rooms are found by asking everybody on it, and players reach each
//! other directly. The one who made a room keeps it, as their game also runs the match, and the others have a line to
//! them only. A [`provider`] finds rooms and paths in another way; rooms ([`room`]) and lines ([`link`]) stay.
//!
//! Nothing here is hidden from others on the same network. Online play needs more, see section 6.4 of the design: a
//! provider brings it.

pub mod bytes;
pub mod link;
pub mod provider;
pub mod room;

use bytes::{Reader, Writer};
use link::{DATA, END, Link, PIECE};
use provider::{Inbound, Provider};
use room::{Attribute, HIDDEN, Listing, Member, Room, Settings, Wire, change, get_name, put_name};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Every datagram begins with this: a mark, and the version of all that follows.
const MARK: &[u8] = b"FoD\x01";
const ASK: u8 = 1;
const HERE: u8 = 2;
/// The first free one is ours; a search asks all of them, so that several games can run on one computer.
const PORTS: std::ops::Range<u16> = 28960..28976;

const SEARCH: Duration = Duration::from_millis(600);
/// A provider that never answers a search: it found nothing.
const PROVIDER_SEARCH: Duration = Duration::from_secs(15);
/// How often a provider hears what others see of our room, at most.
const KEEPING: Duration = Duration::from_millis(100);
/// How long one who wants in waits for an answer, on the local network.
pub const ENTER: Duration = Duration::from_secs(6);
const GOODBYE: Duration = Duration::from_secs(2);
/// Callers who have not said yet who they are.
const STRANGERS: usize = 16;
/// Answers to searches in a second, to all together.
const ANSWERS: u32 = 100;
const PACKETS: usize = 2048;
/// Attributes one member can have.
const ATTRIBUTES: usize = 16;

// Messages, by their first byte. From the one who wants in or is in:
const JOIN: u8 = 1;
const LEAVE: u8 = 2;
const CHANGE_ME: u8 = 3;
// and from the one who keeps the room:
const WELCOME: u8 = 16;
const REFUSED: u8 = 17;
const JOINED: u8 = 18;
const LEFT: u8 = 19;
const MEMBER: u8 = 20;
const ROOM: u8 = 21;
const KICKED: u8 = 22;
const CLOSED: u8 = 23;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NoSuchRoom = 1,
    Full,
    Kicked,
    OtherVersion,
    NameTaken,
    NoAnswer,
    /// The provider would not let them in.
    NotAllowed,
}

/// Those that come in a datagram, by their number.
const REFUSALS: [Refusal; 6] = {
    use Refusal::*;
    [NoSuchRoom, Full, Kicked, OtherVersion, NameTaken, NotAllowed]
};

/// Why somebody is no longer there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Left = 1,
    Kicked,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Answers, with the number the question had.
    Found(u32, Vec<Listing>),
    /// The one room the player chose for the search with that number (an invitation they took): it is shown whatever
    /// the search asked for.
    Chosen(u32, Listing),
    /// We are in, as the member with this number.
    Entered(u32, Room, u16),
    Refused(u32, Refusal),
    /// Others came, went, or changed what is written about them (these attributes).
    Joined(Member),
    Left(Member, Cause),
    Member(Member, Vec<u16>),
    /// The room itself changed.
    Room(Room, Vec<u16>),
    /// We are out, though we did not ask for it.
    Kicked,
    Closed(Cause),
    /// There is a line to this member.
    Connected(u16),
}

struct Peer {
    link: Link,
    at: SocketAddr,
    member: Option<u16>,
    since: Instant,
}

/// What the one who keeps a room asks of whoever wants in.
struct Door<'a> {
    build: u64,
    admit: &'a dyn Fn(&str) -> bool,
}

struct Host {
    room: Room,
    peers: HashMap<u64, Peer>,
    last: u16,
    kicked: HashSet<String>,
}

struct Guest {
    link: Link,
    at: SocketAddr,
    /// The question that is not answered yet, and since when.
    asked: Option<(u32, Instant)>,
    room: Option<Room>,
    me: u16,
}

#[derive(Default)]
enum Role {
    #[default]
    Alone,
    Host(Host),
    Guest(Guest),
}

struct Search {
    request: u32,
    mark: u32,
    since: Instant,
    asked: u32,
    found: Vec<Listing>,
    /// The provider answers it, not the local network.
    provided: bool,
}

#[derive(Default)]
struct State {
    role: Role,
    events: VecDeque<Event>,
    packets: VecDeque<(u16, Vec<u8>)>,
    search: Option<Search>,
    /// Where the rooms are that searches found.
    known: HashMap<u64, SocketAddr>,
    /// Lines that still have a last word to say.
    leaving: Vec<(Link, SocketAddr, Instant)>,
    answers: (Option<Instant>, u32),
}

/// What a provider tells us, at any time.
enum Answer {
    /// Rooms it found, for the search with that number, and where each one's keeper is.
    Found(u32, Vec<(Listing, SocketAddr)>),
    /// The room the player chose, for that search.
    Chosen(u32, Listing, SocketAddr),
    /// There is no path to the keeper at this address, or it would not have us.
    Unreachable(SocketAddr, bool),
}

struct Shared {
    socket: UdpSocket,
    port: u16,
    name: String,
    build: u64,
    state: Mutex<State>,
    provider: Option<Arc<dyn Provider>>,
    /// Apart from the state, so that a provider can answer at any time.
    answers: Mutex<Vec<Answer>>,
}

/// This player, on the network.
#[derive(Clone)]
pub struct Net(Arc<Shared>);

/// What a provider holds of us. It may be used from any thread.
#[derive(Clone)]
pub struct Handle(Weak<Shared>);

impl Handle {
    /// Sends a datagram from our socket, as it is. False if it could not be.
    pub fn send(&self, data: &[u8], to: SocketAddr) -> bool {
        self.0.upgrade().is_some_and(|s| s.socket.send_to(data, to).is_ok())
    }

    pub fn port(&self) -> u16 {
        self.0.upgrade().map_or(0, |s| s.port)
    }

    /// Answers a search: rooms, and the address each one's keeper has for us.
    pub fn found(&self, request: u32, rooms: Vec<(Listing, SocketAddr)>) {
        if let Some(s) = self.0.upgrade() {
            lock(&s.answers).push(Answer::Found(request, rooms));
        }
    }

    /// Answers a search with the one room the player chose, as when they took an invitation to it: the game is shown
    /// it whatever the search asked for.
    pub fn chosen(&self, request: u32, room: Listing, at: SocketAddr) {
        if let Some(s) = self.0.upgrade() {
            lock(&s.answers).push(Answer::Chosen(request, room, at));
        }
    }

    /// The keeper of the room we want into, at `at`, cannot be reached (`refused`: it would not have us): the join ends
    /// now, instead of when we stop waiting.
    pub fn unreachable(&self, at: SocketAddr, refused: bool) {
        if let Some(s) = self.0.upgrade() {
            lock(&s.answers).push(Answer::Unreachable(at, refused));
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn random() -> u64 {
    getrandom::u64().expect("the system gives random numbers")
}

/// A name for somebody who has not chosen one.
pub fn new_name() -> String {
    format!("Soldier-{:04}", random() % 10_000)
}

/// Microseconds since 1970.
fn date() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_micros() as u64)
}

impl Net {
    /// `build` says which game this is: only the same ones find each other.
    pub fn start(name: &str, build: u64) -> io::Result<Self> {
        Self::start_with(name, build, None)
    }

    /// The same, with another network than the local one.
    pub fn start_with(name: &str, build: u64, provider: Option<Arc<dyn Provider>>) -> io::Result<Self> {
        let name = room::name(name).ok_or_else(|| io::Error::other(format!("\"{name}\" cannot be a player's name")))?;
        let free = PORTS.chain([0]).find_map(|p| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, p)).ok());
        let socket = free.ok_or_else(|| io::Error::other("no network"))?;
        socket.set_broadcast(true)?;
        socket.set_read_timeout(Some(Duration::from_millis(5)))?;
        let port = socket.local_addr()?.port();
        let (state, answers) = (Mutex::default(), Mutex::default());
        let shared = Arc::new(Shared { socket, port, name, build, state, provider, answers });
        if let Some(p) = &shared.provider {
            p.start(Handle(Arc::downgrade(&shared)));
        }
        let own = shared.clone();
        std::thread::Builder::new().name("network".into()).spawn(move || own.run())?;
        Ok(Self(shared))
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn port(&self) -> u16 {
        self.0.port
    }

    /// Whether others can find a room of ours: not if other programs had all the ports they ask.
    pub fn is_found(&self) -> bool {
        PORTS.contains(&self.0.port)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state()
    }

    /// What happened since the last call.
    pub fn events(&self) -> Vec<Event> {
        self.state().events.drain(..).collect()
    }

    /// The room we are in, and our number there.
    pub fn room(&self) -> Option<(Room, u16)> {
        match &self.state().role {
            Role::Host(h) => Some((h.room.clone(), h.room.owner)),
            Role::Guest(g) => g.room.clone().map(|r| (r, g.me)),
            Role::Alone => None,
        }
    }

    /// Makes a room of our own, which others can find from now on.
    pub fn create(&self, settings: Settings, team: u8, attributes: Vec<Attribute>, label: Option<[u8; 8]>) -> Room {
        let mut s = self.state();
        self.0.leave(&mut s);
        let mut room = Room { id: random(), settings, owner: 1, members: Vec::new() };
        let group = room.place(label).unwrap_or(0);
        let name = self.0.name.clone();
        room.members.push(Member { id: 1, name, team, group, flags: 0, attributes, since: date() });
        s.role = Role::Host(Host { room: room.clone(), peers: HashMap::new(), last: 1, kicked: HashSet::new() });
        room
    }

    pub fn search(&self, request: u32) {
        let provided = self.0.provider.as_ref().is_some_and(|p| p.search(request));
        let mut s = self.state();
        let (mark, since) = (random() as u32, Instant::now());
        s.search = Some(Search { request, mark, since, asked: 0, found: Vec::new(), provided });
    }

    /// Enters a room a search has found.
    pub fn join(&self, request: u32, room: u64, team: u8, attributes: &[Attribute], label: Option<[u8; 8]>) {
        let mut s = self.state();
        self.0.leave(&mut s);
        let Some(&at) = s.known.get(&room) else {
            return s.events.push_back(Event::Refused(request, Refusal::NoSuchRoom));
        };
        let now = Instant::now();
        let mut link = Link::new(random(), now);
        let mut w = Writer::new(JOIN);
        w.u64(room).u64(self.0.build);
        put_name(&mut w, &self.0.name);
        w.u8(team).u8(label.is_some().into());
        w.0.extend(label.unwrap_or_default());
        w.list(attributes, |w, a| a.put(w));
        link.send(&w.0);
        s.role = Role::Guest(Guest { link, at, asked: Some((request, now)), room: None, me: 0 });
        self.0.send_due(&mut s, now);
    }

    pub fn leave(&self) {
        let mut s = self.state();
        self.0.leave(&mut s);
        self.0.send_due(&mut s, Instant::now());
    }

    /// Changes our room's settings, if it is ours.
    pub fn change_room(&self, with: impl FnOnce(&mut Settings)) {
        let mut s = self.state();
        let State { role: Role::Host(h), events, .. } = &mut *s else { return };
        let before = h.room.settings.clone();
        with(&mut h.room.settings);
        let now = &h.room.settings;
        if now.internal == before.internal && now.flags == before.flags && now.groups == before.groups {
            return; // what only those outside see
        }
        let changed: Vec<_> = now.internal.iter().filter(|a| !before.internal.contains(a)).map(|a| a.id).collect();
        let mut w = Writer::new(ROOM);
        h.room.settings.put(&mut w);
        put_ids(&mut w, &changed);
        h.tell(&w.0, None);
        events.push_back(Event::Room(h.room.clone(), changed));
        self.0.send_due(&mut s, Instant::now());
    }

    /// Changes what is written about us; everybody in the room hears of it. Of the flags only those in the first
    /// number, to what they are in the second.
    pub fn change_me(&self, flags: (u32, u32), team: Option<u8>, attributes: &[Attribute]) {
        let mut s = self.state();
        match &mut *s {
            State { role: Role::Host(h), events, .. } => {
                let me = h.room.owner;
                h.change(events, me, flags, team, attributes);
            }
            State { role: Role::Guest(g), .. } if g.room.is_some() => {
                let mut w = Writer::new(CHANGE_ME);
                w.u32(flags.0).u32(flags.1).u8(team.is_some().into()).u8(team.unwrap_or(0));
                w.list(attributes, |w, a| a.put(w));
                g.link.send(&w.0);
            }
            _ => {}
        }
        self.0.send_due(&mut s, Instant::now());
    }

    /// Puts somebody out of our room, for as long as it is there.
    pub fn kick(&self, member: u16) {
        let mut s = self.state();
        let State { role: Role::Host(h), events, leaving, .. } = &mut *s else { return };
        if member == h.room.owner {
            return;
        }
        if let Some(m) = h.room.member(member) {
            h.kicked.insert(m.name.to_ascii_lowercase());
        }
        let link = h.peers.iter().find(|p| p.1.member == Some(member)).map(|p| *p.0);
        if let Some(mut p) = link.and_then(|l| h.peers.remove(&l)) {
            p.link.send(&[KICKED]);
            if let Some(provider) = &self.0.provider {
                provider.gone(p.at, true);
            }
            leaving.push((p.link, p.at, Instant::now()));
        }
        h.remove(events, member, Cause::Kicked);
        self.0.send_due(&mut s, Instant::now());
    }

    /// Sends a packet of the game to a member. Without a line to them it is lost, as packets can be.
    pub fn send(&self, to: u16, packet: &[u8]) {
        let (id, at) = match &self.state().role {
            Role::Host(h) => match h.peers.values().find(|p| p.member == Some(to)) {
                Some(p) => (p.link.id, p.at),
                None => return,
            },
            Role::Guest(g) if g.room.as_ref().is_some_and(|r| r.owner == to) => (g.link.id, g.at),
            _ => return,
        };
        let mut w = Writer::new(DATA);
        w.u64(id);
        w.0.extend(packet);
        self.0.send(&w.0, at);
    }

    /// The next packet of the game, and which member it is from.
    pub fn receive(&self) -> Option<(u16, Vec<u8>)> {
        self.state().packets.pop_front()
    }

    /// The program ends: nobody has to wait for our silence.
    pub fn goodbye(&self) {
        let lines: Vec<_> = match &self.state().role {
            Role::Host(h) => h.peers.values().map(|p| (p.link.id, p.at)).collect(),
            Role::Guest(g) => vec![(g.link.id, g.at)],
            Role::Alone => Vec::new(),
        };
        // Twice, as one may be lost.
        for (id, at) in lines.iter().chain(&lines) {
            self.0.send(&Writer::new(END).u64(*id).0, *at);
        }
    }
}

fn put_ids(w: &mut Writer, ids: &[u16]) {
    w.list(ids, |w, id| {
        w.u16(*id);
    });
}

impl Host {
    /// Tells everybody inside, except one.
    fn tell(&mut self, message: &[u8], except: Option<u16>) {
        self.peers.values_mut().filter(|p| p.member.is_some() && p.member != except).for_each(|p| p.link.send(message));
    }

    fn change(
        &mut self,
        events: &mut VecDeque<Event>,
        member: u16,
        flags: (u32, u32),
        team: Option<u8>,
        attributes: &[Attribute],
    ) {
        let Some(m) = self.room.members.iter_mut().find(|m| m.id == member) else { return };
        m.flags = m.flags & !flags.0 | flags.1 & flags.0;
        m.team = team.unwrap_or(m.team);
        change(&mut m.attributes, attributes);
        let (m, changed) = (m.clone(), attributes.iter().map(|a| a.id).collect::<Vec<_>>());
        let mut w = Writer::new(MEMBER);
        m.put(&mut w);
        put_ids(&mut w, &changed);
        self.tell(&w.0, None);
        events.push_back(Event::Member(m, changed));
    }

    fn remove(&mut self, events: &mut VecDeque<Event>, member: u16, cause: Cause) {
        let Some(n) = self.room.members.iter().position(|m| m.id == member) else { return };
        let gone = self.room.members.remove(n);
        self.tell(&Writer::new(LEFT).u16(member).u8(cause as u8).0, None);
        events.push_back(Event::Left(gone, cause));
    }

    /// Somebody at the door says who they are. `door` says whether the provider lets them in by that name.
    fn enter(&mut self, events: &mut VecDeque<Event>, link: u64, door: &Door, mut r: Reader) -> Option<()> {
        let (room, theirs, name) = (r.u64()?, r.u64()?, get_name(&mut r)?);
        let (team, labelled) = (r.u8()?, r.u8()? != 0);
        let label = r.take(8)?.try_into().ok()?;
        let attributes = r.list(Attribute::get).filter(|a| a.len() <= ATTRIBUTES)?;
        let place = self.room.place(labelled.then_some(label));
        let refusal = if room != self.room.id {
            Some(Refusal::NoSuchRoom)
        } else if theirs != door.build {
            Some(Refusal::OtherVersion)
        } else if !(door.admit)(&name) {
            Some(Refusal::NotAllowed)
        } else if self.kicked.contains(&name.to_ascii_lowercase()) {
            Some(Refusal::Kicked)
        } else if self.room.members.iter().any(|m| m.name.eq_ignore_ascii_case(&name)) {
            Some(Refusal::NameTaken)
        } else {
            place.is_none().then_some(Refusal::Full)
        };
        let peer = self.peers.get_mut(&link)?;
        if let Some(refusal) = refusal {
            peer.link.send(&[REFUSED, refusal as u8]);
            return Some(());
        }
        self.last = self.last.checked_add(1)?;
        let id = self.last;
        let m = Member { id, name, team, group: place?, flags: 0, attributes, since: date() };
        self.room.members.push(m.clone());
        let mut w = Writer::new(WELCOME);
        w.u16(id);
        self.room.put(&mut w);
        peer.link.send(&w.0);
        peer.member = Some(id);
        let mut w = Writer::new(JOINED);
        m.put(&mut w);
        self.tell(&w.0, Some(id));
        events.extend([Event::Joined(m), Event::Connected(id)]);
        Some(())
    }

    /// A message from a peer. None if it makes no sense, and then it is ignored.
    fn message(&mut self, events: &mut VecDeque<Event>, link: u64, door: &Door, message: &[u8]) -> Option<()> {
        let mut r = Reader(message);
        let member = self.peers.get(&link)?.member;
        match (r.u8()?, member) {
            (JOIN, None) => self.enter(events, link, door, r)?,
            (LEAVE, Some(m)) => {
                self.remove(events, m, Cause::Left);
                self.peers.get_mut(&link)?.member = None;
            }
            (CHANGE_ME, Some(m)) => {
                let (flags, has, team) = ((r.u32()?, r.u32()?), r.u8()? != 0, r.u8()?);
                let attributes = r.list(Attribute::get)?;
                let known = &self.room.member(m)?.attributes;
                let new = attributes.iter().filter(|a| known.iter().all(|k| k.id != a.id)).count();
                if known.len() + new > ATTRIBUTES {
                    return None;
                }
                self.change(events, m, flags, has.then_some(team), &attributes);
            }
            _ => return None,
        }
        Some(())
    }
}

impl Guest {
    fn message(&mut self, events: &mut VecDeque<Event>, message: &[u8]) -> Option<()> {
        let mut r = Reader(message);
        let ids = |r: &mut Reader| r.list(Reader::u16);
        match (r.u8()?, &mut self.room) {
            (WELCOME, None) => {
                let (me, room) = (r.u16()?, Room::get(&mut r)?);
                room.member(me)?;
                let owner = room.owner;
                (self.me, self.room) = (me, Some(room.clone()));
                let request = self.asked.take()?.0;
                events.extend([Event::Entered(request, room, me), Event::Connected(owner)]);
            }
            (JOINED, Some(room)) => {
                let m = Member::get(&mut r)?;
                if room.member(m.id).is_none() {
                    room.members.push(m.clone());
                    events.push_back(Event::Joined(m));
                }
            }
            (LEFT, Some(room)) => {
                let (id, cause) = (r.u16()?, r.u8()?);
                let n = room.members.iter().position(|m| m.id == id && id != room.owner)?;
                let cause = [Cause::Kicked, Cause::Lost].into_iter().find(|c| *c as u8 == cause);
                events.push_back(Event::Left(room.members.remove(n), cause.unwrap_or(Cause::Left)));
            }
            (MEMBER, Some(room)) => {
                let (m, changed) = (Member::get(&mut r)?, ids(&mut r)?);
                *room.members.iter_mut().find(|x| x.id == m.id)? = m.clone();
                events.push_back(Event::Member(m, changed));
            }
            (ROOM, Some(room)) => {
                room.settings = Settings::get(&mut r)?;
                events.push_back(Event::Room(room.clone(), ids(&mut r)?));
            }
            _ => return None,
        }
        Some(())
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, body: &[u8], to: SocketAddr) {
        let datagram = [MARK, body].concat();
        if self.provider.as_ref().is_some_and(|p| p.outbound(&datagram, to)) {
            return;
        }
        // A packet that cannot be sent is a packet lost; lines ask again, and notice when nobody answers.
        let _ = self.socket.send_to(&datagram, to);
    }

    fn gone(&self, at: SocketAddr, kicked: bool) {
        if let Some(p) = &self.provider {
            p.gone(at, kicked);
        }
    }

    /// The line to the one who keeps the room is gone, and with it the room.
    fn cut(&self, role: &mut Role, events: &mut VecDeque<Event>, cause: Cause) {
        if let Role::Guest(g) = std::mem::take(role) {
            self.gone(g.at, false);
            events.push_back(match g.asked {
                Some((request, _)) => Event::Refused(request, Refusal::NoAnswer),
                None => Event::Closed(cause),
            });
        }
    }

    /// Asks everybody here for rooms: this computer, and each network it is in.
    fn ask(&self, mark: u32) {
        let mut w = Writer::new(ASK);
        w.u32(mark).u64(self.build);
        let networks = if_addrs::get_if_addrs().unwrap_or_default();
        let everybody = networks.iter().filter_map(|i| match &i.addr {
            if_addrs::IfAddr::V4(a) if !a.is_loopback() => a.broadcast,
            _ => None,
        });
        let to: HashSet<_> = everybody.chain([Ipv4Addr::BROADCAST, Ipv4Addr::LOCALHOST]).collect();
        for port in PORTS {
            to.iter().for_each(|&a| self.send(&w.0, (a, port).into()));
        }
    }

    fn run(&self) {
        let mut buffer = [0; 65536];
        // What the provider last heard of our room, and when.
        let mut told: (Option<Listing>, Option<Instant>) = (None, None);
        loop {
            // Errors here are only news that an earlier packet found nobody.
            let got = self.socket.recv_from(&mut buffer).ok();
            let got = got.and_then(|(n, from)| match self.provider.as_ref().map(|p| p.inbound(&buffer[..n], from)) {
                None | Some(Inbound::Pass) => Some((buffer[..n].to_vec(), from)),
                Some(Inbound::Taken) => None,
                Some(Inbound::Give(data, from)) => Some((data, from)),
            });
            let now = Instant::now();
            let mut s = self.state();
            if let Some((datagram, from)) = got
                && let Some(body) = datagram.strip_prefix(MARK)
            {
                self.packet(&mut s, Reader(body), from, now);
            }
            self.take_answers(&mut s);
            self.tick(&mut s, now);
            self.send_due(&mut s, now);
            let Some(p) = &self.provider else { continue };
            let due = told.1.is_none_or(|t| now.duration_since(t) >= KEEPING);
            let kept = due.then(|| match &s.role {
                Role::Host(h) => Some(h.room.listing()),
                _ => None,
            });
            drop(s);
            p.tick();
            if let Some(kept) = kept {
                told.1 = Some(now);
                if kept != told.0 {
                    p.keeping(kept.as_ref());
                    told.0 = kept;
                }
            }
        }
    }

    /// What a provider told us since the last time.
    fn take_answers(&self, s: &mut State) {
        // Let go of them first: a provider answers from any thread.
        let answers = std::mem::take(&mut *lock(&self.answers));
        for answer in answers {
            match answer {
                Answer::Found(request, rooms) => {
                    if !s.search.as_ref().is_some_and(|f| f.provided && f.request == request) {
                        continue;
                    }
                    s.search = None;
                    if s.known.len() + rooms.len() > 1000 {
                        s.known.clear();
                    }
                    s.known.extend(rooms.iter().map(|(l, at)| (l.id, *at)));
                    s.events.push_back(Event::Found(request, rooms.into_iter().map(|r| r.0).collect()));
                }
                Answer::Chosen(request, room, at) => {
                    if !s.search.as_ref().is_some_and(|f| f.provided && f.request == request) {
                        continue;
                    }
                    s.search = None;
                    s.known.insert(room.id, at);
                    s.events.push_back(Event::Chosen(request, room));
                }
                Answer::Unreachable(at, refused) => {
                    let Role::Guest(g) = &s.role else { continue };
                    let Some((request, _)) = g.asked.filter(|_| g.at == at) else { continue };
                    s.role = Role::Alone;
                    s.events.push_back(Event::Refused(
                        request,
                        if refused { Refusal::NotAllowed } else { Refusal::NoAnswer },
                    ));
                }
            }
        }
    }

    /// Takes a datagram. None if it makes no sense or is of no use, which is no trouble.
    fn packet(&self, s: &mut State, mut r: Reader, from: SocketAddr, now: Instant) -> Option<()> {
        match r.u8()? {
            ASK => self.asked(s, r, from, now),
            HERE => {
                let (mark, listing) = (r.u32()?, Listing::get(&mut r)?);
                let search = s.search.as_mut().filter(|s| s.mark == mark && s.found.len() < 100 && !s.provided)?;
                if search.found.iter().all(|f| f.id != listing.id) {
                    if s.known.len() > 1000 {
                        s.known.clear();
                    }
                    s.known.insert(listing.id, from);
                    search.found.push(listing);
                }
                Some(())
            }
            kind @ (PIECE | DATA | END) => {
                let id = r.u64()?;
                if let Some(n) = s.leaving.iter().position(|l| l.0.id == id) {
                    match kind {
                        PIECE => drop(s.leaving[n].0.take(r, now)),
                        END => drop(s.leaving.remove(n)),
                        _ => {}
                    }
                    return Some(());
                }
                match &s.role {
                    Role::Host(_) => self.to_host(s, kind, id, r, from, now),
                    Role::Guest(g) if g.link.id == id && g.at == from => self.to_guest(s, kind, r, now),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Somebody looks for rooms.
    fn asked(&self, s: &mut State, mut r: Reader, from: SocketAddr, now: Instant) -> Option<()> {
        let (mark, build) = (r.u32()?, r.u64()?);
        let Role::Host(h) = &s.role else { return None };
        if s.answers.0.is_none_or(|a| now.duration_since(a) >= Duration::from_secs(1)) {
            s.answers = (Some(now), 0);
        }
        if build != self.build || h.room.settings.flags & HIDDEN != 0 || s.answers.1 >= ANSWERS {
            return None;
        }
        s.answers.1 += 1;
        let mut w = Writer::new(HERE);
        w.u32(mark);
        h.room.listing().put(&mut w);
        self.send(&w.0, from);
        Some(())
    }

    fn to_host(&self, s: &mut State, kind: u8, id: u64, r: Reader, from: SocketAddr, now: Instant) -> Option<()> {
        let State { role: Role::Host(h), events, packets, .. } = s else { return None };
        if !h.peers.contains_key(&id) {
            let strangers = h.peers.values().filter(|p| p.member.is_none()).count();
            // Only the beginning of a line makes a new one.
            if kind != PIECE || strangers >= STRANGERS || r.0.get(..4)? != [0, 0, 0, 1] {
                return None;
            }
            h.peers.insert(id, Peer { link: Link::new(id, now), at: from, member: None, since: now });
        }
        let p = h.peers.get_mut(&id)?;
        match kind {
            PIECE => {
                p.at = from;
                let message = p.link.take(r, now)?;
                let admit = |name: &str| self.provider.as_ref().is_none_or(|p| p.admit(from, name));
                h.message(events, id, &Door { build: self.build, admit: &admit }, &message)
            }
            DATA => {
                p.link.heard(now);
                packets.extend(p.member.filter(|_| packets.len() < PACKETS).map(|m| (m, r.0.to_vec())));
                Some(())
            }
            _ => {
                let p = h.peers.remove(&id)?;
                self.gone(p.at, false);
                if let Some(m) = p.member {
                    h.remove(events, m, Cause::Left);
                }
                Some(())
            }
        }
    }

    fn to_guest(&self, s: &mut State, kind: u8, r: Reader, now: Instant) -> Option<()> {
        let State { role: Role::Guest(g), events, packets, .. } = s else { return None };
        match kind {
            PIECE => {
                let message = g.link.take(r, now)?;
                let last = match message[..] {
                    [REFUSED, why] => {
                        let why = REFUSALS.into_iter().find(|r| *r as u8 == why).unwrap_or(Refusal::NoSuchRoom);
                        Event::Refused(g.asked?.0, why)
                    }
                    [KICKED] => Event::Kicked,
                    [CLOSED] => Event::Closed(Cause::Left),
                    _ => return g.message(events, &message),
                };
                self.leave(s);
                s.events.push_back(last);
            }
            DATA => {
                g.link.heard(now);
                let owner = g.room.as_ref()?.owner;
                if packets.len() < PACKETS {
                    packets.push_back((owner, r.0.to_vec()));
                }
            }
            _ => self.cut(&mut s.role, &mut s.events, Cause::Left),
        }
        Some(())
    }

    fn tick(&self, s: &mut State, now: Instant) {
        if let Some(search) = &mut s.search {
            let age = now.duration_since(search.since);
            if !search.provided && search.asked < 3 && age >= SEARCH * search.asked / 3 {
                search.asked += 1;
                self.ask(search.mark);
            }
            if age >= if search.provided { PROVIDER_SEARCH } else { SEARCH } {
                s.events.push_back(Event::Found(search.request, std::mem::take(&mut search.found)));
                s.search = None;
            }
        }
        // Before the first answer, the provider may need longer to find a path; after it, a line is a line.
        let patience = self.provider.as_ref().map_or(ENTER, |p| p.patience());
        match &mut s.role {
            Role::Host(h) => {
                let stranger = |p: &Peer| p.member.is_none() && now.duration_since(p.since) > ENTER;
                let gone = h.peers.iter().filter(|p| p.1.link.lost(now) || stranger(p.1)).map(|p| *p.0);
                for id in gone.collect::<Vec<_>>() {
                    let Some(p) = h.peers.remove(&id) else { continue };
                    self.gone(p.at, false);
                    if let Some(m) = p.member {
                        h.remove(&mut s.events, m, Cause::Lost);
                    }
                }
            }
            Role::Guest(g)
                if match g.asked {
                    Some((_, since)) => now.duration_since(since) > patience,
                    None => g.link.lost(now),
                } =>
            {
                self.cut(&mut s.role, &mut s.events, Cause::Lost);
            }
            _ => {}
        }
        s.leaving.retain(|l| !l.0.done() && now.duration_since(l.2) < GOODBYE);
    }

    fn send_due(&self, s: &mut State, now: Instant) {
        let go = |link: &mut Link, at| link.due(now).iter().for_each(|d| self.send(d, at));
        match &mut s.role {
            Role::Host(h) => h.peers.values_mut().for_each(|p| go(&mut p.link, p.at)),
            Role::Guest(g) => go(&mut g.link, g.at),
            Role::Alone => {}
        }
        s.leaving.iter_mut().for_each(|l| go(&mut l.0, l.1));
    }

    /// Out of the room we are in, if any. Our own room ends with us.
    fn leave(&self, s: &mut State) {
        let now = Instant::now();
        s.packets.clear();
        match std::mem::take(&mut s.role) {
            Role::Host(h) => {
                for mut p in h.peers.into_values() {
                    p.link.send(&[CLOSED]);
                    self.gone(p.at, false);
                    s.leaving.push((p.link, p.at, now));
                }
            }
            Role::Guest(mut g) => {
                g.link.send(&[LEAVE]);
                self.gone(g.at, false);
                s.leaving.push((g.link, g.at, now));
            }
            Role::Alone => {}
        }
    }
}
