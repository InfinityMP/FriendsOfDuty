//! Pictures the game draws into, and the chip's copies between places in memory.

use crate::context;
use fod_runtime::gcm::State;
use fod_runtime::guest;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use wgpu::{TextureComponentSwizzle, TextureFormat, TextureUsages};

pub const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
pub const DEPTH: TextureFormat = TextureFormat::Depth24PlusStencil8;

static SCALE: AtomicU32 = AtomicU32::new(0x3F80_0000);

/// How much finer than the console we draw. Set once, before anything is drawn.
pub fn set_scale(v: f32) {
    SCALE.store(v.to_bits(), Relaxed);
}

pub fn scale() -> f32 {
    f32::from_bits(SCALE.load(Relaxed))
}

/// A place on the console's picture, on ours.
pub fn scaled(n: u32) -> u32 {
    (n as f32 * scale()).round() as u32
}

pub fn plain(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    format: TextureFormat,
    more: TextureUsages,
) -> wgpu::Texture {
    make(device, [width, height], 1, format, more)
}

fn make(d: &wgpu::Device, size: [u32; 2], samples: u32, format: TextureFormat, more: TextureUsages) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: TextureUsages::RENDER_ATTACHMENT | more,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

pub struct Target {
    /// On the console.
    pub size: [u32; 2],
    pub samples: u32,
    pub pitch: u32,
    /// How many points in memory one point of the picture takes, across and down.
    pub spread: (u32, u32),
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    /// With one sample for each point, for reading; none if it has only one anyway.
    pub resolved: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// Drawn to since it was last made ready to be read.
    pub stale: bool,
    /// What the next pass begins with.
    pub clear: Option<wgpu::Color>,
    id: u64,
    views: Vec<(TextureComponentSwizzle, u64, wgpu::TextureView)>,
}

impl Target {
    pub fn new(d: &wgpu::Device, id: u64, size: [u32; 2], samples: u32, pitch: u32, spread: (u32, u32)) -> Self {
        let host = size.map(scaled);
        let texture = make(d, host, samples, COLOR, TextureUsages::TEXTURE_BINDING);
        let resolved = (samples > 1).then(|| {
            let t = make(d, host, 1, COLOR, TextureUsages::TEXTURE_BINDING);
            let v = t.create_view(&Default::default());
            (t, v)
        });
        Self {
            size,
            samples,
            pitch: pitch.max(4),
            spread,
            view: texture.create_view(&Default::default()),
            texture,
            resolved,
            stale: false,
            clear: Some(wgpu::Color::BLACK),
            id,
            views: Vec::new(),
        }
    }

    pub fn is(&self, width: u32, height: u32, samples: u32) -> bool {
        self.size == [width, height] && self.samples == samples
    }

    pub fn host(&self) -> [u32; 2] {
        self.size.map(scaled)
    }

    /// How much of the game's memory it stands for.
    pub fn bytes(&self) -> u32 {
        self.pitch * self.size[1] * self.spread.1
    }

    /// A view to read it through, and its own number; `id` is for a new one.
    pub fn read(&mut self, swizzle: TextureComponentSwizzle, id: u64) -> (u64, wgpu::TextureView) {
        if let Some(v) = self.views.iter().find(|v| v.0 == swizzle) {
            return (v.1, v.2.clone());
        }
        let from = self.resolved.as_ref().map_or(&self.texture, |r| &r.0);
        let view = from.create_view(&wgpu::TextureViewDescriptor {
            swizzle,
            usage: Some(TextureUsages::TEXTURE_BINDING),
            ..Default::default()
        });
        self.views.push((swizzle, id.max(self.id), view.clone()));
        (id, view)
    }
}

pub struct Depth {
    size: [u32; 2],
    samples: u32,
    pub view: wgpu::TextureView,
    pub clear: Option<f32>,
    pub clear_stencil: Option<u32>,
}

impl Depth {
    pub fn new(d: &wgpu::Device, size: [u32; 2], samples: u32) -> Self {
        let t = make(d, size.map(scaled), samples, DEPTH, TextureUsages::empty());
        let view = t.create_view(&Default::default());
        Self { size, samples, view, clear: Some(1.0), clear_stencil: Some(0) }
    }

    pub fn is(&self, width: u32, height: u32, samples: u32) -> bool {
        self.size == [width, height] && self.samples == samples
    }
}

