//! Several players on one computer, over its real network functions.

use fod_net::room::{Attribute, CLOSED, FULL, Group, Settings};
use fod_net::{Cause, Event, Net, Refusal};
use std::time::{Duration, Instant};

/// A player, and what they heard but nobody asked about yet.
struct Player(Net, Vec<Event>);

impl Player {
    fn new(name: &str, build: u64) -> Self {
        Self(Net::start(name, build).unwrap(), Vec::new())
    }

    /// The first event `pick` takes. Others stay for later.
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

    fn is_refused(&mut self, request: u32) -> Refusal {
        self.hears("refusal", |e| if let Event::Refused(n, r) = e { (*n == request).then_some(*r) } else { None })
    }

    fn enters(&mut self, request: u32) -> (fod_net::room::Room, u16) {
        self.hears("welcome", |e| match e {
            Event::Entered(n, r, me) if *n == request => Some((r.clone(), *me)),
            _ => None,
        })
    }

    fn finds(&mut self, request: u32) -> Vec<fod_net::room::Listing> {
        self.0.search(request);
        self.hears("list", |e| if let Event::Found(n, l) = e { (*n == request).then(|| l.clone()) } else { None })
    }
}

fn attribute(id: u16, data: &[u8]) -> Attribute {
    Attribute { id, data: data.into() }
}

#[test]
fn a_room_from_beginning_to_end() {
    let (mut host, mut ann, mut bob) = (Player::new("Host", 7), Player::new("Ann", 7), Player::new("Bob", 7));
    let mut old = Player::new("Old", 1);
    let (players, friends) = (Some(*b"players\0"), Some(*b"friends\0"));
    let groups = vec![Group { label: players, slots: 2 }, Group { label: friends, slots: 1 }];
    let settings = Settings {
        max: 3,
        groups,
        numbers: vec![(76, 2), (77, 5)],
        internal: vec![attribute(87, &[7; 20])],
        ..Default::default()
    };
    let made = host.0.create(settings, 0, vec![attribute(1, b"h")], players);

    // Found by those with the same game only.
    let found = ann.finds(5);
    let room = found.iter().find(|l| l.id == made.id).expect("the room is there");
    assert_eq!((room.owner.as_str(), room.players, room.max, room.numbers[1]), ("Host", 1, 3, (77, 5)));
    assert!(old.finds(6).iter().all(|l| l.id != made.id));

    ann.0.join(7, made.id, 1, &[attribute(1, b"a")], players);
    let (inside, me) = ann.enters(7);
    assert_eq!((inside.members.len(), inside.owner, &inside.settings.internal[0].data[..]), (2, 1, &[7; 20][..]));
    let joined = host.hears("newcomer", |e| if let Event::Joined(m) = e { Some(m.clone()) } else { None });
    assert_eq!((joined.id, joined.name.as_str(), joined.team), (me, "Ann", 1));
    assert_eq!(joined.attributes, [attribute(1, b"a")]);
    host.hears("line", |e| (*e == Event::Connected(me)).then_some(()));
    ann.hears("line", |e| (*e == Event::Connected(1)).then_some(()));

    // The game's packets, both ways.
    let packet = vec![0xAB; 1400];
    let mut got = (None, None);
    for _ in 0..200 {
        ann.0.send(1, &packet);
        host.0.send(me, b"back");
        std::thread::sleep(Duration::from_millis(5));
        got = (got.0.or_else(|| host.0.receive()), got.1.or_else(|| ann.0.receive()));
        if got.0.is_some() && got.1.is_some() {
            break;
        }
    }
    assert_eq!(got, (Some((me, packet)), Some((1, b"back".to_vec()))));

    // No place is left for players, but one for friends.
    bob.finds(1);
    bob.0.join(2, made.id, 0, &[], players);
    assert_eq!(bob.is_refused(2), Refusal::Full);
    bob.0.join(3, made.id, 0, &[], friends);
    let bobs = bob.enters(3).1;
    ann.hears("Bob", |e| matches!(e, Event::Joined(m) if m.name == "Bob" && m.group == 1).then_some(()));
    assert_eq!(host.0.room().unwrap().0.listing().flags & FULL, FULL);

    // Changes reach everybody, the one who made them too.
    ann.0.change_me((0, 0), Some(2), &[attribute(1, b"ready")]);
    for p in [&mut host, &mut ann, &mut bob] {
        let m = p.hears("change", |e| match e {
            Event::Member(m, c) if c[..] == [1] => Some(m.clone()),
            _ => None,
        });
        assert_eq!((m.id, m.team, &m.attributes[0].data[..]), (me, 2, &b"ready"[..]));
    }
    host.0.change_room(|s| {
        s.flags |= CLOSED;
        s.internal[0].data = vec![8];
    });
    for p in [&mut host, &mut ann] {
        let (r, changed) =
            p.hears("room", |e| if let Event::Room(r, c) = e { Some((r.clone(), c.clone())) } else { None });
        assert_eq!((r.settings.flags, &r.settings.internal[0].data[..], &changed[..]), (CLOSED, &[8][..], &[87][..]));
    }

    host.0.kick(bobs);
    bob.hears("kick", |e| (*e == Event::Kicked).then_some(()));
    for p in [&mut host, &mut ann] {
        p.hears("leaving", |e| matches!(e, Event::Left(m, Cause::Kicked) if m.id == bobs).then_some(()));
    }
    host.0.change_room(|s| s.flags = 0);
    bob.0.join(4, made.id, 0, &[], None);
    assert_eq!(bob.is_refused(4), Refusal::Kicked);

    ann.0.leave();
    host.hears("leaving", |e| matches!(e, Event::Left(m, Cause::Left) if m.id == me).then_some(()));
    ann.0.join(8, made.id, 0, &[], None);
    ann.enters(8);
    host.0.goodbye();
    ann.hears("end", |e| (*e == Event::Closed(Cause::Left)).then_some(()));
    assert!(ann.0.room().is_none());
    ann.0.join(9, 12345, 0, &[], None);
    assert_eq!(ann.is_refused(9), Refusal::NoSuchRoom);
}
