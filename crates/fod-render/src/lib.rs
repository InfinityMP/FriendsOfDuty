//! Draws what the console's graphics chip was told to draw, with WGPU on Vulkan.
//!
//! Everything here runs on the chip's thread. What the game drew into its own memory stays on the graphics card: each
//! place in the game's memory that was drawn to has a texture of ours, found again by its address when the game
//! copies it, reads it as a texture or shows it.

mod figures;
mod over;
pub mod pipeline;
mod resident;
pub mod shader;
pub mod target;
pub mod texture;

use figures::{About, Clock, Known};
use fod_overlay::buttons::Button;
use fod_overlay::figures::Figures;
use fod_overlay::{Overlay, Picture};
use fod_runtime::gcm::{Buffer, Draw, LOCAL, LOCAL_SIZE, Renderer, State, address};
use fod_runtime::pace::Costs;
use fod_runtime::{game, guest, report, watch};
use over::{Over, Shown};
use pipeline::{Key, Pipelines};
use resident::{List, ListKey, Lists, Vertices};
use shader::Shape;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use target::{Depth, Target};
use texture::{Sampler, Texture};
pub use wgpu;

/// How much one submission may bring along.
const UNIFORMS: u64 = 16 << 20;
/// Vertices that pass; after them comes the mirror of the console's graphics memory.
const VERTICES: u64 = 64 << 20;
const INDICES: u64 = 16 << 20;
const INDICES_STAYING: u64 = 32 << 20;
/// The largest things a drawing binds from a given place on.
const CONSTANTS: u64 = 512 * 16;

/// What the shaders know as `Draw`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable, Default)]
struct Uniforms {
    scale: [f32; 4],
    offset: [f32; 4],
    misc: [f32; 4],
    arrays: [[u32; 4]; 16],
    inputs: [[f32; 4]; 16],
    textures: [[f32; 4]; 16],
}

struct Loaded {
    id: u64,
    view: wgpu::TextureView,
    /// Of the contents in memory, and when they were last looked at.
    hash: u64,
    seen: u64,
    size: u32,
    used: u64,
    /// The button it is a picture of. Ours is shown instead.
    button: Option<Button>,
    /// Since when its memory is watched for writes (`watch::watch`): until one comes, it need not be read again.
    watched: Option<u64>,
    /// How many times in a row its contents were found changed.
    changes: u8,
}

/// A texture found changed this many times in a row is read each time, and not watched: every look would cost a stop.
const BUSY: u8 = 3;

/// A window's size, given by its owner and read at every picture: width in the high half, height in the low one.
pub type Size = Arc<AtomicU64>;

/// Pictures to write to files, for developers.
pub struct Shots {
    pub folder: PathBuf,
    /// One in so many.
    pub every: u64,
}

/// The shapes a shader wants, and the texture and sampler for each.
type Bound = ([Shape; 16], Vec<(u64, Sampler)>);

/// The player wants a picture of what is on the screen.
static WANTED: AtomicBool = AtomicBool::new(false);

/// Writes the next picture to the folder `pictures` of the player's.
pub fn take_picture() {
    WANTED.store(true, Relaxed);
}

pub struct Screen {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    size: Size,
    shots: Option<Shots>,
    pictures: PathBuf,
    frame: u64,

    encoder: Option<wgpu::CommandEncoder>,
    pass: Option<wgpu::RenderPass<'static>>,
    /// The colour and depth the pass draws to.
    pass_of: (u32, Option<u32>),

    uniforms: Vec<u8>,
    vertices: Vec<u8>,
    indices: Vec<u32>,
    buffers: [wgpu::Buffer; 3],
    staying: Vertices,
    lists: Lists,
    /// The lists have no room left.
    full: bool,
    base: wgpu::BindGroup,

    pipelines: Pipelines,
    targets: HashMap<u32, Target>,
    depths: HashMap<u32, Depth>,
    textures: HashMap<Texture, Loaded>,
    samplers: HashMap<Sampler, wgpu::Sampler>,
    groups: HashMap<Bound, wgpu::BindGroup>,
    /// Empty ones for units that are off, by shape.
    blanks: HashMap<Shape, (u64, wgpu::TextureView)>,
    next: u64,
    /// Rises whenever textures in memory may have changed.
    change: u64,

    vertex: Arc<pipeline::VertexProgram>,
    constants_at: Option<u32>,
    fragment_constants: (Vec<[f32; 4]>, Option<u32>),
    said: Vec<String>,
    /// The window's next picture, drawn and waiting for its time.
    ready: Option<wgpu::SurfaceTexture>,
    /// When it last got one.
    last: Instant,
    /// The address of the picture it shows.
    shows: u32,
    costs: Costs,
    /// Measures the graphics card, while `figures` shows that.
    clock: Option<Clock>,
    known: Known,
    figures: Figures,

    /// Our options, which say how to draw, and may be open.
    options: Arc<Mutex<Overlay>>,
    over: Over,
    smooth: bool,
    /// How the picture lies in the window.
    fit: Fit,
    shown: Shown,
    /// Our pictures of the buttons in the game's hints, with the numbers of their textures.
    buttons: HashMap<Button, (u64, wgpu::TextureView)>,
}

/// How the picture lies in a window that may have another shape.
#[derive(Clone, Copy, PartialEq)]
struct Fit {
    /// It fills the window.
    fill: bool,
    /// So does what is flat on it.
    wide: bool,
    /// How much of the window's width and height a picture of 16 to 9 takes.
    part: [f32; 2],
}

impl Fit {
    fn of(width: u32, height: u32, fill: bool, wide: bool) -> Self {
        let (w, h) = (width.max(1) as f32, height.max(1) as f32);
        Self { fill, wide, part: [w.min(h * 16.0 / 9.0) / w, h.min(w * 9.0 / 16.0) / h] }
    }

    /// Where the picture lies: left, top, width and height, as parts of the window.
    fn place(&self) -> [f32; 4] {
        let [w, h] = if self.fill { [1.0; 2] } else { self.part };
        [(1.0 - w) / 2.0, (1.0 - h) / 2.0, w, h]
    }

    /// What the shaders are told: 0 for no change, 1 to keep the shape of what is flat, 2 to let it be wide.
    fn kind(&self) -> f32 {
        match (self.fill && self.part != [1.0; 2], self.wide) {
            (false, _) => 0.0,
            (true, false) => 1.0,
            (true, true) => 2.0,
        }
    }
}

/// The address behind a memory context the game's commands name.
fn context(context: u32, offset: u32) -> Option<u32> {
    match context {
        0xFEED_0000 => address(0, offset),
        0xFEED_0001 => address(1, offset),
        _ => None,
    }
}