/// A rectangle the chip's 2D side copies.
#[derive(Debug)]
pub struct Copy {
    pub from: u32,
    pub from_pitch: u32,
    /// Where in the source the first point begins, and how far it goes for each point of the result.
    pub start: [f32; 2],
    pub step: [f32; 2],
    pub to: u32,
    pub to_pitch: u32,
    /// The size as logarithms if the result is in the chip's own order.
    pub order: Option<(u32, u32)>,
    pub place: [u32; 2],
    pub width: u32,
    pub height: u32,
    /// Of one point.
    pub bytes: u32,
}

impl Copy {
    pub fn of(s: &State) -> Option<Self> {
        let point = |r: u32| [s.get(r) & 0xFFFF, s.get(r) >> 16];
        let (cut_at, cut, at, size) = (point(0xC308), point(0xC30C), point(0xC310), point(0xC314));
        let bytes = match s.get(0xC300) {
            3 | 4 => 4,
            8 => 1,
            _ => 2,
        };
        let step = [s.get(0xC318), s.get(0xC31C)].map(|v| v as i32 as f32 / 1_048_576.0);
        let start = [s.get(0xC40C) & 0xFFFF, s.get(0xC40C) >> 16].map(|v| v as f32 / 16.0);
        // The result is cut to a window of its own.
        let first = [0, 1].map(|n| at[n].max(cut_at[n]));
        let last = [0, 1].map(|n| (at[n] + size[n]).min(cut_at[n] + cut[n]));
        let skipped = [0, 1].map(|n| (first[n] - at[n]) as f32);
        let from = context(s.get(0xC184), s.get(0xC408))?;
        let ordered = s.get(0xC198) == 0x313371C3;
        let (to, to_pitch, order) = if ordered {
            (context(s.get(0x6188), s.get(0x630C))?, s.get(0x6304) >> 16, None)
        } else {
            let f = s.get(0x8300);
            (context(s.get(0x8184), s.get(0x8304))?, 0, Some((f >> 16 & 0xFF, f >> 24)))
        };
        let c = Self {
            from,
            from_pitch: s.get(0xC404) & 0xFFFF,
            // The register names the middle of the first point.
            start: [0, 1].map(|n| (start[n] - step[n] * 0.5).max(0.0) + skipped[n] * step[n]),
            step,
            to: if order.is_none() { to + first[1] * to_pitch + first[0] * bytes } else { to },
            to_pitch,
            order,
            place: first,
            width: last[0].saturating_sub(first[0]),
            height: last[1].saturating_sub(first[1]),
            bytes,
        };
        Some(c)
    }

    /// Copies from the game's memory to the game's memory, and gives the part that changed.
    pub fn in_memory(&self) -> (u32, u32) {
        let (n, line) = (self.bytes as usize, (self.width * self.bytes) as usize);
        let row = |y: u32| self.from + ((self.start[1] + y as f32 * self.step[1]) as u32) * self.from_pitch;
        let point = |x: u32| ((self.start[0] + x as f32 * self.step[0]) as u32 * self.bytes) as usize;
        let straight = self.step[0] == 1.0;
        if let Some((w, h)) = self.order {
            let order = crate::texture::Order::new(1 << w, 1 << h, 1);
            for y in 0..self.height {
                for x in 0..self.width {
                    let at = order.place((self.place[0] + x) as usize, (self.place[1] + y) as usize, 0) as u32;
                    let to = guest::bytes(self.to + at * self.bytes, n);
                    to.copy_from_slice(guest::bytes(row(y) + point(x) as u32, n));
                }
            }
            return (self.to, self.to + (self.bytes << (w + h)));
        }
        for y in 0..self.height {
            let (from, to) = (row(y), guest::bytes(self.to + y * self.to_pitch, line));
            if straight {
                // The two may overlap.
                let from = guest::bytes(from + point(0) as u32, line).as_ptr();
                // SAFETY: both are `line` bytes of the game's memory.
                unsafe { std::ptr::copy(from, to.as_mut_ptr(), line) };
            } else {
                for (x, to) in to.chunks_exact_mut(n).enumerate() {
                    to.copy_from_slice(guest::bytes(from + point(x as u32) as u32, n));
                }
            }
        }
        (self.to, self.to + self.height.saturating_sub(1) * self.to_pitch + line as u32)
    }
}
