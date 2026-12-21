//! The graphics card's programs: made from the game's shaders and the state they are drawn with, and kept.
//!
//! Making one takes long enough to be seen as a stutter. So each is written down in the player's folder with what it
//! was made from, and made again before the game starts the next time.

use crate::shader::{self, Shape};
use crate::target::{COLOR, DEPTH};
use fod_runtime::gcm::State;
use fod_runtime::report;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};

/// Stands for "begin a new strip" among a drawing's vertices.
pub const RESTART: u32 = u32::MAX;

#[derive(Default)]
pub struct VertexProgram {
    pub hash: u64,
    pub words: Vec<u32>,
    pub code: shader::Vertex,
}

/// Everything a pipeline depends on.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    vertex: u64,
    fragment: u64,
    formats: [u8; 16],
    shapes: [Shape; 16],
    /// 1 points, 2 lines, 3 triangles.
    topology: u8,
    samples: u8,
    has_depth: bool,
    /// The result is in a whole register.
    whole: bool,
    test: u8,
    /// Colours written: red 1, green 2, blue 4, alpha 8.
    mask: u8,
    /// Factors of source and target, and how the two are put together; 0 without blending.
    blend: [u32; 3],
    depth_write: bool,
    depth_test: u8,
    /// 0 none, 1 front, 2 back.
    cull: u8,
    clockwise: bool,
    /// Front and back: comparison and three operations. Both 0 without stencil.
    stencil: [[u16; 4]; 2],
    stencil_masks: [u8; 2],
    bias: [u32; 2],
}

const LENGTH: usize = 8 + 8 + 16 + 16 + 5 + 1 + 12 + 1 + 1 + 1 + 1 + 16 + 2 + 8;

impl Key {
    pub fn of(
        s: &State,
        vertex: u64,
        fragment: u64,
        shapes: [Shape; 16],
        topology: u8,
        samples: u32,
        has_depth: bool,
    ) -> Self {
        let on = |r: u32| s.get(r) != 0;
        let mask = s.get(0x324);
        let part = |at: u32, bit: u8| if mask >> at & 0xFF != 0 { bit } else { 0 };
        let tested = on(0xA74) && has_depth;
        let side = |r: u32| [0, 12, 16, 20].map(|n| s.get(r + n) as u16);
        let stencil = match (on(0x328) && has_depth, on(0x348)) {
            (false, _) => [[0; 4]; 2],
            (true, false) => [side(0x330); 2],
            (true, true) => [side(0x330), side(0x350)],
        };
        Self {
            vertex,
            fragment,
            formats: std::array::from_fn(|n| s.get(0x1740 + n as u32 * 4) as u8),
            shapes,
            topology,
            samples: samples as u8,
            has_depth,
            whole: s.get(0x1D60) & 0x40 != 0,
            test: if on(0x304) { s.get(0x308) as u8 & 7 } else { 7 },
            mask: part(16, 1) | part(8, 2) | part(0, 4) | part(24, 8),
            blend: if s.get(0x310) & 1 != 0 { [s.get(0x314), s.get(0x318), s.get(0x320)] } else { [0; 3] },
            depth_write: tested && on(0xA70),
            depth_test: if tested { s.get(0xA6C) as u8 & 7 } else { 7 },
            cull: match (on(0x183C), s.get(0x1830)) {
                (true, 0x404) => 1,
                (true, 0x405) => 2,
                _ => 0,
            },
            clockwise: s.get(0x1834) == 0x900,
            stencil,
            stencil_masks: if stencil[0][0] == 0 { [0; 2] } else { [s.get(0x338) as u8, s.get(0x32C) as u8] },
            bias: if on(0xA68) { [s.get(0xA78), s.get(0xA7C)] } else { [0; 2] },
        }
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend(self.vertex.to_le_bytes());
        out.extend(self.fragment.to_le_bytes());
        out.extend(self.formats);
        out.extend(self.shapes.map(|s| s as u8));
        out.extend([self.topology, self.samples, self.has_depth.into(), self.whole.into(), self.test, self.mask]);
        out.extend(self.blend.iter().flat_map(|v| v.to_le_bytes()));
        out.extend([self.depth_write.into(), self.depth_test, self.cull, self.clockwise.into()]);
        out.extend(self.stencil.iter().flatten().flat_map(|v| v.to_le_bytes()));
        out.extend(self.stencil_masks);
        out.extend(self.bias.iter().flat_map(|v| v.to_le_bytes()));
    }