impl Screen {
    /// `window` is where it shows, `options` how, `user` the folder it may keep things in.
    pub fn new(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: Size,
        options: Arc<Mutex<Overlay>>,
        user: PathBuf,
        shots: Option<Shots>,
    ) -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            flags: if cfg!(debug_assertions) { wgpu::InstanceFlags::empty() } else { wgpu::InstanceFlags::default() },
            memory_budget_thresholds: Default::default(),
            backend_options: Default::default(),
            display: None,
        });
        let surface = instance.create_surface(window).map_err(|e| format!("the window cannot be drawn to: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no graphics card with Vulkan was found: {e}"))?;
        let info = adapter.get_info();
        report::log(&format!("graphics card: {} ({:?}, {})", info.name, info.backend, info.driver_info));
        let needed = wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::TEXTURE_COMPONENT_SWIZZLE;
        let cache = adapter.features() & wgpu::Features::PIPELINE_CACHE;
        let clock = if adapter.features().contains(Clock::NEEDS) { Clock::NEEDS } else { wgpu::Features::empty() };
        // A card that has no room for the mirror gets all vertices with each drawing.
        let most = adapter.limits();
        let all = VERTICES + u64::from(LOCAL_SIZE);
        let mirror = if most.max_storage_buffer_binding_size >= all && most.max_buffer_size >= all {
            LOCAL_SIZE.into()
        } else {
            0
        };
        let mut limits = wgpu::Limits::default();
        limits.max_storage_buffer_binding_size = limits.max_storage_buffer_binding_size.max(VERTICES + mirror);
        limits.max_buffer_size = limits.max_buffer_size.max(VERTICES + mirror);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: needed | cache | clock,
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::Performance,
            ..Default::default()
        }))
        .map_err(|e| format!("{} cannot be used: {e}", info.name))?;
        device.on_uncaptured_error(Arc::new(|e| {
            report::log(&format!("STOPPED: the graphics card's driver: {e}"));
            std::process::exit(6);
        }));

        let able = surface.get_capabilities(&adapter);
        let format = [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm]
            .into_iter()
            .find(|f| able.formats.contains(f))
            .or(able.formats.first().copied())
            .ok_or("the window has no colours")?;
        let (width, height) = unpack(size.load(Relaxed));
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: Default::default(),
            width,
            height,
            // We show pictures in step with the screen, so none waits here; and none may be left out because the graphics
            // card was done with it a little late.
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: able.alpha_modes[0],
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let buffers = [
            buffer("uniforms", UNIFORMS + CONSTANTS, wgpu::BufferUsages::UNIFORM),
            buffer("vertices", VERTICES + mirror, wgpu::BufferUsages::STORAGE),
            buffer("indices", INDICES + INDICES_STAYING, wgpu::BufferUsages::INDEX),
        ];
        let pipelines = Pipelines::new(&device, cache != wgpu::Features::empty(), format, user.clone());
        let part = |n: usize, size: u64| {
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffers[n],
                offset: 0,
                size: wgpu::BufferSize::new(size),
            })
        };
        let base = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipelines.base,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: part(0, CONSTANTS) },
                wgpu::BindGroupEntry { binding: 1, resource: part(0, size_of::<Uniforms>() as u64) },
                wgpu::BindGroupEntry { binding: 2, resource: part(0, 4096) },
                wgpu::BindGroupEntry { binding: 3, resource: part(1, VERTICES + mirror) },
            ],
        });
        let pictures = user.join("pictures");
        if let Err(e) = std::fs::create_dir_all(&pictures) {
            report::log(&format!("{}: {e}", pictures.display()));
        }
        let (scale, smooth, look) = {
            let o = options.lock().unwrap_or_else(PoisonError::into_inner);
            (o.settings.scale(), o.settings.smooth, o.look())
        };
        target::set_scale(scale);
        Ok(Self {
            clock: (!clock.is_empty()).then(|| Clock::new(&device, &queue)),
            known: Known::new(&info.name),
            figures: Figures::Off,
            options,
            over: Over::new(&device),
            smooth,
            fit: Fit::of(width, height, false, false),
            shown: Shown { look, menu: true, size: 64 },
            buttons: HashMap::new(),
            surface,
            config,
            size,
            shots,
            pictures,
            frame: 0,
            encoder: None,
            pass: None,
            pass_of: (0, None),
            uniforms: Vec::new(),
            vertices: Vec::new(),
            indices: Vec::new(),
            buffers,
            staying: Vertices::new(mirror as usize),
            lists: Lists::new((INDICES_STAYING / 4) as u32),
            full: false,
            base,
            pipelines,
            targets: HashMap::new(),
            depths: HashMap::new(),
            textures: HashMap::new(),
            samplers: HashMap::new(),
            groups: HashMap::new(),
            blanks: HashMap::new(),
            next: 1,
            change: 1,
            vertex: Arc::default(),
            constants_at: None,
            fragment_constants: (Vec::new(), None),
            said: Vec::new(),
            ready: None,
            last: Instant::now(),
            shows: 0,
            costs: Costs::default(),
            device,
            queue,
        })
    }

    fn once(&mut self, what: impl Into<String>) {
        let what = what.into();
        if !self.said.contains(&what) {
            report::log(&format!("graphics: {what}"));
            self.said.push(what);
        }
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.encoder.get_or_insert_with(|| {
            let mut e = self.device.create_command_encoder(&Default::default());
            if let Some(c) = self.clock.as_mut().filter(|_| self.figures == Figures::All) {
                c.begin(&mut e);
            }
            e
        })
    }

    /// Hands everything so far to the graphics card.
    fn submit(&mut self) {
        self.pass = None;
        let Some(e) = self.encoder.take() else { return };
        let mut clock = Instant::now();
        self.costs.bytes += self.uniforms.len() + self.vertices.len() + self.indices.len() * 4;
        self.costs.submits += 1;
        self.queue.write_buffer(&self.buffers[0], 0, &self.uniforms);
        self.vertices.resize(self.vertices.len().next_multiple_of(4), 0);
        self.queue.write_buffer(&self.buffers[1], 0, &self.vertices);
        self.queue.write_buffer(&self.buffers[2], 0, bytemuck::cast_slice(&self.indices));
        self.queue.submit([e.finish()]);
        self.costs.part(5, &mut clock);
        self.uniforms.clear();
        self.vertices.clear();
        self.indices.clear();
        self.constants_at = None;
        self.fragment_constants.1 = None;
    }

    /// Puts something in the uniform buffer and gives its place.
    fn uniform(&mut self, bytes: &[u8]) -> u32 {
        let at = self.uniforms.len().next_multiple_of(256);
        self.uniforms.resize(at, 0);
        self.uniforms.extend_from_slice(bytes);
        at as u32
    }

    /// Makes sure the drawings of now have room, whatever they need at most.
    fn room(&mut self, vertices: usize, indices: usize) {
        let full = self.uniforms.len() as u64 + 0x8000 > UNIFORMS
            || (self.vertices.len() + vertices + 64) as u64 > VERTICES
            || ((self.indices.len() + indices) * 4) as u64 > INDICES;
        if full {
            self.submit();
        }
    }

    /// Finds or makes what the registers say is drawn to, and gives its addresses.
    fn surfaces(&mut self, s: &State) -> Option<(u32, Option<u32>)> {
        let format = s.get(0x208);
        let (color, offset, pitch) = match s.get(0x220) {
            1 => (s.get(0x194), s.get(0x210), s.get(0x20C)),
            2 => (s.get(0x18C), s.get(0x218), s.get(0x21C)),
            0 => return None,
            n => {
                self.once(format!("drawing to several pictures at once ({n:#x})"));
                (s.get(0x194), s.get(0x210), s.get(0x20C))
            }
        };
        let (width, height) = (s.get(0x200) >> 16, s.get(0x204) >> 16);
        if width == 0 || height == 0 {
            return None;
        }
        if !matches!(format & 31, 4 | 5 | 8) {
            self.once(format!("a picture of format {}", format & 31));
        }
        let color = context(color, offset)?;
        let spread = match format >> 12 & 15 {
            3 => (2, 1),
            4 | 5 => (2, 2),
            _ => (1, 1),
        };
        let samples = if spread == (1, 1) || !self.smooth { 1 } else { 4 };
        if !self.targets.get(&color).is_some_and(|t| t.is(width, height, samples)) {
            self.pass = None;
            let id = self.id();
            let t = Target::new(&self.device, id, [width, height], samples, pitch, spread);
            report::log(&format!("graphics: a picture at {color:#x}: {width} x {height}, {samples} samples"));
            self.targets.insert(color, t);
        }
        let depth = context(s.get(0x198), s.get(0x214)).filter(|&d| d != color);
        if let Some(d) = depth
            && !self.depths.get(&d).is_some_and(|t| t.is(width, height, samples))
        {
            self.pass = None;
            self.depths.insert(d, Depth::new(&self.device, [width, height], samples));
        }
        Some((color, depth))
    }

    /// The pass that draws to these, begun if it is not the one going on.
    fn pass(&mut self, color: u32, depth: Option<u32>) -> &mut wgpu::RenderPass<'static> {
        if self.pass.is_none() || self.pass_of != (color, depth) {
            self.pass = None;
            self.encoder();
            let t = self.targets.get_mut(&color).expect("made before");
            t.stale = true;
            let load = t.clear.take().map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear);
            let attachment = Some(wgpu::RenderPassColorAttachment {
                view: &t.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
            });
            let depth_stencil_attachment = depth.and_then(|d| self.depths.get_mut(&d)).map(|d| {
                let (z, s) = (d.clear.take(), d.clear_stencil.take());
                wgpu::RenderPassDepthStencilAttachment {
                    view: &d.view,
                    depth_ops: Some(wgpu::Operations {
                        load: z.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: s.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    }),
                }
            });
            let pass = self.encoder.as_mut().expect("just made").begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[attachment],
                depth_stencil_attachment,
                ..Default::default()
            });
            self.pass = Some(pass.forget_lifetime());
            self.pass_of = (color, depth);
        }
        self.pass.as_mut().expect("just made")
    }

    /// Makes what was drawn at `at` ready to be read.
    fn finish(&mut self, at: u32) {
        let Some(t) = self.targets.get(&at) else { return };
        if t.clear.is_some() {
            self.pass(at, None);
        }
        if self.pass_of.0 == at {
            self.pass = None;
        }
        self.encoder();
        let t = self.targets.get_mut(&at).expect("asked before");
        if std::mem::take(&mut t.stale)
            && let Some((_, to)) = &t.resolved
        {
            self.encoder.as_mut().expect("just made").begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.view,
                    depth_slice: None,
                    resolve_target: Some(to),
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
        }
    }

    /// The part of the picture that may be drawn to, on the host's.
    fn scissor(&self, s: &State, color: u32, viewport: bool) -> Option<[u32; 4]> {
        let t = &self.targets[&color];
        let cut = |least: u32, most: u32, r: u32| {
            let v = s.get(r);
            let (at, n) = (v & 0xFFFF, v >> 16);
            (least.max(at), most.min(at + n))
        };
        let (mut x, mut y) = (cut(0, t.size[0], 0x8C0), cut(0, t.size[1], 0x8C4));
        if viewport {
            x = cut(x.0, x.1, 0xA00);
            y = cut(y.0, y.1, 0xA04);
        }
        if self.fit.kind() == 1.0 && self.whole(color) {
            // As the shaders move what is flat: all but the edges goes towards the middle.
            let moved = |v: u32, most: u32, part: f32| {
                let middle = most as f32 / 2.0;
                if v == 0 || v == most { v } else { (middle + (v as f32 - middle) * part).round() as u32 }
            };
            let [w, h] = t.size;
            x = (moved(x.0, w, self.fit.part[0]), moved(x.1, w, self.fit.part[0]));
            y = (moved(y.0, h, self.fit.part[1]), moved(y.1, h, self.fit.part[1]));
        }
        let [x0, x1, y0, y1] = [x.0, x.1, y.0, y.1].map(target::scaled);
        (x0 < x1 && y0 < y1).then_some([x0, y0, x1 - x0, y1 - y0])
    }

    /// Whether this is the picture the player sees, and not one that is used in it.
    fn whole(&self, color: u32) -> bool {
        let [w, h] = self.targets[&color].size;
        w >= 640 && w * 9 == h * 16
    }

    /// Our picture of a button, for a texture of the game's.
    fn button(&mut self, b: Button, t: &Texture) -> (u64, wgpu::TextureView) {
        if let Some(b) = self.buttons.get(&b) {
            return b.clone();
        }
        let size = self.shown.size;
        let host = target::plain(
            &self.device,
            size,
            size,
            t.host_format(),
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        self.queue.write_texture(
            host.as_image_copy(),
            &self.shown.points(b),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 4), rows_per_image: None },
            host.size(),
        );
        let view = host.create_view(&wgpu::TextureViewDescriptor { swizzle: t.swizzle(false), ..Default::default() });
        let new = (self.id(), view);
        self.buttons.insert(b, new.clone());
        new
    }

    /// The texture for unit `n`, brought up to date.
    fn texture(&mut self, s: &State, n: u32, shape: Shape) -> (u64, wgpu::TextureView) {
        let texture = Texture::of(s, n).filter(|t| t.shape() == shape);
        let Some(t) = texture else { return self.blank(shape) };
        if shape == Shape::Flat && self.targets.contains_key(&t.address) {
            self.finish(t.address);
            let swizzle = t.swizzle(true);
            let id = self.id();
            let target = self.targets.get_mut(&t.address).expect("asked before");
            return target.read(swizzle, id);
        }
        if !t.known() {
            self.once(format!("a texture of format {:#x}", t.format));
            return self.blank(shape);
        }
        let (frame, change) = (self.frame, self.change);
        if let Some(l) = self.textures.get_mut(&t) {
            l.used = frame;
            // The game says textures changed, but nothing was written where this one is: it is as it was.
            if l.seen != change && l.watched.is_some_and(|w| !watch::written(t.address, l.size, w)) {
                l.seen = change;
            }
            if l.seen == change {
                return match l.button {
                    Some(b) => self.button(b, &t),
                    None => (l.id, l.view.clone()),
                };
            }
        }
        let (pictures, size) = t.pictures();
        let busy = self.textures.get(&t).is_some_and(|l| l.changes >= BUSY);
        // Watched before it is read, so that no write falls between.
        let watched = (!busy).then(|| watch::watch(t.address, size as u32));
        let memory: &[u8] = guest::bytes(t.address, size);
        let start = Instant::now();
        let hash = xxhash_rust::xxh3::xxh3_64(memory);
        self.costs.textures.1 += start.elapsed();
        self.costs.read += memory.len();
        let changes = self.textures.get(&t).map_or(0, |l| l.changes.saturating_add(1));
        if let Some(l) = self.textures.get_mut(&t) {
            l.seen = change;
            l.watched = watched;
            if l.hash == hash {
                l.changes = 0;
                return match l.button {
                    Some(b) => self.button(b, &t),
                    None => (l.id, l.view.clone()),
                };
            }
        }
        let start = Instant::now();
        // What is drawn already must still see the old contents, so new contents get a new texture.
        let (width, height) = (u32::from(t.width), u32::from(t.height));
        let (format, layers) = (t.host_format(), if t.cube { 6 } else { 1 });
        let block = format.block_dimensions().0;
        let solid = shape == Shape::Solid;
        let most = 32 - width.max(height).leading_zeros();
        let host = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: width.next_multiple_of(block),
                height: height.next_multiple_of(block),
                depth_or_array_layers: if solid { t.depth.into() } else { layers },
            },
            mip_level_count: u32::from(t.levels).min(most),
            sample_count: 1,
            dimension: if solid { wgpu::TextureDimension::D3 } else { wgpu::TextureDimension::D2 },
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let mut button = None;
        for p in pictures.iter().filter(|p| p.level < most) {
            let (bytes, line) = t.contents(memory, p);
            if (p.level, width, height, t.format) == (0, 64, 64, 0x85) {
                button = over::known(&bytes);
            }
            let size = wgpu::Extent3d {
                width: (p.width as u32).next_multiple_of(block),
                height: (p.height as u32).next_multiple_of(block),
                depth_or_array_layers: p.depth as u32,
            };
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &host,
                    mip_level: p.level,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: p.layer },
                    aspect: wgpu::TextureAspect::All,
                },
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(line),
                    rows_per_image: Some(size.height / block),
                },
                size,
            );
        }
        let view = host.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(pipeline::dimension(shape)),
            swizzle: t.swizzle(false),
            ..Default::default()
        });
        self.costs.textures.0 += 1;
        self.costs.textures.1 += start.elapsed();
        let id = self.id();
        let new = Loaded {
            id,
            view: view.clone(),
            hash,
            seen: change,
            size: size as u32,
            used: frame,
            button,
            watched,
            changes,
        };
        if let Some(old) = self.textures.insert(t, new) {
            self.forget(&[old]);
        }
        button.map_or((id, view), |b| self.button(b, &t))
    }

    /// Lets go of textures and of what was bound with them. The card keeps what it still draws with.
    fn forget(&mut self, old: &[Loaded]) {
        self.groups.retain(|k, _| !k.1.iter().any(|t| old.iter().any(|o| o.id == t.0)));
    }

    fn blank(&mut self, shape: Shape) -> (u64, wgpu::TextureView) {
        if let Some(b) = self.blanks.get(&shape) {
            return b.clone();
        }
        let solid = shape == Shape::Solid;
        let t = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: if shape == Shape::Cube { 6 } else { 1 },
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: if solid { wgpu::TextureDimension::D3 } else { wgpu::TextureDimension::D2 },
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = t.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(pipeline::dimension(shape)),
            ..Default::default()
        });
        let b = (self.id(), view);
        self.blanks.insert(shape, b.clone());
        b
    }

    /// The textures a shader reads, bound together. Also fills in the scale and bias of each.
    fn bind(&mut self, s: &State, shapes: &[Shape; 16], u: &mut Uniforms) -> wgpu::BindGroup {
        let mut parts = Vec::new();
        for n in (0..16).filter(|&n| shapes[n] != Shape::None) {
            let (id, view) = self.texture(s, n as u32, shapes[n]);
            let t = Texture::of(s, n as u32);
            let (sampler, bias) = texture::sampler(s, n as u32, t.map_or(1, |t| t.levels));
            let scale = match t.filter(|_| Texture::in_points(s, n as u32)) {
                Some(t) => [1.0 / f32::from(t.width), 1.0 / f32::from(t.height), 1.0 / f32::from(t.depth)],
                None => [1.0; 3],
            };
            u.textures[n] = [scale[0], scale[1], scale[2], bias];
            parts.push((id, sampler, view));
        }
        let key = (*shapes, parts.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>());
        if let Some(g) = self.groups.get(&key) {
            return g.clone();
        }
        for p in &parts {
            if !self.samplers.contains_key(&p.1) {
                self.samplers.insert(p.1, p.1.make(&self.device));
            }
        }
        let units: Vec<u32> = (0..16).filter(|&n| shapes[n as usize] != Shape::None).collect();
        let entries: Vec<_> = units
            .iter()
            .zip(&parts)
            .flat_map(|(n, (_, sampler, view))| {
                [
                    wgpu::BindGroupEntry { binding: n * 2, resource: wgpu::BindingResource::TextureView(view) },
                    wgpu::BindGroupEntry {
                        binding: n * 2 + 1,
                        resource: wgpu::BindingResource::Sampler(&self.samplers[sampler]),
                    },
                ]
            })
            .collect();
        let g = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipelines.layout(&self.device, shapes).0,
            entries: &entries,
        });
        self.groups.insert(key, g.clone());
        g
    }

    /// What to draw and which vertices it reaches; and the list itself if it is not on the card.
    fn list(&mut self, s: &State, d: &Draw) -> Option<(List, Option<Vec<u32>>)> {
        let base = s.get(0x173C);
        let mut order = Vec::new();
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for r in &d.runs {
            match runs.last_mut() {
                Some(l) if l.0 + l.1 == r.0 => l.1 += r.1,
                _ => runs.push(*r),
            }
        }
        if !d.indexed {
            let sequence: Vec<u32> = runs.iter().flat_map(|r| r.0..r.0 + r.1).map(|n| n.wrapping_add(base)).collect();
            let list = resident::finish(d.primitive, &sequence, &mut order)?;
            return Some((list, Some(order)));
        }
        let kind = s.get(0x1820);
        let Some(at) = address(kind & 15, s.get(0x181C)) else {
            self.once("indices where no memory is");
            return None;
        };
        let short = kind >> 4 & 15 == 1;
        let first = runs.iter().map(|r| r.0).min()?;
        let end = runs.iter().map(|r| r.0 + r.1).max()?;
        let size = if short { 2 } else { 4 };
        let source: &[u8] = guest::bytes(at + first * size, ((end - first) * size) as usize);
        let restart = (s.get(0x1DAC) != 0).then(|| s.get(0x1DB0));
        let key = ListKey { at, short, restart, base, primitive: d.primitive, runs };
        let stay = (INDICES / 4) as u32;
        if let Some(l) = self.lists.find(&key, source) {
            return Some((List { first: stay + l.first, ..l }, None));
        }
        let list = resident::read(&key, source, first, &mut order)?;
        let kept = self.lists.keep(key, source, list).unwrap_or_else(|()| {
            self.full = true;
            None
        });
        let Some(n) = kept else { return Some((list, Some(order))) };
        self.queue.write_buffer(&self.buffers[2], INDICES + u64::from(n) * 4, bytemuck::cast_slice(&order));
        self.costs.bytes += order.len() * 4;
        Some((List { first: stay + n, ..list }, None))
    }

    /// Brings the vertices from `least` to `most` along, and tells the shader where they are.
    fn arrays(&mut self, s: &State, inputs: u16, least: u32, most: u32, u: &mut Uniforms) -> bool {
        // Inputs often lie woven into each other, so what is close together goes as one piece.
        let mut parts = [(0u32, 0u32, 0usize); 16];
        let mut count = 0;
        for i in (0..16).filter(|i| inputs >> i & 1 != 0) {
            let format = s.get(0x1740 + i as u32 * 4);
            let (size, stride) = (pipeline::bytes(format), format >> 8 & 0xFF);
            if size == 0 {
                continue;
            }
            if format >> 16 > 1 {
                self.once("an input that changes less than once for each vertex");
            }
            let offset = s.get(0x1680 + i as u32 * 4);
            let Some(at) = address(offset >> 31, (offset & 0x7FFF_FFFF).wrapping_add(s.get(0x1738))) else {
                self.once("vertices where no memory is");
                return false;
            };
            u.arrays[i][1] = stride;
            parts[count] = (at + least * stride, at + most * stride + size, i);
            count += 1;
        }
        let parts = &mut parts[..count];
        parts.sort_unstable();
        let mut n = 0;
        while n < parts.len() {
            let from = parts[n].0 & !3;
            let mut to = parts[n].1;
            let mut end = n + 1;
            while end < parts.len() && parts[end].0 <= to + 64 {
                to = to.max(parts[end].1);
                end += 1;
            }
            if from >= LOCAL {
                let range = (from - LOCAL) as usize..(to - LOCAL) as usize + 4;
                let mut write = Vec::new();
                let memory: &[u8] = guest::bytes(LOCAL, LOCAL_SIZE as usize);
                let have = self.staying.have(range, self.frame as u32 + 1, memory, &mut write);
                for w in write {
                    self.costs.bytes += w.len();
                    self.queue.write_buffer(&self.buffers[1], VERTICES + w.start as u64, self.staying.bytes(w));
                }
                if have {
                    for p in &parts[n..end] {
                        u.arrays[p.2][0] = VERTICES as u32 + (p.0 - LOCAL);
                    }
                    n = end;
                    continue;
                }
            }
            let there = self.vertices.len().next_multiple_of(4);
            self.vertices.resize(there, 0);
            // The shader may read up to a word past the last byte.
            let length = ((to - from) as usize).next_multiple_of(4) + 4;
            if there + length > VERTICES as usize {
                self.once("a drawing with too many vertices");
                return false;
            }
            self.vertices.extend_from_slice(guest::bytes(from, length));
            for p in &parts[n..end] {
                u.arrays[p.2][0] = there as u32 + (p.0 - from);
            }
            n = end;
        }
        true
    }

    /// Vertices the game wrote into its commands: every input of one vertex after the other.
    fn inline(&mut self, s: &State, d: &Draw, u: &mut Uniforms) -> u32 {
        let there = self.vertices.len().next_multiple_of(4);
        self.vertices.resize(there, 0);
        self.vertices.extend(d.inline.iter().flat_map(|w| w.to_be_bytes()));
        self.vertices.extend([0; 4]);
        let mut stride = 0;
        for i in 0..16 {
            let size = pipeline::bytes(s.get(0x1740 + i as u32 * 4));
            if size != 0 {
                u.arrays[i][0] = there as u32 + stride;
                stride += size.next_multiple_of(4);
            }
        }
        u.arrays.iter_mut().for_each(|a| a[1] = stride);
        (d.inline.len() as u32 * 4).checked_div(stride).unwrap_or(0)
    }

    fn blit(&mut self, from: u32, uv: [f32; 4], to: Onto, place: [f32; 4]) {
        self.finish(from);
        self.room(0, 0);
        let id = self.id();
        let Some(t) = self.targets.get_mut(&from) else { return };
        let (_, view) = t.read(Default::default(), id);
        let u = Uniforms {
            scale: [place[2] * 2.0, -place[3] * 2.0, 0.0, 0.0],
            offset: [place[0] * 2.0 - 1.0, 1.0 - place[1] * 2.0, 0.0, 0.0],
            inputs: std::array::from_fn(|n| if n == 0 { uv } else { [0.0; 4] }),
            ..Default::default()
        };
        let at = self.uniform(bytemuck::bytes_of(&u));
        let mut shapes = [Shape::None; 16];
        shapes[0] = Shape::Flat;
        let layout = self.pipelines.layout(&self.device, &shapes).0.clone();
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.pipelines.smooth) },
            ],
        });
        let base = self.base.clone();
        let draw = |pass: &mut wgpu::RenderPass<'_>, p: &wgpu::RenderPipeline| {
            pass.set_pipeline(p);
            pass.set_bind_group(0, &base, &[0, at, 0]);
            pass.set_bind_group(1, &group, &[]);
            pass.draw(0..6, 0..1);
        };
        match to {
            Onto::Memory(to) => {
                let p = self.pipelines.copy.clone();
                draw(self.pass(to, None), &p);
                self.pass = None;
            }
            Onto::View(view, format) => {
                self.pass = None;
                let p = self.pipelines.show(&self.device, format);
                let mut pass = self.encoder().begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                draw(&mut pass, &p);
            }
        }
    }

    /// Follows the options, between two pictures.
    fn follow(&mut self) {
        let options = self.options.clone();
        let mut o = options.lock().unwrap_or_else(PoisonError::into_inner);
        let (width, height) = (self.config.width, self.config.height);
        self.figures = o.settings.figures;
        let lines = o.settings.lines;
        let about = About { window: [width, height], drawn: [lines * 16 / 9, lines], smooth: o.settings.smooth };
        self.known.follow(&mut o.facts, self.figures, &about);
        let s = &o.settings;
        self.fit = Fit::of(width, height, s.picture == Picture::Fill, s.wide_hud);
        // The game leaves out what is not in the picture, so it has to know what is.
        game::set_part(if self.fit.fill { self.fit.part } else { [1.0; 2] });
        let size = if s.scale() > 2.2 { 128 } else { 64 };
        let shown = Shown { look: o.look(), menu: o.menu, size };
        if shown != self.shown {
            self.shown = shown;
            let old: Vec<_> = self.buttons.drain().map(|b| b.1.0).collect();
            self.groups.retain(|k, _| !k.1.iter().any(|t| old.contains(&t.0)));
        }
        if (s.scale(), s.smooth) != (target::scale(), self.smooth) {
            // Everything drawn so far has the wrong size. The game draws it all again with its next picture.
            target::set_scale(s.scale());
            self.smooth = s.smooth;
            self.targets.clear();
            self.depths.clear();
            self.groups.clear();
        }
    }

    /// The options, if they are open.
    fn options(&mut self, view: &wgpu::TextureView, format: wgpu::TextureFormat, width: u32, height: u32) {
        // The mouse points at the window, so what it can point at is as large as that; a shot may be smaller.
        let (w, h) = (self.config.width as f32, self.config.height as f32);
        let shapes = self.options.lock().unwrap_or_else(PoisonError::into_inner).draw(w, h);
        let scale = height as f32 / h;
        let shapes: Vec<_> = shapes.into_iter().map(|s| s.placed(scale, [0.0; 2])).collect();
        self.pass = None;
        self.encoder();
        let encoder = self.encoder.as_mut().expect("just made");
        self.over.draw((&self.device, &self.queue), encoder, (view, format), [width as f32, height as f32], &shapes);
    }

    /// The next place for a picture in the window.
    fn window(&mut self) -> Option<wgpu::SurfaceTexture> {
        let start = Instant::now();
        let next = self.surface.get_current_texture();
        self.costs.window += start.elapsed();
        match next {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Some(t),
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                None
            }
            _ => None, // hidden or late: the next one will do
        }
    }

    /// Draws what is to be seen now into the window.
    fn fill(&mut self, p: &wgpu::SurfaceTexture) {
        if !self.targets.contains_key(&self.shows) {
            return;
        }
        let view = p.texture.create_view(&Default::default());
        let format = self.config.format;
        self.blit(self.shows, [1.0, 1.0, 0.0, 0.0], Onto::View(view.clone(), format), self.fit.place());
        self.options(&view, format, self.config.width, self.config.height);
    }

    fn shot(&mut self, at: u32) {
        let asked = WANTED.swap(false, Relaxed).then(|| self.pictures.clone());
        let regular = || self.shots.as_ref().filter(|s| self.frame.is_multiple_of(s.every)).map(|s| s.folder.clone());
        let Some(folder) = asked.or_else(regular) else { return };
        let path = folder.join(format!("{:06}.png", self.frame));
        if !self.targets.contains_key(&at) {
            return;
        }
        // As the window shows it, 720 points high, and as wide as lines of a buffer can be.
        let height = 720u32;
        let wide = height as f32 * self.config.width as f32 / self.config.height as f32;
        let width = ((wide / 64.0).round() as u32 * 64).clamp(64, 4096);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let t = target::plain(&self.device, width, height, format, wgpu::TextureUsages::COPY_SRC);
        let view = t.create_view(&Default::default());
        self.blit(at, [1.0, 1.0, 0.0, 0.0], Onto::View(view.clone(), format), self.fit.place());
        self.options(&view, format, width, height);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(width * height * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.encoder().copy_texture_to_buffer(
            t.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None },
            },
            t.size(),
        );
        self.submit();
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
        let Ok(bytes) = buffer.slice(..).get_mapped_range() else { return };
        let write = || -> Result<(), Box<dyn std::error::Error>> {
            let mut e = png::Encoder::new(std::fs::File::create(&path)?, width, height);
            e.set_color(png::ColorType::Rgb);
            let solid: Vec<u8> = bytes.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            e.write_header()?.write_image_data(&solid)?;
            Ok(())
        };
        if let Err(e) = write() {
            report::log(&format!("{}: {e}", path.display()));
        }
    }
}

