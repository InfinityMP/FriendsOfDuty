//! How well the game runs, for the corner of the window: how long the graphics card works, and all figures as text.

use fod_overlay::figures::{Facts, Figures, Line, TIMES};
use fod_runtime::{load, pace, screen};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering::Acquire, Ordering::Release};
use std::time::{Duration, Instant};

/// Pictures that may be measured at once: the card is behind us.
const PLACES: usize = 4;
/// Where an answer may begin in a buffer.
const APART: u64 = 256;
const FREE: u8 = 0;
const ASKED: u8 = 1;
const THERE: u8 = 2;

/// Lets the graphics card write down when it begins and ends a picture.
pub struct Clock {
    set: wgpu::QuerySet,
    answers: wgpu::Buffer,
    places: [(wgpu::Buffer, Arc<AtomicU8>); PLACES],
    /// Milliseconds for each of its ticks.
    tick: f32,
    now: usize,
    began: bool,
}

impl Clock {
    pub const NEEDS: wgpu::Features =
        wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("times"),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("times"),
                ty: wgpu::QueryType::Timestamp,
                count: 2 * PLACES as u32,
            }),
            answers: buffer(APART * PLACES as u64, wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            places: std::array::from_fn(|_| {
                (buffer(16, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST), Arc::default())
            }),
            tick: queue.get_timestamp_period() / 1e6,
            now: 0,
            began: false,
        }
    }

    /// The first commands of a picture come next. A picture that finds no free place is not measured.
    pub fn begin(&mut self, e: &mut wgpu::CommandEncoder) {
        if !self.began && self.places[self.now].1.load(Acquire) == FREE {
            e.write_timestamp(&self.set, 2 * self.now as u32);
            self.began = true;
        }
    }

    /// The last ones were given.
    pub fn end(&mut self, e: &mut wgpu::CommandEncoder) {
        if self.began {
            let (first, at) = (2 * self.now as u32, self.now as u64 * APART);
            e.write_timestamp(&self.set, first + 1);
            e.resolve_query_set(&self.set, first..first + 2, &self.answers, at);
            e.copy_buffer_to_buffer(&self.answers, at, &self.places[self.now].0, 0, 16);
        }
    }

    /// They are on their way to the card.
    pub fn given(&mut self) {
        if std::mem::take(&mut self.began) {
            let (buffer, state) = &self.places[self.now];
            state.store(ASKED, Release);
            let state = state.clone();
            buffer.slice(..).map_async(wgpu::MapMode::Read, move |done| {
                state.store(if done.is_ok() { THERE } else { FREE }, Release);
            });
            self.now = (self.now + 1) % PLACES;
        }
    }

    /// How long it took for a picture before this one, once that is known.
    pub fn answer(&mut self, device: &wgpu::Device) -> Option<f32> {
        let _ = device.poll(wgpu::PollType::Poll);
        let mut last = None;
        for (buffer, state) in &self.places {
            if state.load(Acquire) != THERE {
                continue;
            }
            if let Ok(bytes) = buffer.slice(..).get_mapped_range() {
                let at = |n: usize| u64::from_le_bytes(std::array::from_fn(|k| bytes[n * 8 + k]));
                last = Some(at(1).saturating_sub(at(0)) as f32 * self.tick);
            }
            buffer.unmap();
            state.store(FREE, Release);
        }
        last
    }
}

/// How often the numbers change: any faster and nobody could read them.
const EVERY: Duration = Duration::from_millis(500);

/// What the numbers are made of, besides what `pace` and `load` know.
pub struct About {
    pub window: [u32; 2],
    pub drawn: [u32; 2],
    pub smooth: bool,
}

pub struct Known {
    last: Instant,
    names: Vec<String>,
}

impl Known {
    pub fn new(card: &str) -> Self {
        let names = [card.to_string(), processor()].into_iter().filter(|n| !n.is_empty()).collect();
        Self { last: Instant::now(), names }
    }

