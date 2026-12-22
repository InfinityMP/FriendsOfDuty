//! The encrypted line between a joiner and the host, inside the datagrams their path carries (section 6.4 of the
//! design).
//!
//! The host has a key for its room, whose public half is in the room's listing. A joiner says hello with a key of its
//! own for this line, and with its papers: the build it runs and its Identity Provider token for this room, encrypted
//! for the host alone. So neither the relay nor anybody else on the way can read the token, or use it. The host answers
//! with a key of its own for the line. Both work out two keys from the three, one for each way, from a digest of the
//! whole hello, token and all: the line belongs to that token. Every datagram after that is ChaCha20-Poly1305 with a
//! number of its own, which is taken once.
//!
//! No datagram on the wire is longer than [`WIRE`]: a longer one goes in pieces, each encrypted on its own. The first
//! byte of each is one of ours, never Beholder's `B`, never a STUN message's and never the game's own.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use x25519_dalek::{PublicKey, StaticSecret};

/// The longest datagram on the wire.
pub const WIRE: usize = 1200;
/// The longest token there is.
pub const TOKEN: usize = 1024;

const HELLO: u8 = 0xE1;
const WELCOME: u8 = 0xE2;
const DATA: u8 = 0xE3;
const REFUSED: u8 = 0xE4;
const VERSION: u8 = 1;
const SALT: &[u8] = b"friends-of-duty/infinity/1";
const TAG: usize = 16;
/// Kind, line and number.
const HEAD: usize = 1 + 4 + 8;
const WHOLE: u8 = 0;
const PIECE: u8 = 1;
/// The other side ends the line.
const END: u8 = 2;
/// What a piece says of itself: which datagram, which piece of how many.
const PIECE_HEAD: usize = 1 + 2 + 1 + 1;
/// The most of a datagram that one piece carries.
const PART: usize = WIRE - HEAD - TAG - PIECE_HEAD;
const MOST_PIECES: usize = 64;
/// Datagrams coming in pieces at once, and how long their pieces wait for the rest.
const ASSEMBLING: usize = 8;
const ASSEMBLY: Duration = Duration::from_secs(2);
/// Numbers of datagrams that may come late, behind the highest.
const WINDOW: u64 = 1024;

pub(crate) fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("the system gives random numbers");
    b
}

/// A number for a line: never 0.
fn line_number() -> u32 {
    loop {
        let n = u32::from_be_bytes(random());
        if n != 0 {
            return n;
        }
    }
}

fn cipher(key: &[u8]) -> ChaCha20Poly1305 {
    ChaCha20Poly1305::new(Key::from_slice(key))
}

fn nonce(n: u64) -> Nonce {
    let mut b = [0; 12];
    b[4..].copy_from_slice(&n.to_be_bytes());
    b.into()
}

fn seal(key: &ChaCha20Poly1305, n: u64, head: &[u8], plain: &[u8]) -> Vec<u8> {
    let sealed = key.encrypt(&nonce(n), Payload { msg: plain, aad: head }).expect("a short message is sealed");
    [head, &sealed].concat()
}

fn unseal(key: &ChaCha20Poly1305, n: u64, head: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    key.decrypt(&nonce(n), Payload { msg: sealed, aad: head }).ok()
}

fn derive<const N: usize>(secret: &[u8], info: &[&[u8]]) -> [u8; N] {
    let mut out = [0; N];
    Hkdf::<Sha256>::new(Some(SALT), secret).expand_multi_info(info, &mut out).expect("a short key is derived");
    out
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The host's key for its room, new each time: its public half goes into the listing.
pub struct RoomKey(StaticSecret);

impl Default for RoomKey {
    fn default() -> Self {
        Self(StaticSecret::from(random::<32>()))
    }
}

impl RoomKey {
    pub fn public(&self) -> [u8; 32] {
        PublicKey::from(&self.0).to_bytes()
    }
}

/// What a joiner shows the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Papers {
    /// A digest of what the joiner's game is: it must be the host's.
    pub build: [u8; 32],
    pub token: String,
}