    fn read(b: &[u8; LENGTH]) -> Option<Self> {
        let long = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().expect("8"));
        let word = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().expect("4"));
        let short = |at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
        let mut shapes = [Shape::None; 16];
        for (to, &v) in shapes.iter_mut().zip(&b[32..48]) {
            *to = [Shape::None, Shape::Flat, Shape::Cube, Shape::Solid].get(usize::from(v)).copied()?;
        }
        Some(Self {
            vertex: long(0),
            fragment: long(8),
            formats: b[16..32].try_into().expect("16"),
            shapes,
            topology: b[48],
            samples: b[49],
            has_depth: b[50] != 0,
            whole: b[51] != 0,
            test: b[52],
            mask: b[53],
            blend: [word(54), word(58), word(62)],
            depth_write: b[66] != 0,
            depth_test: b[67],
            cull: b[68],
            clockwise: b[69] != 0,
            stencil: std::array::from_fn(|side| std::array::from_fn(|n| short(70 + side * 8 + n * 2))),
            stencil_masks: [b[86], b[87]],
            bias: [word(88), word(92)],
        })
    }
}

enum Program {
    Ready(wgpu::RenderPipeline),
    Coming,
    /// Something in it is not known.
    Never,
}

/// All that is needed to make one.
struct Order {
    key: Key,
    vertex: Arc<VertexProgram>,
    fragment: Vec<[u32; 4]>,
    layout: wgpu::PipelineLayout,
}

type Made = (Key, Result<wgpu::RenderPipeline, Vec<String>>);

/// Threads that make pipelines, which can take the driver tens of milliseconds each.
struct Makers {
    orders: Sender<Order>,
    done: Receiver<Made>,
}

impl Makers {
    fn new(device: &wgpu::Device, cache: Option<wgpu::PipelineCache>) -> Self {
        let (orders, waiting) = channel::<Order>();
        let (finished, done) = channel();
        let waiting = Arc::new(Mutex::new(waiting));
        // The game and its chip keep two cores to themselves.
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(2).max(1);
        for _ in 0..cores {
            let (device, cache, waiting, finished) = (device.clone(), cache.clone(), waiting.clone(), finished.clone());
            std::thread::spawn(move || {
                loop {
                    let next = waiting.lock().unwrap_or_else(PoisonError::into_inner).recv();
                    let Ok(o) = next else { return };
                    if finished.send((o.key, make(&device, &o, cache.as_ref()))).is_err() {
                        return;
                    }
                }
            });
        }
        Self { orders, done }
    }
}

fn make(
    device: &wgpu::Device,
    o: &Order,
    cache: Option<&wgpu::PipelineCache>,
) -> Result<wgpu::RenderPipeline, Vec<String>> {
    let f = shader::fragment_shader(&o.fragment, &o.key.shapes, o.key.whole, o.key.test.into());
    let mut missing = o.vertex.code.missing.clone();
    missing.extend(f.missing);
    if !missing.is_empty() {
        return Err(missing);
    }
    let vertex = module(device, shader::vertex_shader(&o.vertex.code, &o.key.formats));
    Ok(build(device, &o.key, &o.layout, &vertex, &module(device, f.code), cache))
}

type Layouts = HashMap<[Shape; 16], (wgpu::BindGroupLayout, wgpu::PipelineLayout)>;

pub struct Pipelines {
    pub base: wgpu::BindGroupLayout,
    pub smooth: wgpu::Sampler,
    pub copy: wgpu::RenderPipeline,
    shows: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    clears: HashMap<(u32, bool, bool, bool, u32), wgpu::RenderPipeline>,
    plain: wgpu::ShaderModule,
    plain_layout: wgpu::PipelineLayout,

