//! The game's leaderboards on the network's: a match counts by its final scoreboard, which every player's game reports,
//! and what the game asks of its boards is asked there. The game has one board, 0: the kills of a whole career, and the
//! deaths beside them.

use crate::abi::NetplayScore;
use crate::scoreboard::{Board, Line};
use fod_plugin::rooms::{ScoreAnswer, ScoreAsk, ScoreRow};
use std::ffi::CStr;
use std::time::{Duration, Instant};

/// The board's name on the network.
pub const KILLS: &CStr = c"kills";
/// What the player is told when a match they played does not count. It is true either way: the others gave other
/// numbers, or too few of them reported.
pub const DID_NOT_COUNT: &str = "This match didn't count: its final score couldn't be confirmed.";
/// The most rows a network gives at once.
const ROWS: u32 = 100;
/// How long after a match ends its final scoreboard may be reported: the game records the match ten seconds after.
const FRESH: Duration = Duration::from_secs(120);
/// How often the player's friends are asked for.
const FRIENDS_EVERY: Duration = Duration::from_secs(60);
/// The most answers kept for the game.
const KEPT: usize = 64;
/// Asked for the friends' names alone. The game's own tickets are smaller.
const FRIENDS: u32 = 1 << 16;

/// Which rows, by netplay.h.
const ALL: u32 = 0;
const FRIENDS_ONLY: u32 = 1;
const AROUND_ME: u32 = 2;

/// A question for the network: its number, which rows, from which place on, and how many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Question {
    pub request: u32,
    pub which: u32,
    pub first: u32,
    pub count: u32,
}

enum Waiting {
    Asked(ScoreAsk),
    Ready(ScoreAnswer),
}

#[derive(Default)]
pub struct Boards {
    tickets: u32,
    waiting: Vec<(u32, Waiting)>,
    /// The match that ended last, until the game records it.
    last: Option<(Board, Instant)>,
    /// Friends who are on the board, and when they were asked for.
    friends: Vec<String>,
    looked: Option<Instant>,
}