/// Where a copied picture goes: to a place in the game's memory, or straight to a view.
enum Onto {
    Memory(u32),
    View(wgpu::TextureView, wgpu::TextureFormat),
}

fn unpack(size: u64) -> (u32, u32) {
    (((size >> 32) as u32).max(1), (size as u32).max(1))
}

impl Renderer for Screen {
    fn clear(&mut self, s: &State, what: u32) {
        let Some((color, depth)) = self.surfaces(s) else { return };
        let Some(area) = self.scissor(s, color, false) else { return };
        let value = s.get(0x1D90);
        let part = |n: u32| f64::from(value >> n & 0xFF) / 255.0;
        let tint = wgpu::Color { r: part(16), g: part(8), b: part(0), a: part(24) };
        let (far, stencil) = ((s.get(0x1D8C) >> 8) as f32 / 16_777_215.0, s.get(0x1D8C) & 0xFF);
        let host = self.targets[&color].host();
        let whole = area == [0, 0, host[0], host[1]];
        let colors = what >> 4 & 15;
        let (z, st) = (what & 1 != 0 && depth.is_some(), what & 2 != 0 && depth.is_some());
        if whole && matches!(colors, 0 | 15) {
            // The next pass begins with it.
            self.pass = None;
            if colors != 0 {
                self.targets.get_mut(&color).expect("made before").clear = Some(tint);
            }
            if let Some(d) = depth.and_then(|d| self.depths.get_mut(&d)) {
                d.clear = if z { Some(far) } else { d.clear };
                d.clear_stencil = if st { Some(stencil) } else { d.clear_stencil };
            }
            return;
        }
        self.room(0, 0);
        let u = Uniforms {
            scale: [2.0, -2.0, 0.0, 0.0],
            offset: [-1.0, 1.0, far, 0.0],
            inputs: std::array::from_fn(|n| match n {
                1 => [tint.r as f32, tint.g as f32, tint.b as f32, tint.a as f32],
                _ => [0.0; 4],
            }),
            ..Default::default()
        };
        let at = self.uniform(bytemuck::bytes_of(&u));
        let samples = self.targets[&color].samples;
        let p = self.pipelines.clear(&self.device, colors, z, st, depth.is_some(), samples);
        let base = self.base.clone();
        let pass = self.pass(color, depth);
        pass.set_pipeline(&p);
        pass.set_bind_group(0, &base, &[0, at, 0]);
        pass.set_scissor_rect(area[0], area[1], area[2], area[3]);
        pass.set_stencil_reference(stencil);
        pass.draw(0..6, 0..1);
    }

