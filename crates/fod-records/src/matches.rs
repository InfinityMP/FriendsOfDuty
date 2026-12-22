//! Matches waiting for their players' word. When a ranked match ends, each player's game reports the whole final
//! scoreboard, and a player's line counts only when more than half of the other players who reported give the same
//! numbers: a player's own report never counts for their own line. In a match of two, the other's report is enough.
//!
//! Only players in the match have a say: a reporter counts when more than half of the other reports name them.
//!
//! All of it is kept in memory, and forgotten soon after it is decided: who played with whom never reaches the disk.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

/// How long a match waits for its players' reports, from the first one.
pub const WINDOW: Duration = Duration::from_secs(90);
/// How long a decided match is remembered, for the games that ask what became of theirs.
pub const KEPT: Duration = Duration::from_secs(600);
/// The most matches remembered at once.
pub const MOST_MATCHES: usize = 4096;
/// The most lines on a scoreboard: the most players a room holds.
pub const MOST_LINES: usize = 64;

/// A player's line on a scoreboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub kills: u64,
    pub deaths: u64,
}

/// What became of a player's line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Waiting,
    Counted {
        kills: u64,
        deaths: u64,
        rank: u32,
    },
    /// The others did not give the same numbers, or there were none.
    Refused,
}

/// A scoreboard, by the lower-case names on it.
pub type Board = BTreeMap<String, Line>;

enum Stage {
    Open,
    /// Taken to be written down.
    Deciding,
    Decided(Instant, HashMap<String, Verdict>),
}

struct Match {
    board: u32,
    first: Instant,
    /// Each reporter's scoreboard, by the reporter's name in lower case.
    reports: BTreeMap<String, Board>,
    stage: Stage,
}

impl Match {
    /// Everybody named on a scoreboard has reported.
    fn complete(&self) -> bool {
        self.reports.values().flat_map(|b| b.keys()).all(|k| self.reports.contains_key(k))
    }
}

/// Why a report is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The match is on another board.
    OtherBoard,
    /// Too many matches are waiting.
    Busy,
}

#[derive(Default)]
pub struct Matches {
    all: HashMap<String, Match>,
}

/// A match to write down: its board, and the lines that count, by lower-case name, as more than half of the others
/// gave them.
pub struct Due {
    pub id: String,
    pub board: u32,
    pub counted: Board,
    /// Everybody else it is about: those named, and those who reported.
    pub refused: Vec<String>,
}

impl Matches {
    /// `reporter`'s scoreboard for the match `id`. The first word of each player stays: a report sent again changes
    /// nothing, and one that comes after the match is decided is not taken.
    pub fn report(
        &mut self,
        id: &str,
        board: u32,
        reporter: &str,
        lines: Board,
        now: Instant,
    ) -> Result<Verdict, Refusal> {
        let reporter = reporter.to_lowercase();
        if !self.all.contains_key(id) && self.all.len() >= MOST_MATCHES {
            return Err(Refusal::Busy);
        }
        let m = self.all.entry(id.into()).or_insert_with(|| Match {
            board,
            first: now,
            reports: BTreeMap::new(),
            stage: Stage::Open,
        });
        if m.board != board {
            return Err(Refusal::OtherBoard);
        }
        if let Stage::Open = m.stage {
            m.reports.entry(reporter.clone()).or_insert(lines);
        }
        Ok(verdict_of(m, &reporter))
    }

    /// What became of `who`'s line in the match `id`; None for a match not known, or forgotten.
    pub fn verdict(&self, id: &str, who: &str) -> Option<Verdict> {
        self.all.get(id).map(|m| verdict_of(m, &who.to_lowercase()))
    }

    /// The matches to decide now: everybody named has reported, or the window has passed. Forgets those decided long
    /// enough ago.
    pub fn due(&mut self, now: Instant) -> Vec<Due> {
        self.all.retain(|_, m| !matches!(m.stage, Stage::Decided(at, _) if now.duration_since(at) > KEPT));
        let mut due = Vec::new();
        for (id, m) in &mut self.all {
            if matches!(m.stage, Stage::Open) && (m.complete() || now.duration_since(m.first) >= WINDOW) {
                m.stage = Stage::Deciding;
                let counted = agreed(&m.reports);
                let mut refused: Vec<String> = m.reports.keys().cloned().collect();
                refused.extend(m.reports.values().flat_map(|b| b.keys().cloned()));
                refused.sort();
                refused.dedup();
                refused.retain(|k| !counted.contains_key(k));
                due.push(Due { id: id.clone(), board: m.board, counted, refused });
            }
        }
        due
    }

