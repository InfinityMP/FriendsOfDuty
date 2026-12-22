//! Players on another network than the local one, as a plugin brings it: here a made-up one, which wraps every
//! datagram and gives each player an address of its own making.

use fod_net::provider::{Inbound, Provider};
use fod_net::room::{Attribute, Listing, Settings};
use fod_net::{Event, Handle, Net, Refusal};
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What all players of the made-up network share: the rooms it lists, and where each player really is.
#[derive(Default)]
struct World {
    room: Option<Carried>,
    /// By player, the real port.
    ports: Vec<u16>,
}

/// A room as a provider carries it, and which player keeps it.
#[derive(Clone)]
struct Carried {
    id: u64,
    owner: String,
    max: u32,
    flags: u32,
    players: u16,
    rest: Vec<u8>,
    keeper: usize,
}

/// The network as one player has it.
struct Tunnel {
    me: usize,
    world: Arc<Mutex<World>>,
    handle: Mutex<Option<Handle>>,
    /// Those it would not let in.
    refuse: &'static str,
    gone: Mutex<Vec<(SocketAddr, bool)>>,
    /// It finds no path to anybody.
    cut: std::sync::atomic::AtomicBool,
}

const WRAP: &[u8] = b"TUN";

/// The address that player `n` has for the others.
fn made_up(n: usize) -> SocketAddr {
    (Ipv4Addr::new(100, 64, 0, n as u8 + 1), 9).into()
}

impl Tunnel {
    fn new(me: usize, world: &Arc<Mutex<World>>, refuse: &'static str) -> Arc<Self> {
        let (handle, gone, cut) = (Mutex::default(), Mutex::default(), Default::default());
        Arc::new(Self { me, world: world.clone(), handle, refuse, gone, cut })
    }

    fn handle(&self) -> Handle {
        self.handle.lock().unwrap().clone().unwrap()
    }
}

impl Provider for Tunnel {
    fn start(&self, handle: Handle) {
        let mut w = self.world.lock().unwrap();
        let ports = w.ports.len().max(self.me + 1);
        w.ports.resize(ports, 0);
        w.ports[self.me] = handle.port();
        *self.handle.lock().unwrap() = Some(handle);
    }

    fn inbound(&self, data: &[u8], from: SocketAddr) -> Inbound {
        // Only what came through the tunnel: nothing of the local network.
        let Some(inner) = data.strip_prefix(WRAP) else { return Inbound::Taken };
        let ports = self.world.lock().unwrap().ports.clone();
        let Some(n) = ports.iter().position(|p| *p == from.port()) else { return Inbound::Taken };
        Inbound::Give(inner.iter().map(|b| b ^ 0x5A).collect(), made_up(n))
    }

    fn outbound(&self, data: &[u8], to: SocketAddr) -> bool {
        if self.cut.load(std::sync::atomic::Ordering::Relaxed) {
            self.handle().unreachable(to, false);
            return true;
        }
        let ports = self.world.lock().unwrap().ports.clone();
        let Some(n) = (0..ports.len()).find(|n| made_up(*n) == to) else { return true };
        let wrapped: Vec<u8> = WRAP.iter().copied().chain(data.iter().map(|b| b ^ 0x5A)).collect();
        assert!(!wrapped.windows(4).any(|w| w == b"FoD\x01"), "nothing goes out as it was");
        self.handle().send(&wrapped, (Ipv4Addr::LOCALHOST, ports[n]).into());
        true
    }

    fn search(&self, request: u32) -> bool {
        let room = self.world.lock().unwrap().room.clone();
        let found = room.into_iter().filter_map(|c| {
            Some((Listing::with_rest(c.id, &c.owner, c.max, c.flags, c.players, &c.rest)?, made_up(c.keeper)))
        });
        self.handle().found(request, found.collect());
        true
    }

    fn keeping(&self, room: Option<&Listing>) {
        let me = self.me;
        let room = room.map(|l| Carried {
            id: l.id,
            owner: l.owner.clone(),
            max: l.max,
            flags: l.flags,
            players: l.players,
            rest: l.rest(),
            keeper: me,
        });
        self.world.lock().unwrap().room = room;
    }

    fn admit(&self, _: SocketAddr, name: &str) -> bool {
        name != self.refuse
    }