/// Why the host would not have a joiner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// It runs another build of the game, or another mode.
    OtherBuild = 1,
    /// Its Infinity sign-in is not valid.
    NotSignedIn = 2,
    /// Its sign-in is for another room.
    OtherRoom = 3,
    /// The host put this player out of the room.
    Kicked = 4,
    /// The host cannot check sign-ins right now.
    Busy = 5,
    /// Its sign-in ran out (or one of the clocks is wrong).
    Expired = 6,
    /// Too many at the door.
    Crowded = 7,
}

impl Refusal {
    const ALL: [Refusal; 7] = {
        use Refusal::*;
        [OtherBuild, NotSignedIn, OtherRoom, Kicked, Busy, Expired, Crowded]
    };

    /// For the player who was refused.
    pub fn words(self) -> &'static str {
        match self {
            Refusal::OtherBuild => "The host plays another version of the game, or another mode.",
            Refusal::NotSignedIn => "The host could not check your Infinity sign-in.",
            Refusal::OtherRoom => "Your Infinity sign-in was made for another room.",
            Refusal::Kicked => "The host put you out of this room.",
            Refusal::Busy => "The host cannot check Infinity sign-ins right now. Try again in a moment.",
            Refusal::Expired => "Your Infinity sign-in ran out. Join again, and check this computer's clock.",
            Refusal::Crowded => "Too many players are joining that room at once. Try again in a moment.",
        }
    }
}

/// A joiner's hello. It goes again, the same, until the answer comes.
pub struct Hello {
    bytes: Vec<u8>,
    mine: StaticSecret,
    /// For the host's refusal.
    refusal: [u8; 32],
    /// What both have in common with the host's room key.
    shared: [u8; 32],
    me: u32,
}