    /// What became of each line of a match given by [`Matches::due`].
    pub fn decided(&mut self, id: &str, verdicts: HashMap<String, Verdict>, now: Instant) {
        if let Some(m) = self.all.get_mut(id) {
            m.stage = Stage::Decided(now, verdicts);
            // Nothing of who played with whom is needed any more.
            m.reports.clear();
        }
    }
}

fn verdict_of(m: &Match, who: &str) -> Verdict {
    match &m.stage {
        Stage::Decided(_, v) => v.get(who).cloned().unwrap_or(Verdict::Refused),
        _ => Verdict::Waiting,
    }
}

/// The lines that count: for each player named, the numbers that more than half of the other voters give. A voter is
/// a reporter that more than half of the other reports name.
pub fn agreed(reports: &BTreeMap<String, Board>) -> Board {
    let others = reports.len().saturating_sub(1);
    let named = |who: &str| reports.iter().filter(|(r, b)| r.as_str() != who && b.contains_key(who)).count();
    let voters: Vec<(&String, &Board)> = reports.iter().filter(|(r, _)| 2 * named(r) > others).collect();
    let mut counted = Board::new();
    for player in voters.iter().flat_map(|(_, b)| b.keys()) {
        if counted.contains_key(player) {
            continue;
        }
        let others: Vec<&Board> = voters.iter().filter(|(r, _)| *r != player).map(|(_, b)| *b).collect();
        let mut said: Vec<(&Line, usize)> = Vec::new();
        for line in others.iter().filter_map(|b| b.get(player)) {
            match said.iter_mut().find(|(l, _)| (l.kills, l.deaths) == (line.kills, line.deaths)) {
                Some((_, n)) => *n += 1,
                None => said.push((line, 1)),
            }
        }
        if let Some((line, _)) = said.into_iter().find(|(_, n)| 2 * n > others.len()) {
            counted.insert(player.clone(), line.clone());
        }
    }
    counted
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names, kills and deaths.
    type Lines<'a> = &'a [(&'a str, u64, u64)];

    fn board(lines: Lines) -> Board {
        let line = |&(n, kills, deaths): &(&str, u64, u64)| (n.to_lowercase(), Line { name: n.into(), kills, deaths });
        lines.iter().map(line).collect()
    }

    fn reports(all: &[(&str, Lines)]) -> BTreeMap<String, Board> {
        all.iter().map(|(r, lines)| (r.to_lowercase(), board(lines))).collect()
    }

    fn names(b: &Board) -> Vec<(&str, u64, u64)> {
        b.values().map(|l| (l.name.as_str(), l.kills, l.deaths)).collect()
    }

    #[test]
    fn in_a_match_of_two_the_other_is_enough() {
        let both: &[(&str, u64, u64)] = &[("Ann", 3, 2), ("Bob", 2, 3)];
        assert_eq!(names(&agreed(&reports(&[("Ann", both), ("Bob", both)]))), [("Ann", 3, 2), ("Bob", 2, 3)]);
        // Ann says she did better than Bob saw: her own word does not count, so her line counts as Bob gives it.
        let ann: &[(&str, u64, u64)] = &[("Ann", 9, 0), ("Bob", 2, 3)];
        assert_eq!(names(&agreed(&reports(&[("Ann", ann), ("Bob", both)]))), [("Ann", 3, 2), ("Bob", 2, 3)]);
        // Bob leaves Ann off his scoreboard. Then Ann has no say, as nobody else names her, and nobody is left to
        // confirm Bob: nothing counts.
        let bob: &[(&str, u64, u64)] = &[("Bob", 2, 3)];
        assert!(agreed(&reports(&[("Ann", both), ("Bob", bob)])).is_empty());
        // Alone, nobody counts: there is nobody else to agree.
        assert!(agreed(&reports(&[("Ann", both)])).is_empty());
    }

    #[test]
    fn more_than_half_of_the_others_must_agree() {
        let right: &[(&str, u64, u64)] = &[("Ann", 5, 1), ("Bob", 1, 2), ("Cid", 2, 3), ("Dee", 0, 2)];
        let wrong: &[(&str, u64, u64)] = &[("Ann", 5, 1), ("Bob", 1, 2), ("Cid", 7, 3), ("Dee", 0, 2)];
        // Cid and Dee give Cid more kills than he had. Cid's own word does not count for Cid, and two of the three
        // others give the right numbers.
        let r = reports(&[("Ann", right), ("Bob", right), ("Cid", wrong), ("Dee", wrong)]);
        assert_eq!(agreed(&r).get("cid").map(|l| l.kills), Some(2));
        assert_eq!(agreed(&r).len(), 4);
        // With a fifth player, two against two is not more than half: Cid's line does not count, and the rest do.
        let eve: &[(&str, u64, u64)] = &[("Eve", 1, 1)];
        let (right, wrong) = ([right, eve].concat(), [wrong, eve].concat());
        let (right, wrong) = (right.as_slice(), wrong.as_slice());
        let r = reports(&[("Ann", right), ("Bob", right), ("Cid", wrong), ("Dee", wrong), ("Eve", wrong)]);
        assert_eq!(names(&agreed(&r)), [("Ann", 5, 1), ("Bob", 1, 2), ("Dee", 0, 2), ("Eve", 1, 1)]);
        // A report without a line for someone is one that does not agree.
        let short: &[(&str, u64, u64)] = &[("Ann", 5, 1), ("Bob", 1, 2), ("Dee", 0, 2)];
        let r = reports(&[("Ann", short), ("Bob", short), ("Cid", right), ("Dee", right)]);
        assert!(!agreed(&r).contains_key("cid"));
    }

    #[test]
    fn only_players_of_the_match_have_a_say() {
        let match_: &[(&str, u64, u64)] = &[("Ann", 3, 2), ("Bob", 2, 3)];
        // Eve names herself and lies about Ann, but neither Ann nor Bob names her: she is no voter.
        let eve: &[(&str, u64, u64)] = &[("Ann", 0, 9), ("Bob", 2, 3), ("Eve", 50, 0)];
        let r = reports(&[("Ann", match_), ("Bob", match_), ("Eve", eve)]);
        assert_eq!(names(&agreed(&r)), [("Ann", 3, 2), ("Bob", 2, 3)]);
    }

    #[test]
    fn a_match_waits_for_everybody_or_the_window() {
        let (mut m, now) = (Matches::default(), Instant::now());
        let both = board(&[("Ann", 3, 2), ("Bob", 2, 3)]);
        assert_eq!(m.report("m1", 0, "Ann", both.clone(), now), Ok(Verdict::Waiting));
        assert!(m.due(now).is_empty(), "Bob has not said yet");
        assert_eq!(m.report("m1", 1, "Bob", both.clone(), now), Err(Refusal::OtherBoard));
        assert_eq!(m.report("m1", 0, "bob", both.clone(), now), Ok(Verdict::Waiting));
        let due = m.due(now);
        assert_eq!((due.len(), due[0].counted.len(), due[0].refused.len()), (1, 2, 0));
        assert!(m.due(now).is_empty(), "taken once");
        let counted = Verdict::Counted { kills: 3, deaths: 2, rank: 1 };
        m.decided("m1", HashMap::from([("ann".into(), counted.clone())]), now);
        assert_eq!(m.verdict("m1", "ANN"), Some(counted));
        assert_eq!(m.verdict("m1", "bob"), Some(Verdict::Refused), "nothing written for Bob here");
        // Too late to say more.
        assert_eq!(m.report("m1", 0, "Cid", both.clone(), now), Ok(Verdict::Refused));
        assert_eq!(m.verdict("m2", "ann"), None);
        // A match whose players do not all report is decided when the window has passed, and forgotten later.
        m.report("m2", 0, "Ann", both, now).unwrap();
        assert!(m.due(now + WINDOW - Duration::from_secs(1)).is_empty());
        let due = m.due(now + WINDOW);
        assert_eq!((due[0].counted.len(), due[0].refused.clone()), (0, vec!["ann".to_string(), "bob".to_string()]));
        m.decided("m2", HashMap::new(), now + WINDOW);
        assert!(m.due(now + WINDOW + KEPT + Duration::from_secs(1)).is_empty());
        assert_eq!((m.verdict("m1", "ann"), m.verdict("m2", "ann")), (None, None));
    }

    #[test]
    fn there_is_room_for_only_so_many() {
        let (mut m, now) = (Matches::default(), Instant::now());
        for n in 0..MOST_MATCHES {
            m.report(&n.to_string(), 0, "Ann", board(&[("Ann", 0, 0)]), now).unwrap();
        }
        assert_eq!(m.report("one more", 0, "Ann", Board::new(), now), Err(Refusal::Busy));
        assert_eq!(m.report("0", 0, "Bob", board(&[("Bob", 0, 0)]), now), Ok(Verdict::Waiting));
    }
}
