//! When the screen begins its next picture. Ours are shown in step with that: with a clock of our own, however good,
//! some would stay on the screen for longer than the others, which the eye sees as a stutter.

use crate::kernel::lock;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// The system's name for the screen the window is on, and how often that has changed.
static NAME: Mutex<(Option<String>, u32)> = Mutex::new((None, 0));
/// Its pictures in a thousand seconds, or 0 while we do not follow it.
static REFRESH: AtomicU32 = AtomicU32::new(0);

/// For how many of the screen's pictures the one of ours that is due now stays. It is handed over as often: what the
/// system gets once it shows a little early or late, as it takes what it finds at a time we cannot know.
static STAYS: AtomicU32 = AtomicU32::new(1);

/// How far into the screen's picture we show ours.
const INTO: f64 = 0.25;

/// Says which screen the window is on.
pub fn set(name: Option<String>) {
    let mut n = lock(&NAME);
    if n.0 != name {
        *n = (name, n.1 + 1);
    }
}

/// How many pictures a second the screen shows, if we follow it.
pub fn refresh() -> Option<f32> {
    match REFRESH.load(Relaxed) {
        0 => None,
        r => Some(r as f32 / 1000.0),
    }
}

pub fn stays() -> u32 {
    STAYS.load(Relaxed)
}

/// How much of a picture of ours is due with each of the screen's.
fn share(refresh: f64, rate: f64) -> f64 {
    let each = refresh / rate;
    let near = each.round().max(1.0);
    // Close to a whole number it is made one, as 59.94 on a screen of 120: every picture stays equally long.
    if each < 1.0 || (each - near).abs() < near * 0.08 { 1.0 / near } else { 1.0 / each }
}

#[derive(Default)]
pub(crate) struct Follower {
    screen: Option<system::Screen>,
    /// Which change of the name `screen` is from.
    of: u32,
    /// Not before this is it tried again.
    again: Option<Instant>,
    last: Option<Instant>,
    /// The time between the last pictures of the screen's.
    apart: VecDeque<f64>,
    owed: f64,
}

impl Follower {
    /// Waits until a picture of ours is due, `rate` of them a second at most. False at once if the screen does not say.
    pub fn next(&mut self, rate: u32) -> bool {
        loop {
            if !self.open() {
                REFRESH.store(0, Relaxed);
                STAYS.store(1, Relaxed);
                return false;
            }
            let from = Instant::now();
            let came = self.screen.as_ref().is_some_and(system::Screen::wait);
            let now = Instant::now();
            // A screen that is off may not wait at all.
            if !came
                || (self.last.is_some_and(|l| now - l < Duration::from_millis(1))
                    && now - from < Duration::from_micros(50))
            {
                self.screen = None;
                self.again = Some(now + Duration::from_secs(1));
                continue;
            }
            let passed = self.passed(now);
            let refresh = 1.0 / self.usual();
            REFRESH.store((refresh * 1000.0).round() as u32, Relaxed);
            if self.due(refresh, rate.into(), passed) {
                STAYS.store(self.next_in(refresh, rate.into()), Relaxed);
                if self.apart.len() < 9 {
                    // Not known yet how long the screen's pictures are, and to wait for too long would miss the next.
                    return true;
                }
                std::thread::sleep(Duration::from_secs_f64(self.usual() * INTO).saturating_sub(now.elapsed()));
                return true;
            }
        }
    }

    fn open(&mut self) -> bool {
        let (name, of) = lock(&NAME).clone();
        if self.screen.is_some() && of == self.of {
            return true;
        }
        if of == self.of && self.again.is_some_and(|a| Instant::now() < a) {
            return false;
        }
        *self = Self { of, again: Some(Instant::now() + Duration::from_secs(1)), ..Self::default() };
        self.screen = name.and_then(|n| system::Screen::open(&n));
        self.screen.is_some()
    }

    /// The usual time between two pictures of the screen's, in seconds.
    fn usual(&self) -> f64 {
        let mut all: Vec<_> = self.apart.iter().copied().collect();
        all.sort_by(f64::total_cmp);
        all.get(all.len() / 2).copied().unwrap_or(1.0 / 60.0)
    }

    /// How many pictures of the screen's have begun since we last looked.
    fn passed(&mut self, now: Instant) -> u32 {
        let since = self.last.replace(now).map(|l| (now - l).as_secs_f64());
        let Some(since) = since.filter(|s| *s < 0.2) else { return 1 };
        if self.apart.len() == 63 {
            self.apart.pop_front();
        }
        self.apart.push_back(since);
        (since / self.usual()).round().max(1.0) as u32
    }

