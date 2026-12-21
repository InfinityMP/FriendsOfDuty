//! How evenly the pictures come, and what each of them cost.

use crate::kernel::lock;
use std::collections::VecDeque;
use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What drawing one picture took, as the renderer counts it.
#[derive(Clone, Default)]
pub struct Costs {
    pub draws: u32,
    pub programs: (u32, Duration),
    pub textures: (u32, Duration),
    pub read: usize,
    /// Waiting for a place in the window.
    pub window: Duration,
    /// Of drawings: numbers, vertices, programs, textures, the rest; and of handing over.
    pub parts: [Duration; 6],
    pub bytes: usize,
    pub submits: u32,
    /// How long the graphics card worked on a picture, in milliseconds, if that is measured.
    pub card: Option<f32>,
}

impl Costs {
    pub fn part(&mut self, n: usize, clock: &mut Instant) {
        let now = Instant::now();
        self.parts[n] += now - std::mem::replace(clock, now);
    }
}

impl fmt::Display for Costs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} draws, {} programs {:.1?}, {} textures {:.1?} of {} KiB looked at, window {:.1?}, parts {:.1?}, {} KiB in {} goes",
            self.draws,
            self.programs.0,
            self.programs.1,
            self.textures.0,
            self.textures.1,
            self.read / 1024,
            self.window,
            self.parts,
            self.bytes / 1024,
            self.submits
        )
    }
}

/// One picture that was shown. Times are in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub at: Instant,
    /// Since the one before.
    pub apart: f32,
    /// How long the game's own turn for it was.
    pub game: f32,
    /// How long the thread that draws worked.
    pub drawing: f32,
    /// How many times one was due, and this was not ready.
    pub missed: u32,
    pub draws: u32,
    pub programs: u32,
    pub textures: u32,
    pub card: Option<f32>,
}

/// As many as are counted for the slowest ones, and a minute of late ones.
const KEPT: usize = 1000;
static LAST: Mutex<VecDeque<Shown>> = Mutex::new(VecDeque::new());
static LATE: Mutex<VecDeque<Instant>> = Mutex::new(VecDeque::new());
/// Of the whole run: time between pictures, and work.
static ALL: Mutex<Vec<(f32, f32)>> = Mutex::new(Vec::new());
/// How often the mouse has told of a movement.
static MOUSE: AtomicU32 = AtomicU32::new(0);

/// While a map loads nobody plays, and its pictures tell nothing of how well the game runs.
pub(crate) fn add(loads: bool, s: Shown) {
    lock(&ALL).push((s.apart, s.drawing));
    if loads {
        lock(&LAST).clear();
        lock(&LATE).clear();
        return;
    }
    if s.missed > 0 {
        let mut late = lock(&LATE);
        while late.front().is_some_and(|l| s.at - *l > Duration::from_secs(60)) {
            late.pop_front();
        }
        late.push_back(s.at);
    }
    let mut last = lock(&LAST);
    if last.len() == KEPT {
        last.pop_front();
    }
    last.push_back(s);
}

pub(crate) fn moved() {
    MOUSE.fetch_add(1, Relaxed);
}

/// What the last half second was like, and more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// Pictures a second.
    pub rate: f32,
    /// The same for the slowest hundredth and thousandth of the last thousand pictures.
    pub low: Option<(f32, f32)>,
    pub apart: f32,
    pub longest: f32,
    /// Pictures in the last minute that were not ready when they were due.
    pub late: u32,
    pub game: f32,
    pub drawing: f32,
    pub card: Option<f32>,
    pub draws: u32,
    /// Made in the last half second.
    pub programs: u32,
    pub textures: u32,
    /// How often a second the mouse tells of its movements.
    pub mouse: u32,
}

/// The time between the last pictures, the newest last.
pub fn recent(most: usize) -> Vec<f32> {
    let last = lock(&LAST);
    last.iter().skip(last.len().saturating_sub(most)).map(|s| s.apart).collect()
}

/// Counts anew at each call, which should come every half second.
pub fn facts(since: Duration) -> Facts {
    let now = Instant::now();
    let mut f = of(&lock(&LAST).iter().copied().collect::<Vec<_>>(), now, since);
    f.late = lock(&LATE).iter().filter(|l| now - **l < Duration::from_secs(60)).count() as u32;
    f.mouse = (MOUSE.swap(0, Relaxed) as f32 / since.as_secs_f32()).round() as u32;
    f
}

