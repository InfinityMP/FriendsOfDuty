//! Vertices and indices that stay on the graphics card.
//!
//! The chip reads both from memory for each drawing. Most of a map never changes, so the card has a mirror of the
//! console's graphics memory, brought up to date page by page: each page a drawing needs is compared with the game's
//! once for each picture. Pages that change all the time are left to the caller, who brings them along with the drawing.

use crate::pipeline;
use std::collections::HashMap;
use std::ops::Range;

const PAGE: usize = 4096;
/// After this many changes a page counts as one the game writes all the time.
const RESTLESS: u8 = 2;
/// For so many pictures a new page is compared at each use, as the game may still be filling it.
const YOUNG: u8 = 4;

#[derive(Clone, Copy, Default)]
struct Page {
    /// The picture it was last compared for, from 1.
    checked: u32,
    changes: u8,
    /// For how many pictures it stayed the same. 0 is not there yet.
    age: u8,
}

pub struct Vertices {
    pages: Vec<Page>,
    /// The memory as the card has it. Untouched parts cost nothing.
    copy: Vec<u8>,
}

impl Vertices {
    pub fn new(size: usize) -> Self {
        let size = size.next_multiple_of(PAGE);
        Self { pages: vec![Page::default(); size / PAGE], copy: vec![0; size] }
    }

    /// Lets pages that changed often try again: another map may lie there now.
    pub fn forgive(&mut self) {
        self.pages.iter_mut().for_each(|p| p.changes = 0);
    }

    /// Whether the mirror has what lies in `range`, once the ranges put into `write` are written to the card.
    /// `memory` is all that is mirrored. If not, nothing was asked to be written that would harm.
    pub fn have(&mut self, range: Range<usize>, picture: u32, memory: &[u8], write: &mut Vec<Range<usize>>) -> bool {
        let pages = range.start / PAGE..range.end.div_ceil(PAGE);
        if range.end > memory.len()
            || self.pages.get(pages.clone()).is_none_or(|p| p.iter().any(|p| p.changes >= RESTLESS))
        {
            return false;
        }
        for n in pages {
            let p = &mut self.pages[n];
            if p.checked == picture && p.age >= YOUNG {
                continue;
            }
            let bytes = n * PAGE..((n + 1) * PAGE).min(memory.len());
            let (now, copy) = (&memory[bytes.clone()], &mut self.copy[bytes.clone()]);
            if p.age > 0 && *now == *copy {
                p.age = p.age.saturating_add(u8::from(p.checked != picture));
                p.checked = picture;
                continue;
            }
            if p.age > 0 {
                p.changes += 1;
                // Drawings of this picture already count on the old bytes, and all writes come before all drawings.
                if p.checked == picture {
                    p.changes = RESTLESS;
                }
                if p.changes >= RESTLESS {
                    return false;
                }
            }
            copy.copy_from_slice(now);
            (p.age, p.checked) = (1, picture);
            match write.last_mut() {
                Some(w) if w.end == bytes.start => w.end = bytes.end,
                _ => write.push(bytes),
            }
        }
        true
    }

    pub fn bytes(&self, range: Range<usize>) -> &[u8] {
        &self.copy[range]
    }
}

/// What a list of indices depends on besides the memory it is in.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ListKey {
    pub at: u32,
    pub short: bool,
    pub restart: Option<u32>,
    pub base: u32,
    pub primitive: u32,
    /// First and count, with runs that go on from each other as one.
    pub runs: Vec<(u32, u32)>,
}

/// Triangles or lines, ready to be drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct List {
    pub topology: u8,
    /// Its first index in the buffer, and how many.
    pub first: u32,
    pub count: u32,
    /// The vertices it reaches.
    pub least: u32,
    pub most: u32,
}

struct Known {
    source: Vec<u8>,
    list: List,
    changes: u8,
}

pub struct Lists {
    known: HashMap<ListKey, Known>,
    room: u32,
    used: u32,
}

impl Lists {
    pub fn new(room: u32) -> Self {
        Self { known: HashMap::new(), room, used: 0 }
    }

    pub fn clear(&mut self) {
        self.known.clear();
        self.used = 0;
    }

    /// The list for `key`, if the indices in memory are still the same.
    pub fn find(&mut self, key: &ListKey, source: &[u8]) -> Option<List> {
        self.known.get(key).filter(|k| k.source == source).map(|k| k.list)
    }