    fn due(&mut self, refresh: f64, rate: f64, passed: u32) -> bool {
        self.owed += share(refresh, rate) * f64::from(passed);
        let whole = (self.owed + 1e-6).floor();
        self.owed = (self.owed - whole).max(0.0);
        whole > 0.0
    }

    /// With how many more of the screen's pictures the next of ours is due.
    fn next_in(&self, refresh: f64, rate: f64) -> u32 {
        ((1.0 - 1e-6 - self.owed) / share(refresh, rate)).ceil().clamp(1.0, 8.0) as u32
    }
}

#[cfg(windows)]
mod system {
    use windows_sys::Wdk::Graphics::Direct3D::{
        D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME, D3DKMT_WAITFORVERTICALBLANKEVENT,
        D3DKMTCloseAdapter, D3DKMTOpenAdapterFromGdiDisplayName, D3DKMTWaitForVerticalBlankEvent,
    };

    pub struct Screen(D3DKMT_WAITFORVERTICALBLANKEVENT);

    impl Screen {
        pub fn open(name: &str) -> Option<Self> {
            // SAFETY: a record of plain numbers, where 0 is a value of each.
            let mut o: D3DKMT_OPENADAPTERFROMGDIDISPLAYNAME = unsafe { std::mem::zeroed() };
            let name: Vec<u16> = name.encode_utf16().collect();
            o.DeviceName.get_mut(..name.len())?.copy_from_slice(&name);
            // SAFETY: a whole record, whose name ends with 0 or fills it.
            let done = unsafe { D3DKMTOpenAdapterFromGdiDisplayName(&mut o) };
            (done == 0).then_some(Self(D3DKMT_WAITFORVERTICALBLANKEVENT {
                hAdapter: o.hAdapter,
                hDevice: 0,
                VidPnSourceId: o.VidPnSourceId,
            }))
        }

        /// Returns when the screen begins a picture, or false.
        pub fn wait(&self) -> bool {
            // SAFETY: the adapter is open as long as we are.
            unsafe { D3DKMTWaitForVerticalBlankEvent(&self.0) == 0 }
        }
    }

    impl Drop for Screen {
        fn drop(&mut self) {
            // SAFETY: opened by us, and closed once.
            unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.0.hAdapter }) };
        }
    }
}

/// Elsewhere we do not know how to ask yet, and our own clock is used.
#[cfg(not(windows))]
mod system {
    pub struct Screen;

    impl Screen {
        pub fn open(_: &str) -> Option<Self> {
            None
        }
        pub fn wait(&self) -> bool {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many of the screen's pictures each of ours stays.
    fn stays(refresh: f64, rate: f64) -> Vec<u32> {
        let mut f = Follower::default();
        let (mut out, mut n, mut said) = (Vec::new(), 0, None);
        for _ in 0..600 {
            n += 1;
            if f.due(refresh, rate, 1) {
                assert_eq!(said.unwrap_or(n), n, "known when the one before began");
                said = Some(f.next_in(refresh, rate));
                out.push(std::mem::take(&mut n));
            }
        }
        out[1..].to_vec()
    }

    #[test]
    fn pictures_stay_equally_long() {
        for (refresh, rate, each) in [
            (120.0, 120.0, 1),
            (119.88, 60.0, 2),
            (120.0, 60.0, 2),
            (120.0, 30.0, 4),
            (59.94, 60.0, 1),
            (60.0, 120.0, 1),
            (59.94, 30.0, 2),
            (240.0, 60.0, 4),
            (165.0, 30.0, 0),
        ] {
            let s = stays(refresh, rate);
            if each == 0 {
                // It does not divide: five and six in turn.
                assert!(s.iter().all(|n| (5..=6).contains(n)), "{refresh} {rate}: {s:?}");
            } else {
                assert!(s.iter().all(|n| *n == each), "{refresh} {rate}: {s:?}");
            }
        }
        let s = stays(144.0, 60.0);
        assert!(s.iter().all(|n| (2..=3).contains(n)) && (248..=251).contains(&s.len()), "{s:?}");
    }

    #[test]
    fn what_was_missed_is_not_made_up_for() {
        let mut f = Follower::default();
        assert!(f.due(120.0, 120.0, 5));
        assert!(f.due(120.0, 120.0, 1));
        assert!(!f.due(120.0, 60.0, 1));
        assert!(f.due(120.0, 60.0, 1));
        assert!(!f.due(120.0, 60.0, 1), "one at a time");
    }
}
