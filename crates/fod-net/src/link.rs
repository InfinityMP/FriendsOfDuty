//! One line between two players. Messages arrive whole, once and in order; the game's own packets go as they are, and
//! may be lost.
//!
//! It only makes and reads datagrams. Whoever owns it says when it is, and sends them: by any path there is.

use crate::bytes::{Reader, Writer};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The first byte of a datagram, after our mark.
pub const PIECE: u8 = 3;
pub const DATA: u8 = 4;
pub const END: u8 = 5;

/// Longest piece of a message in one datagram, so that no network has to split it.
const LONGEST: usize = 1000;
/// Longest message we take.
const MESSAGE: usize = 64 << 10;
/// Pieces on their way at once.
const WINDOW: usize = 16;
const AGAIN: Duration = Duration::from_millis(150);
const ALIVE: Duration = Duration::from_secs(1);
/// So long without a word, and the other is gone.
pub const SILENCE: Duration = Duration::from_secs(6);

pub struct Link {
    /// Made up by the one who calls: only the two know it.
    pub id: u64,
    waiting: VecDeque<(u32, bool, Vec<u8>)>,
    next: u32,
    /// The last piece we have from the other.
    have: u32,
    /// We have to say so.
    owed: bool,
    message: Vec<u8>,
    sent: Option<Instant>,
    heard: Instant,
}

impl Link {
    pub fn new(id: u64, now: Instant) -> Self {
        let (waiting, message) = (VecDeque::new(), Vec::new());
        Self { id, waiting, next: 1, have: 0, owed: false, message, sent: None, heard: now }
    }

    pub fn send(&mut self, message: &[u8]) {
        let pieces = message.len().div_ceil(LONGEST).max(1);
        for (n, part) in message.chunks(LONGEST).enumerate() {
            self.waiting.push_back((self.next, n + 1 == pieces, part.to_vec()));
            self.next += 1;
        }
        self.sent = None; // at once
    }

    pub fn lost(&self, now: Instant) -> bool {
        now.duration_since(self.heard) > SILENCE
    }

    /// Everything was taken by the other.
    pub fn done(&self) -> bool {
        self.waiting.is_empty()
    }

    /// The datagrams to send now.
    pub fn due(&mut self, now: Instant) -> Vec<Vec<u8>> {
        let pause = self.sent.map(|s| now.duration_since(s));
        let again = !self.waiting.is_empty() && pause.is_none_or(|p| p >= AGAIN);
        if !again && !self.owed && pause.is_some_and(|p| p < ALIVE) {
            return Vec::new();
        }
        let piece = |number: u32, last: bool, part: &[u8]| {
            let mut w = Writer::new(PIECE);
            w.u64(self.id).u32(number).u32(self.have).u8(last.into());
            w.0.extend(part);
            w.0
        };
        let mut out: Vec<_> = if again {
            self.waiting.iter().take(WINDOW).map(|(n, last, part)| piece(*n, *last, part)).collect()
        } else {
            Vec::new()
        };
        if out.is_empty() {
            out.push(piece(0, false, &[]));
        }
        if again || pause.is_none_or(|p| p >= ALIVE) {
            self.sent = Some(now);
        }
        self.owed = false;
        out
    }

    /// Takes a `PIECE`, without its first byte and the link's number. Gives a message if this was the last of one.
    pub fn take(&mut self, mut r: Reader, now: Instant) -> Option<Vec<u8>> {
        let (number, taken, last) = (r.u32()?, r.u32()?, r.u8()? != 0);
        self.heard = now;
        let before = self.waiting.len();
        while self.waiting.front().is_some_and(|w| w.0 <= taken) {
            self.waiting.pop_front();
        }
        if self.waiting.len() < before {
            self.sent = None; // there is room for more
        }
        if number == 0 {
            return None;
        }
        self.owed = true;
        if number != self.have + 1 || self.message.len() + r.0.len() > MESSAGE {
            return None;
        }
        self.have = number;
        self.message.extend(r.0);
        last.then(|| std::mem::take(&mut self.message))
    }

    /// The other is there, as a packet of the game shows.
    pub fn heard(&mut self, now: Instant) {
        self.heard = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_arrive_over_a_bad_line() {
        let start = Instant::now();
        let (mut a, mut b) = (Link::new(9, start), Link::new(9, start));
        let messages: Vec<Vec<u8>> =
            [1, 999, 1000, 1001, 40_000, 3].map(|n| (0..n).map(|x| (x * 7) as u8).collect()).into();
        messages.iter().for_each(|m| a.send(m));
        let (mut got, mut n) = (Vec::new(), 0u32);
        for step in 0..4000 {
            let now = start + Duration::from_millis(step * 5);
            for (from_a, d) in
                a.due(now).into_iter().map(|d| (true, d)).chain(b.due(now).into_iter().map(|d| (false, d)))
            {
                n = n.wrapping_mul(1_103_515_245).wrapping_add(12345);
                // One in three is lost, and some come twice.
                for _ in 0..[0, 1, 2, 1, 0, 1][(n >> 16) as usize % 6] {
                    let to = if from_a { &mut b } else { &mut a };
                    let mut r = Reader(&d[1..]);
                    assert_eq!(r.u64(), Some(9));
                    got.extend(to.take(r, now));
                }
            }
            if got.len() == messages.len() && a.done() {
                break;
            }
        }
        assert!(got == messages, "{} of {}", got.len(), messages.len());
    }

    #[test]
    fn silence_is_noticed_and_nonsense_is_not_an_error() {
        let start = Instant::now();
        let mut l = Link::new(1, start);
        assert_eq!(l.due(start).len(), 1);
        assert!(l.due(start + Duration::from_millis(500)).is_empty());
        assert_eq!(l.due(start + Duration::from_millis(1001)).len(), 1);
        for cut in 0..9 {
            assert!(l.take(Reader(&[0; 9][..cut]), start).is_none());
        }
        assert!(!l.lost(start + SILENCE) && l.lost(start + SILENCE + Duration::from_secs(1)));
    }
}