fn text(bytes: &[u8]) -> String {
    CStr::from_bytes_until_nul(bytes).map(|t| t.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A row as the game keeps it: the first word beside the score is the deaths.
fn row(s: &NetplayScore, place: u32) -> ScoreRow {
    let mut info = (s.also[0].clamp(0, u32::MAX.into()) as u32).to_be_bytes().to_vec();
    info.resize(64, 0);
    let at = u64::try_from(s.when).unwrap_or(0).saturating_mul(1000);
    ScoreRow { name: text(&s.name), place, rank: s.place, score: s.score, info, at }
}

fn nothing(ask: &ScoreAsk) -> ScoreAnswer {
    match ask {
        ScoreAsk::Record { .. } => ScoreAnswer::Recorded { rank: 0 },
        ScoreAsk::Range { .. } => ScoreAnswer::Rows { rows: Vec::new(), total: 0 },
        ScoreAsk::Players { names, .. } => ScoreAnswer::Rows { rows: vec![None; names.len()], total: 0 },
    }
}

impl Boards {
    /// The game asks. A ticket for the answer, and what to ask the network for it. `me`: the player's name.
    pub fn ask(&mut self, ask: ScoreAsk, me: &str) -> (u32, Option<Question>) {
        self.tickets = self.tickets % 0xFFFF + 1;
        let request = self.tickets;
        let (board, which, first, count) = match &ask {
            ScoreAsk::Record { board, .. } => (*board, AROUND_ME, 1, 1),
            ScoreAsk::Range { board, first, count } => (*board, ALL, (*first).max(1), (*count).min(ROWS)),
            ScoreAsk::Players { board, names } if names.iter().all(|n| n.eq_ignore_ascii_case(me)) => {
                (*board, AROUND_ME, 1, 1)
            }
            ScoreAsk::Players { board, .. } => (*board, FRIENDS_ONLY, 1, ROWS),
        };
        // Those nobody came for.
        if self.waiting.len() >= KEPT {
            self.waiting.remove(0);
        }
        let there = board == 0 && count > 0;
        let w = if there { Waiting::Asked(ask) } else { Waiting::Ready(nothing(&ask)) };
        self.waiting.push((request, w));
        (request, there.then_some(Question { request, which, first, count }))
    }

    /// The network has no leaderboards: the game's are empty.
    pub fn none(&mut self, request: u32) {
        for (_, w) in self.waiting.iter_mut().filter(|w| w.0 == request) {
            if let Waiting::Asked(ask) = w {
                *w = Waiting::Ready(nothing(ask));
            }
        }
    }

    /// The network's answer. None: the rows could not be had.
    pub fn found(&mut self, request: u32, rows: Option<&[NetplayScore]>, total: u32) {
        if request == FRIENDS {
            if let Some(rows) = rows {
                self.friends = rows.iter().filter(|r| r.me == 0).map(|r| text(&r.name)).collect();
            }
            return;
        }
        let Some((_, w)) = self.waiting.iter_mut().find(|w| w.0 == request) else { return };
        let Waiting::Asked(ask) = w else { return };
        let Some(rows) = rows else {
            *w = Waiting::Ready(ScoreAnswer::Failed);
            return;
        };
        *w = Waiting::Ready(match ask {
            ScoreAsk::Record { .. } => ScoreAnswer::Recorded { rank: rows.first().map_or(0, |r| r.place) },
            ScoreAsk::Range { first, .. } => {
                ScoreAnswer::Rows { rows: ((*first).max(1)..).zip(rows).map(|(n, r)| Some(row(r, n))).collect(), total }
            }
            // One for each name asked, in that order, whatever came back.
            ScoreAsk::Players { names, .. } => {
                let of = |n: &String| rows.iter().find(|r| text(&r.name).eq_ignore_ascii_case(n));
                ScoreAnswer::Rows { rows: names.iter().map(|n| of(n).map(|r| row(r, r.place))).collect(), total }
            }
        });
    }

    /// The answer for a ticket, once there is one. It is given once.
    pub fn take(&mut self, ticket: u32) -> Option<ScoreAnswer> {
        let at = self.waiting.iter().position(|w| w.0 == ticket && matches!(w.1, Waiting::Ready(_)))?;
        match self.waiting.remove(at).1 {
            Waiting::Ready(answer) => Some(answer),
            Waiting::Asked(_) => None,
        }
    }

    /// The friends the game may show on its boards, and what to ask the network to know them.
    pub fn friends(&mut self) -> (Vec<String>, Option<Question>) {
        let due = self.looked.is_none_or(|at| at.elapsed() >= FRIENDS_EVERY);
        if due {
            self.looked = Some(Instant::now());
        }
        let ask = Question { request: FRIENDS, which: FRIENDS_ONLY, first: 1, count: ROWS };
        (self.friends.clone(), due.then_some(ask))
    }

    /// The match is over.
    pub fn ended(&mut self, board: Board) {
        self.last = Some((board, Instant::now()));
    }

    /// The game records a match: the one that just ended, if the player is on its scoreboard. The game also records a
    /// match the player leaves, which has no final scoreboard. Err: why there is nothing to report.
    pub fn recorded(&mut self, me: &str) -> Result<Board, &'static str> {
        let fresh = self.last.take().filter(|(_, at)| at.elapsed() < FRESH);
        let (board, _) = fresh.ok_or("the match is recorded with no final scoreboard: it is not reported")?;
        let on_it = board.lines.iter().any(|l| l.name.eq_ignore_ascii_case(me));
        on_it.then_some(board).ok_or("the player is not on the match's final scoreboard: it is not reported")
    }
}

/// A line of a match as the network takes it: by the player's name, which the network vouched for when they came in.
pub fn result(l: &Line, me: &str) -> NetplayScore {
    let mut s = NetplayScore::new(l.kills.into(), l.deaths.into());
    s.name[..l.name.len()].copy_from_slice(l.name.as_bytes());
    s.me = l.name.eq_ignore_ascii_case(me).into();
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, place: u32, kills: i64, deaths: i64, me: bool) -> NetplayScore {
        let mut s = NetplayScore::new(kills, deaths);
        s.name[..name.len()].copy_from_slice(name.as_bytes());
        (s.place, s.when, s.me) = (place, 1_800_000_000, me.into());
        s
    }

    /// Name, place, rank, kills, deaths.
    type Short = (String, u32, u32, i64, u8);

    fn rows(a: Option<ScoreAnswer>) -> (Vec<Option<Short>>, u32) {
        let Some(ScoreAnswer::Rows { rows, total }) = a else { panic!("{a:?}") };
        let one = |r: ScoreRow| {
            assert_eq!((r.info.len(), r.at), (64, 1_800_000_000_000));
            (r.name, r.place, r.rank, r.score, r.info[3])
        };
        (rows.into_iter().map(|r| r.map(one)).collect(), total)
    }

    #[test]
    fn the_games_questions_are_the_networks() {
        let mut b = Boards::default();
        let names = |all: &[&str]| all.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let (range, q) = b.ask(ScoreAsk::Range { board: 0, first: 5, count: 200 }, "Ann");
        assert_eq!(q, Some(Question { request: range, which: ALL, first: 5, count: 100 }));
        assert!(b.take(range).is_none(), "not yet");
        // Equal scores share a rank, and still come one after another.
        b.found(range, Some(&[found("Bob", 4, 9, 2, false), found("Cid", 4, 9, 3, false)]), 6);
        let two = vec![Some(("Bob".into(), 5, 4, 9, 2)), Some(("Cid".into(), 6, 4, 9, 3))];
        assert_eq!(rows(b.take(range)), (two, 6));
        assert!(b.take(range).is_none(), "given once");
        let (mine, q) = b.ask(ScoreAsk::Players { board: 0, names: names(&["ann"]) }, "Ann");
        assert_eq!(q.map(|q| (q.which, q.count)), Some((AROUND_ME, 1)));
        b.found(mine, Some(&[]), 6);
        assert_eq!(rows(b.take(mine)), (vec![None], 6));
        let (some, q) = b.ask(ScoreAsk::Players { board: 0, names: names(&["Dan", "Bob", "Ann"]) }, "Ann");
        assert_eq!(q.map(|q| q.which), Some(FRIENDS_ONLY));
        b.found(some, Some(&[found("Bob", 4, 9, 2, false), found("Ann", 7, 1, 0, true)]), 2);
        let of = vec![None, Some(("Bob".into(), 4, 4, 9, 2)), Some(("Ann".into(), 7, 7, 1, 0))];
        assert_eq!(rows(b.take(some)), (of, 2));
        let (rank, _) = b.ask(ScoreAsk::Record { board: 0, score: 1, info: Vec::new() }, "Ann");
        b.found(rank, Some(&[found("Ann", 7, 1, 0, true)]), 9);
        assert_eq!(b.take(rank), Some(ScoreAnswer::Recorded { rank: 7 }));
    }

    #[test]
    fn what_cannot_be_had_is_said() {
        let mut b = Boards::default();
        let ask = || ScoreAsk::Range { board: 0, first: 1, count: 10 };
        let (away, _) = b.ask(ask(), "Ann");
        b.found(away, None, 0);
        assert_eq!(b.take(away), Some(ScoreAnswer::Failed));
        let (none, _) = b.ask(ask(), "Ann");
        b.none(none);
        assert_eq!(rows(b.take(none)), (vec![], 0));
        let (other, q) = b.ask(ScoreAsk::Range { board: 3, first: 1, count: 10 }, "Ann");
        assert!(q.is_none() && rows(b.take(other)).0.is_empty(), "the game has one board");
        let (first, _) = b.ask(ask(), "Ann");
        for _ in 0..KEPT {
            b.ask(ask(), "Ann");
        }
        b.found(first, None, 0);
        assert_eq!(b.take(first), None, "nobody came for it");
        assert_eq!(b.friends(), (vec![], Some(Question { request: FRIENDS, which: 1, first: 1, count: 100 })));
        b.found(FRIENDS, Some(&[found("Bob", 1, 9, 2, false), found("Ann", 7, 1, 0, true)]), 2);
        assert_eq!(b.friends(), (vec!["Bob".into()], None), "asked for a moment ago");
    }

    #[test]
    fn a_match_is_reported_once_by_those_who_played_it() {
        let mut b = Boards::default();
        let line = |name: &str| Line { name: name.into(), kills: 3, deaths: 1 };
        let board = Board { id: [7; 16], lines: vec![line("Ann"), line("Bob")] };
        assert!(b.recorded("Ann").is_err(), "a match the player left");
        b.ended(board.clone());
        assert_eq!(b.recorded("ann"), Ok(board.clone()));
        assert!(b.recorded("ann").is_err());
        b.ended(board);
        assert!(b.recorded("Cid").is_err());
        let r = result(&line("Ann"), "ann");
        assert_eq!((text(&r.name).as_str(), r.score, r.also[0], r.me), ("Ann", 3, 1, 1));
    }
}