    fn draw(&mut self, s: &mut State, d: &Draw) {
        let Some((color, depth)) = self.surfaces(s) else { return };
        let Some(area) = self.scissor(s, color, true) else { return };
        if s.get(0x183C) != 0 && s.get(0x1830) == 0x408 {
            return; // both sides left out
        }
        let mut clock = Instant::now();
        let mut u = Uniforms::default();
        let known = if d.inline.is_empty() {
            let Some(l) = self.list(s, d) else { return };
            Some(l)
        } else {
            None
        };
        // All it may need, as nothing can be handed over halfway.
        let (vertices, indices) = match &known {
            Some((l, order)) => {
                let stride = (0..16).map(|i| s.get(0x1740 + i * 4) >> 8 & 0xFF).max().unwrap_or(0);
                (((l.most - l.least) as usize + 2) * stride as usize * 2, order.as_ref().map_or(0, Vec::len))
            }
            None => (d.inline.len() * 4 + 16, d.inline.len() * 3),
        };
        self.room(vertices, indices);
        self.costs.part(0, &mut clock);

        if std::mem::take(&mut s.program_changed) {
            self.vertex = self.pipelines.vertex_program(&s.program, s.get(0x1EA0) as usize & 511);
            self.constants_at = None;
        }
        let vertex = self.vertex.clone();

        // Vertices.
        let (mut list, order) = if let Some(l) = known {
            if !self.arrays(s, vertex.code.inputs, l.0.least, l.0.most, &mut u) {
                return;
            }
            l
        } else {
            let sequence: Vec<u32> = (0..self.inline(s, d, &mut u)).collect();
            let mut order = Vec::new();
            let Some(l) = resident::finish(d.primitive, &sequence, &mut order) else { return };
            (l, Some(order))
        };
        if let Some(order) = order {
            list.first = self.indices.len() as u32;
            self.indices.extend_from_slice(&order);
        }
        let topology = list.topology;
        self.costs.part(1, &mut clock);

        // Programs and state.
        let place = s.get(0x8E4);
        let Some(at) = address((place & 3) - u32::from(place & 3 != 0), place & !3) else {
            self.once("a fragment program where no memory is");
            return;
        };
        let fragment = shader::fragment_program(guest::bytes(at, 0x4000));
        let units = self.pipelines.fragment_program(&fragment);
        let shapes: [Shape; 16] = std::array::from_fn(|n| {
            if units >> n & 1 == 0 {
                return Shape::None;
            }
            Texture::of(s, n as u32).map_or(Shape::Flat, |t| t.shape())
        });
        let samples = self.targets[&color].samples;
        let key = Key::of(s, vertex.hash, fragment.hash, shapes, topology, samples, depth.is_some());
        self.costs.part(2, &mut clock);
        let group = self.bind(s, &shapes, &mut u);
        self.costs.part(3, &mut clock);
        self.costs.draws += 1;
        let (start, news) = (Instant::now(), self.pipelines.news);
        let pipeline = self.pipelines.get(&self.device, &key);
        if self.pipelines.news != news {
            self.costs.programs.0 += 1;
            self.costs.programs.1 += start.elapsed();
        }
        let pipeline = match pipeline {
            Ok(Some(p)) => p,
            Ok(None) => return, // seen a few pictures from now
            Err(missing) => {
                missing.into_iter().for_each(|m| self.once(m));
                return;
            }
        };

        // Numbers for the shaders.
        let [w, h] = self.targets[&color].size.map(|n| n as f32);
        u.scale = [s.float(0xA30) * 2.0 / w, -s.float(0xA34) * 2.0 / h, s.float(0xA38), 0.0];
        u.offset = [s.float(0xA20) * 2.0 / w - 1.0, 1.0 - s.float(0xA24) * 2.0 / h, s.float(0xA28), 0.0];
        u.misc = [(s.get(0x30C) & 0xFF) as f32 / 255.0, 1.0 / target::scale(), s.float(0x1FF8), 0.0];
        if self.whole(color) {
            (u.scale[3], u.offset[3], u.misc[3]) = (self.fit.part[0], self.fit.part[1], self.fit.kind());
        }
        u.inputs = s.inputs;
        if std::mem::take(&mut s.constants_changed) || self.constants_at.is_none() {
            let at = match &vertex.code.constants {
                Some(list) => {
                    let packed: Vec<[f32; 4]> = list.iter().map(|&n| s.constants[n as usize & 511]).collect();
                    self.uniform(bytemuck::cast_slice(&packed))
                }
                None => self.uniform(bytemuck::cast_slice(&s.constants[..])),
            };
            self.constants_at = Some(at);
        }
        if self.fragment_constants.1.is_none() || self.fragment_constants.0 != fragment.constants {
            let at = self.uniform(bytemuck::cast_slice(&fragment.constants));
            self.fragment_constants = (fragment.constants, Some(at));
        }
        let at = self.uniform(bytemuck::bytes_of(&u));
        let offsets = [self.constants_at.unwrap_or(0), at, self.fragment_constants.1.unwrap_or(0)];
        let blend = s.get(0x31C);
        let part = |n: u32| f64::from(blend >> n & 0xFF) / 255.0;
        let blend = wgpu::Color { r: part(16), g: part(8), b: part(0), a: part(24) };
        let (base, buffer) = (self.base.clone(), self.buffers[2].clone());
        let pass = self.pass(color, depth);
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &base, &offsets);
        pass.set_bind_group(1, &group, &[]);
        pass.set_index_buffer(buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.set_scissor_rect(area[0], area[1], area[2], area[3]);
        pass.set_blend_constant(blend);
        pass.set_stencil_reference(s.get(0x334) & 0xFF);
        pass.draw_indexed(list.first..list.first + list.count, 0, 0..1);
        self.costs.part(4, &mut clock);
    }