    layouts: Layouts,
    vertices: HashMap<u64, Arc<VertexProgram>>,
    /// Words, and the texture units read.
    fragments: HashMap<u64, (Vec<[u32; 4]>, u16)>,
    made: HashMap<Key, Program>,
    makers: Makers,
    missing: Vec<String>,
    /// The driver's own work, kept as well.
    cache: Option<wgpu::PipelineCache>,
    user: PathBuf,
    /// Made since the file was last written.
    pub news: usize,
}

pub fn dimension(shape: Shape) -> wgpu::TextureViewDimension {
    match shape {
        Shape::Cube => wgpu::TextureViewDimension::Cube,
        Shape::Solid => wgpu::TextureViewDimension::D3,
        _ => wgpu::TextureViewDimension::D2,
    }
}

/// Bytes one vertex takes of an input, by its format register; 0 if it has no array.
pub fn bytes(format: u32) -> u32 {
    let count = format >> 4 & 15;
    match format & 15 {
        _ if count == 0 => 0,
        2 => count * 4,
        1 | 3 | 5 => count * 2,
        6 => 4,
        _ => count,
    }
}

/// Turns strips, fans, squares and the like into single triangles or lines, with vertex `least` as number 0.
pub fn expand(primitive: u32, sequence: &[u32], least: u32, out: &mut Vec<u32>) -> u8 {
    for run in sequence.split(|&n| n == RESTART) {
        let v = |n: usize| run[n] - least;
        let count = run.len();
        match primitive {
            3 | 4 => {
                out.extend((1..count).flat_map(|n| [v(n - 1), v(n)]));
                if primitive == 3 && count > 2 {
                    out.extend([v(count - 1), v(0)]);
                }
            }
            6 => out.extend(
                (2..count)
                    .flat_map(|n| if n % 2 == 0 { [v(n - 2), v(n - 1), v(n)] } else { [v(n - 1), v(n - 2), v(n)] }),
            ),
            7 | 10 => out.extend((2..count).flat_map(|n| [v(0), v(n - 1), v(n)])),
            8 => {
                out.extend((3..count).step_by(4).flat_map(|n| [v(n - 3), v(n - 2), v(n - 1), v(n - 3), v(n - 1), v(n)]))
            }
            9 => out.extend((3..count).step_by(2).flat_map(|n| [v(n - 3), v(n - 2), v(n), v(n - 3), v(n), v(n - 1)])),
            _ => out.extend((0..count).map(v)),
        }
    }
    let (topology, each) = match primitive {
        1 => (1, 1),
        2..=4 => (2, 2),
        _ => (3, 3),
    };
    out.truncate(out.len() / each * each);
    topology
}

fn comparison(n: u8) -> wgpu::CompareFunction {
    use wgpu::CompareFunction::*;
    [Never, Less, Equal, LessEqual, Greater, NotEqual, GreaterEqual, Always][n as usize & 7]
}

fn factor(v: u32) -> wgpu::BlendFactor {
    use wgpu::BlendFactor::*;
    match v & 0xFFFF {
        0 => Zero,
        0x300 => Src,
        0x301 => OneMinusSrc,
        0x302 => SrcAlpha,
        0x303 => OneMinusSrcAlpha,
        0x304 => DstAlpha,
        0x305 => OneMinusDstAlpha,
        0x306 => Dst,
        0x307 => OneMinusDst,
        0x308 => SrcAlphaSaturated,
        0x8001 | 0x8003 => Constant,
        0x8002 | 0x8004 => OneMinusConstant,
        _ => One,
    }
}

fn together(source: u32, target: u32, how: u32) -> wgpu::BlendComponent {
    use wgpu::BlendOperation::*;
    let operation = match how & 0xFFFF {
        0x8007 => Min,
        0x8008 => Max,
        0x800A => Subtract,
        0x800B => ReverseSubtract,
        _ => Add,
    };
    if matches!(operation, Min | Max) {
        return wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation,
        };
    }
    wgpu::BlendComponent { src_factor: factor(source), dst_factor: factor(target), operation }
}