impl Hello {
    /// A hello to the host whose room key is `room`. None if the token is too long.
    pub fn new(room: &[u8; 32], papers: &Papers) -> Option<Self> {
        if papers.token.len() > TOKEN {
            return None;
        }
        let (mine, me) = (StaticSecret::from(random::<32>()), line_number());
        let public = PublicKey::from(&mine).to_bytes();
        let shared = mine.diffie_hellman(&PublicKey::from(*room)).to_bytes();
        let keys: [u8; 64] = derive(&shared, &[b"hello", &public, room]);
        let mut head = vec![HELLO, VERSION];
        head.extend(me.to_be_bytes());
        head.extend(public);
        let plain = [&papers.build[..], papers.token.as_bytes()].concat();
        let bytes = seal(&cipher(&keys[..32]), 0, &head, &plain);
        Some(Self { bytes, mine, refusal: keys[32..].try_into().ok()?, shared, me })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The host's answer: the line, or why it would not have us. None if this is not an answer to this hello.
    pub fn answer(&self, datagram: &[u8]) -> Option<Result<Line, Refusal>> {
        if u32_at(datagram, 1)? != self.me {
            return None;
        }
        match datagram[0] {
            WELCOME => {
                let (host, theirs) = (u32_at(datagram, 5)?, datagram.get(9..41)?);
                let theirs: [u8; 32] = theirs.try_into().ok()?;
                let both = self.mine.diffie_hellman(&PublicKey::from(theirs)).to_bytes();
                let (to_host, to_me) = line_keys(&self.shared, &both, &self.bytes, &theirs);
                unseal(&cipher(&to_me), 0, &datagram[..41], &datagram[41..])?;
                Some(Ok(Line::new(self.me, host, &to_host, &to_me)))
            }
            REFUSED => {
                let why = *Refusal::ALL.iter().find(|r| Some(&(**r as u8)) == datagram.get(5))?;
                unseal(&cipher(&self.refusal), why as u64, &datagram[..6], &datagram[6..])?;
                Some(Err(why))
            }
            _ => None,
        }
    }
}

/// The two keys of a line: to the host, and to the joiner.
fn line_keys(shared: &[u8; 32], both: &[u8; 32], hello: &[u8], host: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let digest = Sha256::new().chain_update(hello).chain_update(host).finalize();
    let keys: [u8; 64] = derive(&[&shared[..], &both[..]].concat(), &[b"line", &digest]);
    let (a, b) = keys.split_at(32);
    (a.try_into().expect("32"), b.try_into().expect("32"))
}

/// A hello the host could read: the papers, for it to check, and then to answer.
pub struct Opening {
    pub papers: Papers,
    /// The joiner's number for the line.
    pub joiner: u32,
    hello: Vec<u8>,
    theirs: [u8; 32],
    shared: [u8; 32],
    refusal: [u8; 32],
}

/// Whether a datagram is a hello, before anything is spent on it.
pub fn is_hello(datagram: &[u8]) -> bool {
    datagram.first() == Some(&HELLO)
}

/// The joiner's number for its line, in a hello: the same in a hello said again.
pub fn joiner_of(hello: &[u8]) -> Option<u32> {
    if is_hello(hello) { u32_at(hello, 2) } else { None }
}

impl RoomKey {
    /// Reads a hello. None if it is not one for this room.
    pub fn open(&self, datagram: &[u8]) -> Option<Opening> {
        if datagram.len() > WIRE || datagram.get(..2)? != [HELLO, VERSION] {
            return None;
        }
        let (joiner, theirs) = (u32_at(datagram, 2)?, datagram.get(6..38)?);
        let theirs: [u8; 32] = theirs.try_into().ok()?;
        let shared = self.0.diffie_hellman(&PublicKey::from(theirs)).to_bytes();
        let keys: [u8; 64] = derive(&shared, &[b"hello", &theirs, &self.public()]);
        let plain = unseal(&cipher(&keys[..32]), 0, &datagram[..38], &datagram[38..])?;
        let (build, token) = (plain.get(..32)?.try_into().ok()?, String::from_utf8(plain.get(32..)?.to_vec()).ok()?);
        let refusal = keys[32..].try_into().ok()?;
        let papers = Papers { build, token };
        Some(Opening { papers, joiner, hello: datagram.to_vec(), theirs, shared, refusal })
    }
}

impl Opening {
    /// The line, and the welcome to send the joiner.
    pub fn accept(&self) -> (Line, Vec<u8>) {
        let (mine, me) = (StaticSecret::from(random::<32>()), line_number());
        let public = PublicKey::from(&mine).to_bytes();
        let both = mine.diffie_hellman(&PublicKey::from(self.theirs)).to_bytes();
        let (to_host, to_joiner) = line_keys(&self.shared, &both, &self.hello, &public);
        let mut head = vec![WELCOME];
        head.extend(self.joiner.to_be_bytes());
        head.extend(me.to_be_bytes());
        head.extend(public);
        let welcome = seal(&cipher(&to_joiner), 0, &head, &[]);
        (Line::new(me, self.joiner, &to_joiner, &to_host), welcome)
    }

    /// The answer that says no, which only the host could make and only this joiner can check. Each reason has a
    /// number of its own, so that no number is used twice with this hello's key.
    pub fn refuse(&self, why: Refusal) -> Vec<u8> {
        let mut head = vec![REFUSED];
        head.extend(self.joiner.to_be_bytes());
        head.push(why as u8);
        seal(&cipher(&self.refusal), why as u64, &head, &[])
    }
}

/// Which line a datagram of ours is for: what the other side numbered it on ours. None for a datagram that is not one.
pub fn line_of(datagram: &[u8]) -> Option<u32> {
    match *datagram.first()? {
        DATA | WELCOME | REFUSED => u32_at(datagram, 1),
        _ => None,
    }
}

/// Numbers already taken, so that nothing is taken twice.
#[derive(Default)]
struct Window {
    top: u64,
    seen: [u64; (WINDOW / 64) as usize],
}

impl Window {
    fn bit(n: u64) -> (usize, u64) {
        (((n / 64) % (WINDOW / 64)) as usize, 1 << (n % 64))
    }

    fn fresh(&self, n: u64) -> bool {
        // One word less than all of them: the oldest word is also the one the top is in.
        let (word, bit) = Self::bit(n);
        n != 0 && (n > self.top || (self.top - n < WINDOW - 64 && self.seen[word] & bit == 0))
    }