    fn copy(&mut self, s: &State) {
        let Some(c) = target::Copy::of(s) else {
            self.once("a copy between places where no memory is");
            return;
        };
        // From something we drew: stays on the card.
        let drawn = self.targets.iter().find(|(at, t)| (**at..**at + t.bytes()).contains(&c.from)).map(|(at, _)| *at);
        if let Some(at) = drawn.filter(|_| c.bytes == 4) {
            let t = &self.targets[&at];
            let off = c.from - at;
            let spread = [t.spread.0 as f32, t.spread.1 as f32];
            let x = ((off % t.pitch / 4) as f32 + c.start[0]) / spread[0];
            let y = ((off / t.pitch) as f32 + c.start[1]) / spread[1];
            let (w, h) = (t.size[0] as f32, t.size[1] as f32);
            let (dw, dh) = (c.width as f32, c.height as f32);
            let uv = [dw * c.step[0] / spread[0] / w, dh * c.step[1] / spread[1] / h, x / w, y / h];
            // Pieces of one picture go to one place of ours.
            let there = self
                .targets
                .iter()
                .find(|(b, t)| **b != at && t.pitch == c.to_pitch && (**b..**b + t.bytes()).contains(&c.to));
            let to = match there {
                Some((b, _)) => *b,
                None => {
                    let size = [c.to_pitch / 4, t.size[1]];
                    let id = self.id();
                    let new = Target::new(&self.device, id, size, 1, c.to_pitch, (1, 1));
                    report::log(&format!("graphics: a copy at {:#x}: {} x {}", c.to, size[0], size[1]));
                    self.targets.insert(c.to, new);
                    c.to
                }
            };
            let t = &self.targets[&to];
            let off = c.to - to;
            let (tx, ty) = ((off % t.pitch / 4) as f32, (off / t.pitch) as f32);
            let (tw, th) = (t.size[0] as f32, t.size[1] as f32);
            self.blit(at, uv, Onto::Memory(to), [tx / tw, ty / th, dw / tw, dh / th]);
            return;
        }
        let (first, last) = c.in_memory();
        let stale = self.textures.keys().any(|t| t.address < last && t.address + self.textures[t].size > first);
        if stale {
            self.change += 1;
        }
    }