fn stencil(side: [u16; 4]) -> wgpu::StencilFaceState {
    use wgpu::StencilOperation::*;
    if side[0] == 0 {
        return wgpu::StencilFaceState::IGNORE;
    }
    let operation = |v: u16| match v {
        0 => Zero,
        0x150A => Invert,
        0x1E01 => Replace,
        0x1E02 => IncrementClamp,
        0x1E03 => DecrementClamp,
        0x8507 => IncrementWrap,
        0x8508 => DecrementWrap,
        _ => Keep,
    };
    wgpu::StencilFaceState {
        compare: comparison(side[0] as u8),
        fail_op: operation(side[1]),
        depth_fail_op: operation(side[2]),
        pass_op: operation(side[3]),
    }
}

/// Copies a rectangle, or fills it with one colour.
const PLAIN: &str = "
@group(1) @binding(0) var t0: texture_2d<f32>;
@group(1) @binding(1) var s0: sampler;
@vertex fn corner(@builtin(vertex_index) n: u32) -> Between {
    var at = array(vec2f(0, 0), vec2f(1, 0), vec2f(0, 1), vec2f(0, 1), vec2f(1, 0), vec2f(1, 1));
    var b: Between;
    b.p = vec4f(at[n] * d.scale.xy + d.offset.xy, d.offset.z, 1.0);
    b.t0 = vec4f(at[n] * d.inputs[0].xy + d.inputs[0].zw, 0.0, 0.0);
    return b;
}
@fragment fn copy(b: Between) -> @location(0) vec4f { return textureSampleLevel(t0, s0, b.t0.xy, 0.0); }
@fragment fn show(b: Between) -> @location(0) vec4f {
    return vec4f(textureSampleLevel(t0, s0, b.t0.xy, 0.0).rgb, 1.0);
}
@fragment fn fill(b: Between) -> @location(0) vec4f { return d.inputs[1]; }
";

const FILE: &[u8; 8] = b"FODSHAD1";