    /// Keeps a list, and gives its place if it is worth writing to the card; `Err` if everything must go first.
    pub fn keep(&mut self, key: ListKey, source: &[u8], mut list: List) -> Result<Option<u32>, ()> {
        let changes = self.known.get(&key).map_or(0, |k| k.changes.saturating_add(1));
        if changes >= RESTLESS || list.count > self.room / 4 {
            return Ok(None);
        }
        if self.used + list.count > self.room {
            return Err(());
        }
        list.first = self.used;
        self.used += list.count;
        self.known.insert(key, Known { source: source.to_vec(), list, changes });
        Ok(Some(list.first))
    }
}

/// Reads indices and makes them triangles or lines. They count from the least one.
pub fn read(key: &ListKey, source: &[u8], first: u32, out: &mut Vec<u32>) -> Option<List> {
    let one = |n: u32| {
        let i = if key.short {
            let at = (n - first) as usize * 2;
            u32::from(u16::from_be_bytes([source[at], source[at + 1]]))
        } else {
            let at = (n - first) as usize * 4;
            u32::from_be_bytes([source[at], source[at + 1], source[at + 2], source[at + 3]])
        };
        if Some(i) == key.restart { pipeline::RESTART } else { i.wrapping_add(key.base) }
    };
    let sequence: Vec<u32> = key.runs.iter().flat_map(|r| r.0..r.0 + r.1).map(one).collect();
    finish(key.primitive, &sequence, out)
}

pub fn finish(primitive: u32, sequence: &[u32], out: &mut Vec<u32>) -> Option<List> {
    let real = || sequence.iter().copied().filter(|&n| n != pipeline::RESTART);
    let (least, most) = (real().min()?, real().max()?);
    let topology = pipeline::expand(primitive, sequence, least, out);
    (!out.is_empty()).then_some(List { topology, first: 0, count: out.len() as u32, least, most })
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)] // one range is meant
mod tests {
    use super::*;

    #[test]
    fn what_never_changes_is_sent_once() {
        let mut v = Vertices::new(0x10000);
        let memory = vec![7u8; 0x10000];
        let mut have = |range, picture| {
            let mut write = Vec::new();
            (v.have(range, picture, &memory, &mut write), write)
        };
        assert_eq!(have(0x1010..0x1100, 1), (true, vec![0x1000..0x2000]));
        assert_eq!(have(0x1020..0x1200, 1), (true, vec![]));
        // Only what is new.
        assert_eq!(have(0x1800..0x3800, 2), (true, vec![0x2000..0x4000]));
        assert_eq!(have(0..0x5000, 9), (true, vec![0..0x1000, 0x4000..0x5000]));
        assert!(!have(0xF000..0x10010, 9).0);
        assert_eq!(v.bytes(0x1000..0x1002), [7, 7]);
    }

    #[test]
    fn what_always_changes_is_not_kept() {
        let mut v = Vertices::new(0x4000);
        let mut memory = vec![0u8; 0x4000];
        let mut kept = 0;
        for n in 1..10 {
            memory[0x1100] = n;
            let mut write = Vec::new();
            let have = v.have(0x1000..0x1200, n.into(), &memory, &mut write);
            assert_eq!(have, !write.is_empty(), "old bytes");
            kept += u8::from(have);
        }
        assert_eq!(kept, 2);
        v.forgive();
        assert!(v.have(0x1000..0x1200, 20, &memory, &mut Vec::new()));
    }

    #[test]
    fn a_change_within_a_picture_is_seen_and_harms_nothing() {
        let mut v = Vertices::new(0x4000);
        let mut memory = vec![0u8; 0x4000];
        assert!(v.have(0..0x100, 1, &memory, &mut Vec::new()));
        memory[0x200] = 1;
        let mut write = Vec::new();
        assert!(!v.have(0x200..0x300, 1, &memory, &mut write));
        assert!(write.is_empty());
    }

    #[test]
    fn lists_are_read_and_remembered() {
        let source = [0u8, 5, 0, 6, 0, 7, 0, 8];
        let key = ListKey { at: 0, short: true, restart: None, base: 10, primitive: 8, runs: vec![(2, 4)] };
        let mut out = Vec::new();
        let list = read(&key, &source, 2, &mut out).expect("a list");
        assert_eq!((list.least, list.most, list.count), (15, 18, 6));
        assert_eq!(out, [0, 1, 2, 0, 2, 3]);
        let mut l = Lists::new(100);
        assert_eq!(l.find(&key, &source), None);
        assert_eq!(l.keep(key.clone(), &source, list), Ok(Some(0)));
        assert_eq!(l.find(&key, &source), Some(list));
        assert_eq!(l.find(&key, &[0; 8]), None);
        assert_eq!(l.keep(key.clone(), &[0; 8], list), Ok(Some(6)));
        assert_eq!(l.keep(key, &[1; 8], list), Ok(None));
    }
}