fn of(last: &[Shown], now: Instant, since: Duration) -> Facts {
    let from = last.partition_point(|s| now.saturating_duration_since(s.at) > since);
    let new = &last[from..];
    if new.is_empty() {
        return Facts::default();
    }
    let mean = |f: fn(&Shown) -> f32| new.iter().map(f).sum::<f32>() / new.len() as f32;
    let sum = |f: fn(&Shown) -> u32| new.iter().map(f).sum::<u32>();
    let apart = mean(|s| s.apart);
    let cards: Vec<_> = new.iter().filter_map(|s| s.card).collect();
    Facts {
        rate: 1000.0 / apart.max(0.01),
        low: (last.len() >= 100).then(|| {
            let mut all: Vec<_> = last.iter().map(|s| s.apart).collect();
            all.sort_by(|a, b| b.total_cmp(a));
            // The rate of the slowest ones together.
            let slowest = |part: usize| {
                let n = (all.len() / part).max(1);
                1000.0 * n as f32 / all[..n].iter().sum::<f32>()
            };
            (slowest(100), slowest(1000))
        }),
        apart,
        longest: new.iter().map(|s| s.apart).fold(0.0, f32::max),
        game: mean(|s| s.game),
        drawing: mean(|s| s.drawing),
        card: (!cards.is_empty()).then(|| cards.iter().sum::<f32>() / cards.len() as f32),
        draws: sum(|s| s.draws) / new.len() as u32,
        programs: sum(|s| s.programs),
        textures: sum(|s| s.textures),
        ..Facts::default()
    }
}

/// How evenly the pictures of the whole run came, for reports.
pub fn whole() -> String {
    let times = lock(&ALL);
    let list = |f: fn(&(f32, f32)) -> f32| {
        let mut v: Vec<f32> = times.iter().map(f).collect();
        v.sort_by(f32::total_cmp);
        let at = |part: f32| v.get(((v.len() - 1) as f32 * part) as usize).copied().unwrap_or_default();
        if v.is_empty() {
            return String::from("none");
        }
        format!(
            "half under {:.1}, 99% under {:.1}, 99.9% under {:.1}, longest {:.1}",
            at(0.5),
            at(0.99),
            at(0.999),
            at(1.0)
        )
    };
    // In thirds of a picture of 60 a second, which tells screens of 120 from those of 60 and what lies between.
    let mut steps = std::collections::BTreeMap::new();
    for t in times.iter().rev().take(KEPT) {
        *steps.entry((t.0 / (1000.0 / 180.0)).round() as u32).or_insert(0u32) += 1;
    }
    let steps: Vec<_> = steps.iter().map(|(k, n)| format!("{:.1} ms: {n}", *k as f32 * 1000.0 / 180.0)).collect();
    let (apart, work) = (list(|t| t.0), list(|t| t.1));
    format!("{} pictures, ms apart: {apart}; work: {work}; the last {KEPT}: {}", times.len(), steps.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_pictures_are_seen() {
        let start = Instant::now();
        let mut at = start;
        let last: Vec<_> = (0..1000)
            .map(|n| {
                let apart = if n % 100 == 50 { 40.0 } else { 8.0 };
                at += Duration::from_secs_f32(apart / 1000.0);
                Shown {
                    at,
                    apart,
                    game: 2.0,
                    drawing: 3.0,
                    missed: 0,
                    draws: 100,
                    programs: 0,
                    textures: 1,
                    card: None,
                }
            })
            .collect();
        let f = of(&last, at, Duration::from_millis(500));
        assert!((1000.0 / f.apart - f.rate).abs() < 0.1 && f.longest == 40.0, "{f:?}");
        let (hundredth, thousandth) = f.low.expect("enough pictures");
        assert!((hundredth - 25.0).abs() < 0.1 && (thousandth - 25.0).abs() < 0.1, "{f:?}");
        assert_eq!((f.game, f.drawing, f.draws, f.card), (2.0, 3.0, 100, None));
        assert!((50..70).contains(&f.textures), "one for each picture of half a second: {f:?}");
        assert_eq!(of(&last[..20], at, Duration::ZERO).low, None);
        assert_eq!(of(&[], start, Duration::from_secs(1)), Facts::default());
    }
}