impl Pipelines {
    pub fn new(device: &wgpu::Device, cached: bool, shown: wgpu::TextureFormat, user: PathBuf) -> Self {
        let buffer = |binding, ty, dynamic| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: dynamic, min_binding_size: None },
            count: None,
        };
        let base = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                buffer(0, wgpu::BufferBindingType::Uniform, true),
                buffer(1, wgpu::BufferBindingType::Uniform, true),
                buffer(2, wgpu::BufferBindingType::Uniform, true),
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::VERTEX,
                    ..buffer(3, wgpu::BufferBindingType::Storage { read_only: true }, false)
                },
            ],
        });
        let mut layouts = Layouts::new();
        let mut one = [Shape::None; 16];
        one[0] = Shape::Flat;
        let plain_layout = add_layout(&mut layouts, device, &base, &one).1.clone();
        let plain = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plain"),
            source: wgpu::ShaderSource::Wgsl(format!("{}{PLAIN}", shader::COMMON).into()),
        });
        let copy = simple(device, &plain_layout, &plain, "copy", COLOR, 1, wgpu::ColorWrites::ALL, None);
        let path = user.join("driver.bin");
        // SAFETY: the driver checks what we give it, and it is only ever what it gave us.
        let cache = cached.then(|| unsafe {
            device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                label: None,
                data: std::fs::read(&path).ok().as_deref(),
                fallback: true,
            })
        });
        let mut p = Self {
            base,
            smooth: device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            copy,
            shows: HashMap::new(),
            clears: HashMap::new(),
            plain,
            plain_layout,
            layouts,
            vertices: HashMap::new(),
            fragments: HashMap::new(),
            made: HashMap::new(),
            makers: Makers::new(device, cache.clone()),
            missing: Vec::new(),
            cache,
            user,
            news: 0,
        };
        p.show(device, shown);
        p.prepare(device);
        p
    }

    pub fn show(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
        let make = || simple(device, &self.plain_layout, &self.plain, "show", format, 1, wgpu::ColorWrites::ALL, None);
        self.shows.entry(format).or_insert_with(make).clone()
    }

    /// Fills a rectangle: the colours of `colors`, depth and stencil.
    pub fn clear(
        &mut self,
        device: &wgpu::Device,
        colors: u32,
        z: bool,
        s: bool,
        has_depth: bool,
        samples: u32,
    ) -> wgpu::RenderPipeline {
        let make = || {
            let face = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op: if s { wgpu::StencilOperation::Replace } else { wgpu::StencilOperation::Keep },
            };
            let depth = has_depth.then(|| wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(z),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: wgpu::StencilState { front: face, back: face, read_mask: 0xFF, write_mask: 0xFF },
                bias: Default::default(),
            });
            let mask = wgpu::ColorWrites::from_bits_truncate(colors);
            simple(device, &self.plain_layout, &self.plain, "fill", COLOR, samples, mask, depth)
        };
        self.clears.entry((colors, z, s, has_depth, samples)).or_insert_with(make).clone()
    }

    pub fn layout(
        &mut self,
        device: &wgpu::Device,
        shapes: &[Shape; 16],
    ) -> &(wgpu::BindGroupLayout, wgpu::PipelineLayout) {
        add_layout(&mut self.layouts, device, &self.base, shapes)
    }

    pub fn vertex_program(&mut self, program: &[u32; 2048], start: usize) -> Arc<VertexProgram> {
        let words = shader::vertex_program(program, start);
        self.add_vertex(xxhash_rust::xxh3::xxh3_64(bytemuck::cast_slice(&words)), &words)
    }

    fn add_vertex(&mut self, hash: u64, words: &[u32]) -> Arc<VertexProgram> {
        let make = || Arc::new(VertexProgram { hash, words: words.to_vec(), code: shader::vertex(words) });
        self.vertices.entry(hash).or_insert_with(make).clone()
    }

    /// Remembers the program and gives the texture units it reads.
    pub fn fragment_program(&mut self, f: &shader::Fragment) -> u16 {
        if let Some(p) = self.fragments.get(&f.hash) {
            return p.1;
        }
        let units = shader::fragment_shader(&f.words, &[Shape::Flat; 16], false, 7).units;
        self.fragments.insert(f.hash, (f.words.clone(), units));
        units
    }

    /// The pipeline for `key`; nothing while it is still being made, which must not hold up the picture; or else what
    /// stands in its way, said once.
    pub fn get(&mut self, device: &wgpu::Device, key: &Key) -> Result<Option<wgpu::RenderPipeline>, Vec<String>> {
        match self.made.get(key) {
            Some(Program::Ready(p)) => return Ok(Some(p.clone())),
            Some(Program::Never) => return Err(Vec::new()),
            Some(Program::Coming) => {}
            None => {
                self.news += 1;
                self.made.insert(*key, Program::Coming);
                let order = self.order(device, *key).expect("both programs were just seen");
                self.makers.orders.send(order).expect("the makers never stop");
            }
        }
        self.collect();
        match self.made.get(key) {
            Some(Program::Ready(p)) => Ok(Some(p.clone())),
            Some(Program::Never) => Err(std::mem::take(&mut self.missing)),
            _ => Ok(None),
        }
    }

    /// Takes in what the makers finished.
    fn collect(&mut self) {
        for (key, p) in self.makers.done.try_iter() {
            let p = match p {
                Ok(p) => Program::Ready(p),
                Err(missing) => {
                    self.missing.extend(missing);
                    Program::Never
                }
            };
            self.made.insert(key, p);
        }
    }

    fn order(&mut self, device: &wgpu::Device, key: Key) -> Option<Order> {
        Some(Order {
            key,
            vertex: self.vertices.get(&key.vertex)?.clone(),
            fragment: self.fragments.get(&key.fragment)?.0.clone(),
            layout: add_layout(&mut self.layouts, device, &self.base, &key.shapes).1.clone(),
        })
    }

    /// Makes what was needed the last times, before the game begins.
    fn prepare(&mut self, device: &wgpu::Device) {
        let Some(keys) = self.load() else { return };
        let start = std::time::Instant::now();
        let mut count = 0;
        for key in keys {
            if let Some(order) = self.order(device, key) {
                self.makers.orders.send(order).expect("the makers never stop");
                count += 1;
            }
        }
        for (key, p) in self.makers.done.iter().take(count) {
            if let Ok(p) = p {
                self.made.insert(key, Program::Ready(p));
            }
        }
        report::log(&format!("graphics: {count} programs made in {:.1?}", start.elapsed()));
    }

    fn load(&mut self) -> Option<Vec<Key>> {
        let bytes = std::fs::read(self.user.join("shaders.bin")).ok()?;
        let mut b = bytes.strip_prefix(FILE)?;
        fn word(b: &mut &[u8]) -> Option<usize> {
            let (n, rest) = b.split_first_chunk::<4>()?;
            *b = rest;
            Some(u32::from_le_bytes(*n) as usize)
        }
        fn words(b: &mut &[u8]) -> Option<Vec<u32>> {
            let n = word(b)?;
            let (all, rest) = b.split_at_checked(n.checked_mul(4)?)?;
            *b = rest;
            Some(all.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect())
        }
        for _ in 0..word(&mut b)? {
            let w = words(&mut b)?;
            if w.len() % 4 != 1 {
                return None;
            }
            self.add_vertex(xxhash_rust::xxh3::xxh3_64(bytemuck::cast_slice(&w)), &w);
        }
        for _ in 0..word(&mut b)? {
            let (hash, rest) = b.split_first_chunk::<8>()?;
            b = rest;
            let w = words(&mut b)?;
            let f = shader::Fragment {
                hash: u64::from_le_bytes(*hash),
                words: w.as_chunks::<4>().0.to_vec(),
                constants: Vec::new(),
            };
            self.fragment_program(&f);
        }
        let mut keys = Vec::new();
        for _ in 0..word(&mut b)? {
            let (k, rest) = b.split_first_chunk::<LENGTH>()?;
            b = rest;
            keys.push(Key::read(k)?);
        }
        Some(keys)
    }

    /// Writes down what was made since the last time.
    pub fn keep(&mut self) {
        if std::mem::take(&mut self.news) == 0 {
            return;
        }
        let mut out = FILE.to_vec();
        let count = |out: &mut Vec<u8>, n: usize| out.extend((n as u32).to_le_bytes());
        count(&mut out, self.vertices.len());
        for v in self.vertices.values() {
            count(&mut out, v.words.len());
            out.extend(v.words.iter().flat_map(|w| w.to_le_bytes()));
        }
        count(&mut out, self.fragments.len());
        for (hash, (words, _)) in &self.fragments {
            out.extend(hash.to_le_bytes());
            count(&mut out, words.len() * 4);
            out.extend(words.iter().flatten().flat_map(|w| w.to_le_bytes()));
        }
        let made: Vec<_> = self.made.iter().filter(|(_, p)| !matches!(p, Program::Never)).map(|(k, _)| k).collect();
        count(&mut out, made.len());
        made.iter().for_each(|k| k.write(&mut out));
        // The disk may be slow, and the driver's part large: not on the thread that draws.
        let (cache, user) = (self.cache.clone(), self.user.clone());
        std::thread::spawn(move || {
            let write = |name: &str, bytes: &[u8]| {
                let part = user.join(format!("{name}.part"));
                std::fs::create_dir_all(&user)
                    .and_then(|()| std::fs::write(&part, bytes))
                    .and_then(|()| std::fs::rename(&part, user.join(name)))
            };
            let mut done = write("shaders.bin", &out);
            if let Some(b) = cache.and_then(|c| c.get_data()) {
                done = done.and(write("driver.bin", &b));
            }
            if let Err(e) = done {
                report::log(&format!("the graphics programs could not be kept: {e}"));
            }
        });
    }
}