    fn take(&mut self, n: u64) {
        if n > self.top {
            // The words between the old top and the new one are forgotten.
            let (from, to) = (self.top / 64 + 1, n / 64);
            for word in from..=to.min(from + WINDOW / 64) {
                self.seen[(word % (WINDOW / 64)) as usize] = 0;
            }
            self.top = n;
        }
        let (word, bit) = Self::bit(n);
        self.seen[word] |= bit;
    }
}

/// A datagram coming in pieces.
struct Assembly {
    since: Instant,
    parts: Vec<Option<Vec<u8>>>,
}

/// One end of an encrypted line.
pub struct Line {
    /// What the other side numbers our line by, and what we number theirs by.
    pub mine: u32,
    pub theirs: u32,
    out: ChaCha20Poly1305,
    inn: ChaCha20Poly1305,
    next: u64,
    window: Window,
    message: u16,
    assembling: HashMap<u16, Assembly>,
    ended: bool,
}

impl Line {
    fn new(mine: u32, theirs: u32, out: &[u8; 32], inn: &[u8; 32]) -> Self {
        let (out, inn, assembling, window) = (cipher(out), cipher(inn), HashMap::new(), Window::default());
        Self { mine, theirs, out, inn, next: 1, window, message: 0, assembling, ended: false }
    }

    /// The datagram that tells the other side the line is over.
    pub fn end(&mut self) -> Vec<u8> {
        self.data(&[END])
    }

    /// Whether the other side said the line is over.
    pub fn ended(&self) -> bool {
        self.ended
    }

    fn data(&mut self, inner: &[u8]) -> Vec<u8> {
        let n = self.next;
        self.next += 1;
        let mut head = vec![DATA];
        head.extend(self.theirs.to_be_bytes());
        head.extend(n.to_be_bytes());
        seal(&self.out, n, &head, inner)
    }

    /// A datagram of the game's, as it goes on the wire: one or more. None if it is too long even for pieces.
    pub fn seal(&mut self, datagram: &[u8]) -> Option<Vec<Vec<u8>>> {
        if datagram.len() < PART + PIECE_HEAD {
            return Some(vec![self.data(&[&[WHOLE], datagram].concat())]);
        }
        let count = datagram.len().div_ceil(PART);
        if count > MOST_PIECES {
            return None;
        }
        self.message = self.message.wrapping_add(1);
        let message = self.message.to_be_bytes();
        let pieces = datagram.chunks(PART).enumerate();
        Some(
            pieces
                .map(|(n, part)| self.data(&[&[PIECE, message[0], message[1], n as u8, count as u8], part].concat()))
                .collect(),
        )
    }

    /// Reads a datagram of ours for this line. A datagram of the game's when one is whole, else None.
    pub fn open(&mut self, wire: &[u8], now: Instant) -> Option<Vec<u8>> {
        if wire.len() > WIRE || wire.first() != Some(&DATA) || u32_at(wire, 1)? != self.mine {
            return None;
        }
        let n = u64::from_be_bytes(wire.get(5..HEAD)?.try_into().ok()?);
        if !self.window.fresh(n) {
            return None;
        }
        let inner = unseal(&self.inn, n, &wire[..HEAD], &wire[HEAD..])?;
        self.window.take(n);
        match *inner.first()? {
            WHOLE => Some(inner[1..].to_vec()),
            PIECE => self.piece(&inner, now),
            END => {
                self.ended = true;
                None
            }
            _ => None,
        }
    }