    fn present(&mut self, stays: u32) {
        let Some(p) = self.ready.take() else { return };
        self.last = Instant::now();
        self.queue.present(p);
        for _ in 1..stays {
            let Some(p) = self.window() else { break };
            self.fill(&p);
            self.submit();
            self.queue.present(p);
        }
        // As many places as it takes to hand all of them over at once.
        let places = (stays + 1).max(2);
        if places != self.config.desired_maximum_frame_latency {
            self.config.desired_maximum_frame_latency = places;
            self.surface.configure(&self.device, &self.config);
        }
    }

    fn costs(&mut self) -> Costs {
        std::mem::take(&mut self.costs)
    }

    fn textures_changed(&mut self) {
        self.change += 1;
    }

    fn show(&mut self, b: Buffer) {
        let at = LOCAL + b.offset;
        self.shot(at);
        let (width, height) = unpack(self.size.load(Relaxed));
        if (width, height) != (self.config.width, self.config.height) {
            (self.config.width, self.config.height) = (width, height);
            self.surface.configure(&self.device, &self.config);
        }
        // While it loads the game shows more pictures than the screen can, and must not wait for each of them.
        let soon = game::loads() && self.last.elapsed() < Duration::from_millis(16);
        self.shows = at;
        let picture = if soon { None } else { self.window() };
        if let Some(p) = &picture {
            self.fill(p);
        }
        self.pass = None;
        if let (Some(c), Some(e)) = (&mut self.clock, &mut self.encoder) {
            c.end(e);
        }
        self.submit();
        if let Some(c) = &mut self.clock {
            c.given();
            self.costs.card = c.answer(&self.device);
        }
        self.follow();
        self.ready = picture;
        if std::mem::take(&mut self.full) {
            self.lists.clear();
        }
        self.frame += 1;
        if self.frame.is_multiple_of(600) {
            // What was not used for half a minute goes.
            let limit = self.frame.saturating_sub(1800);
            let old: Vec<_> = self.textures.extract_if(|_, t| t.used < limit).map(|(_, t)| t).collect();
            self.forget(&old);
            self.pipelines.keep();
            self.staying.forgive();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Fit;

    #[test]
    fn the_picture_lies_in_the_middle_or_fills_the_window() {
        let fit = Fit::of(1280, 800, false, false);
        let off = fit.place().iter().zip([0.0, 0.05, 1.0, 0.9]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 1e-6 && fit.kind() == 0.0);
        let fit = Fit::of(3200, 900, false, true);
        assert_eq!((fit.place(), fit.kind()), ([0.25, 0.0, 0.5, 1.0], 0.0));
        for (wide, kind) in [(false, 1.0), (true, 2.0)] {
            let fit = Fit::of(3200, 900, true, wide);
            assert_eq!((fit.place(), fit.kind(), fit.part), ([0.0, 0.0, 1.0, 1.0], kind, [0.5, 1.0]));
        }
        assert_eq!(Fit::of(1920, 1080, true, false).kind(), 0.0, "it has the console's shape already");
        assert!(Fit::of(0, 0, true, false).part.iter().all(|p| p.is_finite()));
    }
}