fn module(device: &wgpu::Device, code: String) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(code.into()),
    })
}

fn add_layout<'a>(
    layouts: &'a mut Layouts,
    device: &wgpu::Device,
    base: &wgpu::BindGroupLayout,
    shapes: &[Shape; 16],
) -> &'a (wgpu::BindGroupLayout, wgpu::PipelineLayout) {
    layouts.entry(*shapes).or_insert_with(|| {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let entries: Vec<_> = (0..16)
            .filter(|&n| shapes[n as usize] != Shape::None)
            .flat_map(|n| {
                let texture = wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: dimension(shapes[n as usize]),
                    multisampled: false,
                };
                let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
                [entry(n * 2, texture), entry(n * 2 + 1, sampler)]
            })
            .collect();
        let own = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &entries });
        let all = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(base), Some(&own)],
            immediate_size: 0,
        });
        (own, all)
    })
}

/// One that copies or fills a rectangle.
#[allow(clippy::too_many_arguments)]
fn simple(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    what: &str,
    format: wgpu::TextureFormat,
    samples: u32,
    mask: wgpu::ColorWrites,
    depth: Option<wgpu::DepthStencilState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(what),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("corner"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: depth,
        multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(what),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: mask })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn build(
    device: &wgpu::Device,
    k: &Key,
    layout: &wgpu::PipelineLayout,
    vertex: &wgpu::ShaderModule,
    fragment: &wgpu::ShaderModule,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
    let depth_stencil = k.has_depth.then(|| wgpu::DepthStencilState {
        format: DEPTH,
        depth_write_enabled: Some(k.depth_write),
        depth_compare: Some(comparison(k.depth_test)),
        stencil: wgpu::StencilState {
            front: stencil(k.stencil[0]),
            back: stencil(k.stencil[1]),
            read_mask: k.stencil_masks[0].into(),
            write_mask: k.stencil_masks[1].into(),
        },
        bias: wgpu::DepthBiasState {
            constant: if k.topology == 3 { f32::from_bits(k.bias[1]) as i32 } else { 0 },
            slope_scale: if k.topology == 3 { f32::from_bits(k.bias[0]) } else { 0.0 },
            clamp: 0.0,
        },
    });
    let blend = (k.blend != [0; 3]).then(|| wgpu::BlendState {
        color: together(k.blend[0], k.blend[1], k.blend[2]),
        alpha: together(k.blend[0] >> 16, k.blend[1] >> 16, k.blend[2] >> 16),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: vertex,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: match k.topology {
                1 => wgpu::PrimitiveTopology::PointList,
                2 => wgpu::PrimitiveTopology::LineList,
                _ => wgpu::PrimitiveTopology::TriangleList,
            },
            front_face: if k.clockwise { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
            cull_mode: [None, Some(wgpu::Face::Front), Some(wgpu::Face::Back)][k.cull as usize % 3],
            ..Default::default()
        },
        depth_stencil,
        multisample: wgpu::MultisampleState { count: k.samples.into(), ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module: fragment,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: COLOR,
                blend,
                write_mask: wgpu::ColorWrites::from_bits_truncate(k.mask.into()),
            })],
        }),
        multiview_mask: None,
        cache,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_becomes_triangles_or_lines() {
        let go = |primitive, count: u32| {
            let mut out = Vec::new();
            let t = expand(primitive, &(10..10 + count).collect::<Vec<_>>(), 10, &mut out);
            (t, out)
        };
        assert_eq!(go(5, 7), (3, vec![0, 1, 2, 3, 4, 5]));
        assert_eq!(go(6, 4), (3, vec![0, 1, 2, 2, 1, 3]));
        assert_eq!(go(7, 4), (3, vec![0, 1, 2, 0, 2, 3]));
        assert_eq!(go(8, 5), (3, vec![0, 1, 2, 0, 2, 3]));
        assert_eq!(go(9, 4), (3, vec![0, 1, 3, 0, 3, 2]));
        assert_eq!(go(3, 3), (2, vec![0, 1, 1, 2, 2, 0]));
        let mut out = Vec::new();
        expand(6, &[1, 2, 3, RESTART, 4, 5, 6], 1, &mut out);
        assert_eq!(out, [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn keys_come_back_from_the_file() {
        let mut shapes = [Shape::None; 16];
        shapes[3] = Shape::Cube;
        let k = Key {
            vertex: 1,
            fragment: 2,
            formats: std::array::from_fn(|n| n as u8),
            shapes,
            topology: 3,
            samples: 4,
            has_depth: true,
            whole: true,
            test: 6,
            mask: 15,
            blend: [7, 8, 9],
            depth_write: true,
            depth_test: 3,
            cull: 2,
            clockwise: true,
            stencil: [[1, 2, 3, 4], [5, 6, 7, 8]],
            stencil_masks: [9, 10],
            bias: [11, 12],
        };
        let mut out = Vec::new();
        k.write(&mut out);
        assert_eq!(Key::read(out.as_slice().try_into().unwrap()), Some(k));
    }
}