    fn gone(&self, from: SocketAddr, kicked: bool) {
        self.gone.lock().unwrap().push((from, kicked));
    }

    fn patience(&self) -> Duration {
        Duration::from_secs(20)
    }
}

struct Player(Net, Vec<Event>);

impl Player {
    fn new(name: &str, provider: Option<Arc<Tunnel>>) -> Self {
        Self(Net::start_with(name, 7, provider.map(|p| p as Arc<dyn Provider>)).unwrap(), Vec::new())
    }

    fn hears<T>(&mut self, what: &str, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            self.1.extend(self.0.events());
            if let Some((n, t)) = self.1.iter().enumerate().find_map(|(n, e)| pick(e).map(|t| (n, t))) {
                self.1.remove(n);
                return t;
            }
            assert!(Instant::now() < end, "{}: no {what}; {:?}", self.0.name(), self.1);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn finds(&mut self, request: u32) -> Vec<Listing> {
        self.0.search(request);
        self.hears("list", |e| if let Event::Found(n, l) = e { (*n == request).then(|| l.clone()) } else { None })
    }
}

#[test]
fn a_room_on_another_network() {
    let world = Arc::default();
    let keeper = Tunnel::new(0, &world, "Mallory");
    let anns = Tunnel::new(1, &world, "");
    let (host, mut ann) = (Player::new("Host", Some(keeper.clone())), Player::new("Ann", Some(anns.clone())));
    let mallorys = Tunnel::new(2, &world, "");
    let mut mallory = Player::new("Mallory", Some(mallorys.clone()));
    let mut neighbour = Player::new("Neighbour", None);
    let settings = Settings { max: 4, numbers: vec![(76, 2)], ..Default::default() };
    let made = host.0.create(settings, 0, vec![], None);

    // The provider hears of the room, and others find it through the provider only.
    let end = Instant::now() + Duration::from_secs(5);
    while world.lock().unwrap().room.is_none() {
        assert!(Instant::now() < end, "the provider never heard of the room");
        std::thread::sleep(Duration::from_millis(5));
    }
    let found = ann.finds(1);
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].id, found[0].owner.as_str(), found[0].numbers[..].to_vec()), (made.id, "Host", vec![(76, 2)]));
    assert!(neighbour.finds(2).iter().all(|l| l.id != made.id), "not on the local network");

    ann.0.join(3, made.id, 1, &[Attribute { id: 1, data: b"a".to_vec() }], None);
    let me = ann.hears("welcome", |e| if let Event::Entered(3, _, me) = e { Some(*me) } else { None });
    let mut got = (None, None);
    for _ in 0..200 {
        ann.0.send(1, &[0xAB; 1400]);
        host.0.send(me, b"back");
        std::thread::sleep(Duration::from_millis(5));
        got = (got.0.or_else(|| host.0.receive()), got.1.or_else(|| ann.0.receive()));
        if got.0.is_some() && got.1.is_some() {
            break;
        }
    }
    assert_eq!(got, (Some((me, vec![0xAB; 1400])), Some((1, b"back".to_vec()))));

    // The provider says who may come in.
    mallory.finds(4);
    mallory.0.join(5, made.id, 0, &[], None);
    assert_eq!(
        mallory.hears("refusal", |e| if let Event::Refused(5, r) = e { Some(*r) } else { None }),
        Refusal::NotAllowed
    );

    // A join the provider finds no path for ends at once, not when the patience of 20 s runs out.
    mallorys.cut.store(true, std::sync::atomic::Ordering::Relaxed);
    mallory.0.join(6, made.id, 0, &[], None);
    assert_eq!(
        mallory.hears("refusal", |e| if let Event::Refused(6, r) = e { Some(*r) } else { None }),
        Refusal::NoAnswer
    );

    // And hears who went, and how.
    host.0.kick(me);
    ann.hears("kick", |e| (*e == Event::Kicked).then_some(()));
    assert!(keeper.gone.lock().unwrap().contains(&(made_up(1), true)));
    assert_eq!(anns.gone.lock().unwrap()[..], [(made_up(0), false)], "her own way out of the room");
    host.0.leave();
    let end = Instant::now() + Duration::from_secs(5);
    while world.lock().unwrap().room.is_some() {
        assert!(Instant::now() < end, "the provider never heard that the room is gone");
        std::thread::sleep(Duration::from_millis(5));
    }
}