    /// Brings `facts` up to date.
    pub fn follow(&mut self, facts: &mut Facts, which: Figures, about: &About) {
        if which == Figures::Off {
            return;
        }
        let since = self.last.elapsed();
        if since >= EVERY {
            self.last = Instant::now();
            let f = pace::facts(since.min(Duration::from_secs(2)));
            let refresh = screen::refresh();
            facts.due = refresh.map_or(1000.0 / 60.0, |r| 1000.0 * screen::stays() as f32 / r);
            (facts.rate, facts.low, facts.apart, facts.longest, facts.late) =
                (f.rate, f.low, f.apart, f.longest, f.late);
            if which == Figures::All {
                facts.groups = groups(&f, &load::now(), refresh, about);
                facts.names.clone_from(&self.names);
            }
        }
        if which == Figures::All {
            facts.times = pace::recent(TIMES);
        }
    }
}

fn groups(f: &pace::Facts, l: &load::Load, refresh: Option<f32>, about: &About) -> Vec<Vec<Line>> {
    let say = |v: Option<f32>, how: fn(f32) -> String| v.map_or_else(|| "-".to_string(), how);
    let part = |v| say(v, |v| format!("{v:.0} %"));
    let size = |v| say(v, |v| format!("{:.1} GB", v / 1024.0));
    let of = |v| say(v, |v| format!("OF {:.1}", v / 1024.0));
    let time = |v: f32| format!("{v:.1} MS");
    let points = |[w, h]: [u32; 2]| format!("{w} X {h}");
    let heat = say(l.card_heat, |v| format!("{v:.0} C"));
    let power = say(l.card_power, |v| format!("{v:.0} W"));
    let clock = say(l.card_clock, |v| format!("{v:.0} MHZ"));
    let ours = say(l.processor_ours, |v| format!("GAME {v:.0} %"));
    let ours_too = say(l.memory_ours, |v| format!("GAME {:.1}", v / 1024.0));
    let drawn = points(about.drawn) + if about.smooth { ", 4X" } else { "" };
    vec![
        vec![
            Line::new("GPU", [part(l.card), heat, power]),
            Line::new("VRAM", [size(l.card_memory), of(l.card_memory_all), clock]),
            Line::new("CPU", [part(l.processor), String::new(), ours]),
            Line::new("RAM", [size(l.memory), of(l.memory_all), ours_too]),
        ],
        vec![
            Line::new("GAME LOGIC", [time(f.game)]),
            Line::new("DRAWING, CPU", [time(f.drawing)]),
            Line::new("DRAWING, GPU", [f.card.map_or_else(|| "-".to_string(), time)]),
            Line::new("DRAWINGS", [f.draws.to_string()]),
            Line::new("NEW SHADERS, TEXTURES", [f.programs.to_string(), f.textures.to_string()]),
            Line::new("MOUSE", [format!("{} / S", f.mouse)]),
        ],
        vec![
            match refresh {
                Some(r) => Line::new("SCREEN", [format!("{r:.0} HZ"), format!("{} EACH", screen::stays())]),
                None => Line::new("SCREEN", ["NOT FOLLOWED".to_string()]),
            },
            Line::new("WINDOW", [points(about.window)]),
            Line::new("DRAWN AT", [drawn]),
        ],
    ]
}

/// The processor's own name.
fn processor() -> String {
    use std::arch::x86_64::__cpuid;
    if __cpuid(0x8000_0000).eax < 0x8000_0004 {
        return String::new();
    }
    let bytes: Vec<u8> = (0x8000_0002..=0x8000_0004u32)
        .map(__cpuid)
        .flat_map(|r| [r.eax, r.ebx, r.ecx, r.edx])
        .flat_map(u32::to_le_bytes)
        .take_while(|b| *b != 0)
        .collect();
    String::from_utf8_lossy(&bytes).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fod_overlay::letters;

    #[test]
    fn everything_can_be_written() {
        let l = load::Load { card: Some(45.0), card_memory: Some(1200.0), ..Default::default() };
        let about = About { window: [2560, 1600], drawn: [1920, 1080], smooth: true };
        for refresh in [None, Some(119.98)] {
            for line in groups(&pace::Facts::default(), &l, refresh, &about).iter().flatten() {
                assert!(line.values.len() <= 3 && letters::knows(line.name), "{line:?}");
                assert!(line.values.iter().all(|v| letters::knows(v)), "{line:?}");
            }
        }
        assert!(!processor().is_empty());
    }
}
