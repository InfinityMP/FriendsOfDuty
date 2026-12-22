//! A match's final scoreboard, as the host's game has it when the match ends, for every player's game to report to
//! the leaderboards. There a player's line counts only when the other players' games give the same numbers.
//!
//! The host's mod sends it to the others in the game's own commands, which arrive, in order, and hold at most 400
//! bytes each: a scoreboard goes in parts.

/// A player's name in the game: 3 to 16 letters, digits, `-` and `_`.
pub fn name_ok(n: &str) -> bool {
    (3..=16).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A number no other match has.
pub fn new_id() -> [u8; 16] {
    let mut id = [0; 16];
    getrandom::fill(&mut id).expect("the system gives random numbers");
    id
}

/// The most players on a scoreboard: the most a room holds.
pub const MOST_LINES: usize = 64;
/// What begins each part.
const MARK: &[u8; 4] = b"fsb1";
/// The lines in one part: a line is at most 21 bytes, and a part has 22 before them.
const PER_PART: usize = 18;

/// A player's line: their score, which the leaderboards keep as kills, and their deaths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub name: String,
    pub kills: u16,
    pub deaths: u16,
}

/// A match's final scoreboard, and the id the host's game gave the match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    pub id: [u8; 16],
    pub lines: Vec<Line>,
}

impl Board {
    /// The match's id as the leaderboards know it.
    pub fn id_text(&self) -> String {
        self.id.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The parts that carry it.
    pub fn parts(&self) -> Vec<Vec<u8>> {
        let lines = &self.lines[..self.lines.len().min(MOST_LINES)];
        let chunks: Vec<&[Line]> = if lines.is_empty() { vec![&[]] } else { lines.chunks(PER_PART).collect() };
        let count = chunks.len() as u8;
        let part = |(n, chunk): (usize, &&[Line])| {
            let mut out = MARK.to_vec();
            out.extend(self.id);
            out.extend([n as u8, count]);
            for l in chunk.iter() {
                out.push(l.name.len() as u8);
                out.extend(l.name.as_bytes());
                out.extend(l.kills.to_be_bytes());
                out.extend(l.deaths.to_be_bytes());
            }
            out
        };
        chunks.iter().enumerate().map(part).collect()
    }
}

/// A part: the scoreboard's id, the part's number and how many there are, and its lines.
fn read(data: &[u8]) -> Option<([u8; 16], usize, usize, Vec<Line>)> {
    let rest = data.strip_prefix(MARK)?;
    let (id, rest) = rest.split_first_chunk::<16>()?;
    let ([n, count], mut rest) = rest.split_first_chunk::<2>()?;
    let (n, count) = (usize::from(*n), usize::from(*count));
    if n >= count || count > MOST_LINES.div_ceil(PER_PART) {
        return None;
    }
    let mut lines = Vec::new();
    while let Some((&length, after)) = rest.split_first() {
        let (name, after) = after.split_at_checked(usize::from(length))?;
        let (kills, after) = after.split_first_chunk::<2>()?;
        let (deaths, after) = after.split_first_chunk::<2>()?;
        let name = std::str::from_utf8(name).ok().filter(|n| name_ok(n))?;
        let (kills, deaths) = (u16::from_be_bytes(*kills), u16::from_be_bytes(*deaths));
        lines.push(Line { name: name.into(), kills, deaths });
        rest = after;
    }
    (lines.len() <= PER_PART).then_some((*id, n, count, lines))
}

/// The parts of a scoreboard as they arrive, until all of one are here.
#[derive(Default)]
pub struct Gathering {
    id: Option<[u8; 16]>,
    parts: Vec<Option<Vec<Line>>>,
}

impl Gathering {
    /// Takes a part: the whole scoreboard once its last part is here. A part of another scoreboard begins anew.
    pub fn take(&mut self, data: &[u8]) -> Option<Board> {
        let (id, n, count, lines) = read(data)?;
        if self.id != Some(id) || self.parts.len() != count {
            (self.id, self.parts) = (Some(id), vec![None; count]);
        }
        self.parts[n] = Some(lines);
        if !self.parts.iter().all(Option::is_some) {
            return None;
        }
        self.id = None;
        Some(Board { id, lines: self.parts.drain(..).flatten().flatten().collect() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(players: usize) -> Board {
        let line = |n: usize| Line { name: format!("Player_{n}"), kills: n as u16, deaths: 500 + n as u16 };
        Board { id: [7; 16], lines: (0..players).map(line).collect() }
    }

    #[test]
    fn a_scoreboard_goes_in_parts_and_comes_back_whole() {
        for players in [0, 1, 18, 19, 64] {
            let b = board(players);
            let parts = b.parts();
            assert_eq!(parts.len(), players.div_ceil(PER_PART).max(1));
            assert!(parts.iter().all(|p| p.len() <= 400), "a command holds no more");
            let mut g = Gathering::default();
            let (last, first) = parts.split_last().unwrap();
            assert!(first.iter().all(|p| g.take(p).is_none()), "not until the last part");
            assert_eq!(g.take(last), Some(b), "{players}");
        }
        assert_eq!(board(1).id_text(), "07".repeat(16));
    }

    #[test]
    fn parts_of_another_scoreboard_begin_anew() {
        let (a, mut b) = (board(30), board(30));
        b.id = [8; 16];
        let mut g = Gathering::default();
        assert!(g.take(&a.parts()[0]).is_none());
        assert!(g.take(&b.parts()[1]).is_none());
        assert_eq!(g.take(&b.parts()[0]), Some(b));
    }

    #[test]
    fn nonsense_is_no_part() {
        let good = board(2).parts().remove(0);
        let mut bad_name = good.clone();
        bad_name[23] = b' ';
        let mut past_the_end = good.clone();
        past_the_end[20] = 1;
        for data in [&good[..10], &good[..good.len() - 1], &bad_name, &past_the_end, b"other"] {
            assert!(read(data).is_none(), "{data:?}");
        }
        assert!(read(&good).is_some());
    }
}