    fn piece(&mut self, inner: &[u8], now: Instant) -> Option<Vec<u8>> {
        let head = inner.get(..PIECE_HEAD)?;
        let (message, n, count) = (u16::from_be_bytes([head[1], head[2]]), usize::from(head[3]), usize::from(head[4]));
        if n >= count || count > MOST_PIECES {
            return None;
        }
        self.assembling.retain(|_, a| now.duration_since(a.since) < ASSEMBLY);
        if !self.assembling.contains_key(&message) && self.assembling.len() >= ASSEMBLING {
            return None;
        }
        let a = self.assembling.entry(message).or_insert_with(|| Assembly { since: now, parts: vec![None; count] });
        if a.parts.len() != count {
            return None;
        }
        a.parts[n] = Some(inner[PIECE_HEAD..].to_vec());
        if a.parts.iter().any(Option::is_none) {
            return None;
        }
        let whole = self.assembling.remove(&message)?.parts.into_iter().flatten().flatten().collect();
        Some(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn papers() -> Papers {
        Papers { build: [7; 32], token: "nplnid1.payload.signature".into() }
    }

    /// A joiner and a host, with a line between them.
    fn line() -> (Line, Line) {
        let room = RoomKey::default();
        let hello = Hello::new(&room.public(), &papers()).unwrap();
        let opening = room.open(hello.bytes()).unwrap();
        assert_eq!(opening.papers, papers());
        let (host, welcome) = opening.accept();
        let joiner = hello.answer(&welcome).unwrap().unwrap();
        assert_eq!((joiner.mine, joiner.theirs), (host.theirs, host.mine));
        (joiner, host)
    }

    #[test]
    fn datagrams_go_both_ways_and_only_once() {
        let (mut joiner, mut host) = line();
        let now = Instant::now();
        let sealed = joiner.seal(b"getstatus").unwrap();
        assert_eq!(sealed.len(), 1);
        assert!(!sealed[0].windows(9).any(|w| w == b"getstatus"), "nothing is in the clear");
        assert_eq!(host.open(&sealed[0], now).as_deref(), Some(&b"getstatus"[..]));
        assert_eq!(host.open(&sealed[0], now), None, "the same datagram again is not taken");
        let back = host.seal(b"statusResponse").unwrap();
        assert_eq!(joiner.open(&back[0], now).as_deref(), Some(&b"statusResponse"[..]));
        // One changed byte anywhere and it is nothing.
        let mut bad = joiner.seal(b"x").unwrap().remove(0);
        for n in 0..bad.len() {
            bad[n] ^= 1;
            assert_eq!(host.open(&bad, now), None, "byte {n}");
            bad[n] ^= 1;
        }
        assert_eq!(host.open(&bad, now).as_deref(), Some(&b"x"[..]));
        // What the joiner sealed is not for the joiner.
        let own = joiner.seal(b"y").unwrap().remove(0);
        assert_eq!(joiner.open(&own, now), None);
        // Only the other side can end it.
        let end = host.end();
        assert!(!joiner.ended() && joiner.open(&end, now).is_none() && joiner.ended() && !host.ended());
    }

    #[test]
    fn late_datagrams_are_taken_within_the_window() {
        let (mut joiner, mut host) = line();
        let now = Instant::now();
        let all: Vec<_> = (0..1100).map(|n| joiner.seal(&[n as u8]).unwrap().remove(0)).collect();
        assert!(host.open(&all[1099], now).is_some());
        assert!(host.open(&all[1050], now).is_some(), "late, but within the window");
        assert!(host.open(&all[1050], now).is_none());
        assert!(host.open(&all[10], now).is_none(), "too late");
        assert!(host.open(&all[1098], now).is_some());
        // Taken almost a window ago: its word is the one the top is in now, and it must still not come twice.
        let (mut joiner, mut host) = line();
        let all: Vec<_> = (0..1101).map(|n| joiner.seal(&[n as u8]).unwrap().remove(0)).collect();
        assert!(host.open(&all[100], now).is_some() && host.open(&all[1100], now).is_some());
        assert!(host.open(&all[100], now).is_none());
        assert!(host.open(&all[149], now).is_some() && host.open(&all[149], now).is_none());
    }

    #[test]
    fn long_datagrams_go_in_pieces_in_any_order() {
        let (mut joiner, mut host) = line();
        let now = Instant::now();
        let long: Vec<u8> = (0..4000).map(|n| (n * 7) as u8).collect();
        let mut pieces = joiner.seal(&long).unwrap();
        assert_eq!(pieces.len(), 4);
        assert!(pieces.iter().all(|p| p.len() <= WIRE));
        pieces.swap(0, 3);
        let got: Vec<_> = pieces.iter().filter_map(|p| host.open(p, now)).collect();
        assert_eq!(got, std::slice::from_ref(&long));
        // A datagram that just fits goes whole.
        assert_eq!(joiner.seal(&[1; WIRE - HEAD - TAG - 1]).unwrap().len(), 1);
        assert!(joiner.seal(&vec![0; PART * MOST_PIECES + 1]).is_none());
        // Pieces of a datagram whose rest never comes are forgotten.
        let lost = joiner.seal(&long).unwrap();
        assert_eq!(host.open(&lost[0], now), None);
        assert!(host.open(&lost[1], now + ASSEMBLY * 2).is_none());
        assert!(host.assembling.values().all(|a| a.parts.iter().filter(|p| p.is_some()).count() == 1));
    }

    #[test]
    fn only_the_room_s_key_reads_a_hello() {
        let (room, other) = (RoomKey::default(), RoomKey::default());
        let hello = Hello::new(&room.public(), &papers()).unwrap();
        assert!(other.open(hello.bytes()).is_none());
        let mut bad = hello.bytes().to_vec();
        bad[40] ^= 1;
        assert!(room.open(&bad).is_none());
        assert!(Hello::new(&room.public(), &Papers { build: [0; 32], token: "x".repeat(TOKEN + 1) }).is_none());
        assert!(hello.bytes().len() + TOKEN - papers().token.len() <= WIRE, "the longest hello fits");
    }

    #[test]
    fn a_refusal_says_why_to_that_joiner_alone() {
        let room = RoomKey::default();
        let (a, b) = (Hello::new(&room.public(), &papers()).unwrap(), Hello::new(&room.public(), &papers()).unwrap());
        let no = room.open(a.bytes()).unwrap().refuse(Refusal::Kicked);
        assert_eq!(a.answer(&no).map(|r| r.err()), Some(Some(Refusal::Kicked)));
        assert!(b.answer(&no).is_none(), "another joiner's");
        // Nobody else can say no in the host's name.
        let mut forged = no.clone();
        forged[5] ^= 1;
        assert!(a.answer(&forged).is_none());
    }

    #[test]
    fn a_welcome_is_for_its_hello() {
        let room = RoomKey::default();
        let (a, b) = (Hello::new(&room.public(), &papers()).unwrap(), Hello::new(&room.public(), &papers()).unwrap());
        let (_, welcome) = room.open(a.bytes()).unwrap().accept();
        // b has another number; with a's number put in, the keys are still not b's.
        assert!(b.answer(&welcome).is_none());
        let mut moved = welcome.clone();
        moved[1..5].copy_from_slice(&b.me.to_be_bytes());
        assert!(b.answer(&moved).is_none());
        // A host without the room's key cannot answer.
        let impostor = RoomKey::default();
        let hello = Hello::new(&room.public(), &papers()).unwrap();
        let mut hijacked = hello.bytes().to_vec();
        hijacked[6..38].copy_from_slice(&PublicKey::from(&StaticSecret::from([9; 32])).to_bytes());
        assert!(impostor.open(hello.bytes()).is_none() && room.open(&hijacked).is_none());
    }

    #[test]
    fn first_bytes_are_ours_alone() {
        let (mut joiner, _) = line();
        let room = RoomKey::default();
        let hello = Hello::new(&room.public(), &papers()).unwrap();
        let opening = room.open(hello.bytes()).unwrap();
        for d in [
            hello.bytes().to_vec(),
            opening.accept().1,
            opening.refuse(Refusal::Busy),
            joiner.seal(b"x").unwrap()[0].clone(),
        ] {
            assert!(d[0] >= 0xE0 && d[0] != b'B' && d[0] != b'F', "{:x}", d[0]);
            assert!(d[0] & 0xC0 != 0, "never a STUN message");
        }
        assert_eq!(line_of(&joiner.seal(b"x").unwrap()[0]), Some(joiner.theirs));
    }
}
