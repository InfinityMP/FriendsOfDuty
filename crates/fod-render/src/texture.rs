//! Textures as the chip's registers describe them, and their contents as a graphics card of today takes them.

use crate::shader::Shape;
use fod_runtime::gcm::{State, address};
use wgpu::ComponentSwizzle as C;
use wgpu::TextureFormat as F;

/// A texture in the game's memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Texture {
    pub address: u32,
    pub format: u8,
    /// In the chip's own order, where near points lie near in memory, instead of line by line.
    pub swizzled: bool,
    pub cube: bool,
    pub dimension: u8,
    pub levels: u8,
    pub width: u16,
    pub height: u16,
    pub depth: u16,
    pub pitch: u32,
    /// Which part goes where: the chip's own register value.
    pub remap: u16,
}

/// One picture of a texture: where it is in memory, and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    pub level: u32,
    pub layer: u32,
    pub offset: usize,
    pub pitch: usize,
    pub width: usize,
    pub height: usize,
    pub depth: usize,
}

struct Kind {
    host: F,
    /// Bytes of a point, or of a block of 4 by 4.
    size: usize,
    block: bool,
    /// Where alpha, red, green and blue are in the host's texture.
    parts: [C; 4],
}

const PLAIN: [C; 4] = [C::A, C::R, C::G, C::B];

fn kind(format: u8) -> Option<Kind> {
    let k = |host, size, block, parts| Some(Kind { host, size, block, parts });
    match format {
        0x81 => k(F::R8Unorm, 1, false, [C::One, C::R, C::R, C::R]),
        0x82 | 0x83 | 0x84 | 0x97 | 0x9D => k(F::Rgba8Unorm, 2, false, PLAIN), // made into four bytes
        0x85 | 0x9E => k(F::Rgba8Unorm, 4, false, [C::R, C::G, C::B, C::A]),   // as it lies: A, R, G, B
        0x86 => k(F::Bc1RgbaUnorm, 8, true, PLAIN),
        0x87 => k(F::Bc2RgbaUnorm, 16, true, PLAIN),
        0x88 => k(F::Bc3RgbaUnorm, 16, true, PLAIN),
        0x8B => k(F::Rg8Unorm, 2, false, [C::R, C::G, C::R, C::G]), // as it lies: G, B
        _ => None,
    }
}

impl Texture {
    /// What texture unit `n` is set to; `None` if it is off.
    pub fn of(s: &State, n: u32) -> Option<Self> {
        let get = |r: u32| s.get(0x1A00 + n * 32 + r);
        if get(0x0C) >> 31 == 0 {
            return None;
        }
        let (format, size, second) = (get(4), get(0x18), s.get(0x1840 + n * 4));
        Some(Self {
            address: address((format & 3) - u32::from(format & 3 != 0), get(0))?,
            format: (format >> 8) as u8 & 0x9F,
            swizzled: format >> 8 & 0x20 == 0,
            cube: format & 4 != 0,
            dimension: (format >> 4 & 15) as u8,
            levels: (format >> 16).clamp(1, 13) as u8,
            width: (size >> 16).max(1) as u16,
            height: (size as u16).max(1),
            depth: ((second >> 20) as u16).max(1),
            pitch: second & 0xF_FFFF,
            remap: get(0x10) as u16,
        })
    }

    /// Whether the coordinates count points instead of running from 0 to 1.
    pub fn in_points(s: &State, n: u32) -> bool {
        s.get(0x1A04 + n * 32) >> 8 & 0x40 != 0
    }

    pub fn shape(&self) -> Shape {
        match (self.cube, self.dimension) {
            (true, _) => Shape::Cube,
            (_, 3) => Shape::Solid,
            _ => Shape::Flat,
        }
    }

    pub fn known(&self) -> bool {
        kind(self.format).is_some()
    }

    pub fn host_format(&self) -> F {
        kind(self.format).map_or(F::Rgba8Unorm, |k| k.host)
    }

    /// How the shader gets to see the parts, after the game's own rearranging. `drawn` is for a texture we drew into
    /// ourselves, which has its parts in the host's order.
    pub fn swizzle(&self, drawn: bool) -> wgpu::TextureComponentSwizzle {
        let parts = if drawn { PLAIN } else { kind(self.format).map_or(PLAIN, |k| k.parts) };
        let part = |n: u32| match self.remap >> (8 + n * 2) & 3 {
            0 => C::Zero,
            1 => C::One,
            _ => parts[(self.remap >> (n * 2) & 3) as usize],
        };
        wgpu::TextureComponentSwizzle { a: part(0), r: part(1), g: part(2), b: part(3) }
    }

    /// Every picture of the texture, and the number of bytes all take.
    pub fn pictures(&self) -> (Vec<Picture>, usize) {
        let Some(k) = kind(self.format) else { return (Vec::new(), 0) };
        let (mut out, mut at) = (Vec::new(), 0usize);
        let layers = if self.cube { 6 } else { 1 };
        let depth = if self.dimension == 3 { usize::from(self.depth) } else { 1 };
        for layer in 0..layers {
            if layer > 0 {
                at = at.next_multiple_of(128);
            }
            for level in 0..u32::from(self.levels) {
                let size = |n: u16| (usize::from(n) >> level).max(1);
                let (width, height) = (size(self.width), size(self.height));
                let (columns, rows) = if k.block { (width.div_ceil(4), height.div_ceil(4)) } else { (width, height) };
                let pitch = if self.swizzled || self.pitch == 0 { columns * k.size } else { self.pitch as usize };
                let depth = (depth >> level).max(1);
                out.push(Picture { level, layer, offset: at, pitch, width, height, depth });
                at += pitch * rows * depth;
            }
        }
        (out, at)
    }

    /// A picture's points as the host wants them, line by line without gaps, and the length of a line.
    pub fn contents(&self, memory: &[u8], p: &Picture) -> (Vec<u8>, u32) {
        let k = kind(self.format).expect("asked before");
        let (columns, rows) = if k.block { (p.width.div_ceil(4), p.height.div_ceil(4)) } else { (p.width, p.height) };
        let line = columns * k.size;
        let mut out = vec![0; line * rows * p.depth];
        let from = &memory[p.offset..];
        if self.swizzled && !k.block {
            let order = Order::new(p.width, p.height, p.depth);
            for (n, to) in out.chunks_exact_mut(k.size).enumerate() {
                let (x, y, z) = (n % p.width, n / p.width % p.height, n / p.width / p.height);
                let at = order.place(x, y, z) * k.size;
                if let Some(b) = from.get(at..at + k.size) {
                    to.copy_from_slice(b);
                }
            }
        } else {
            for (n, to) in out.chunks_exact_mut(line).enumerate() {
                if let Some(b) = from.get(n * p.pitch..n * p.pitch + line) {
                    to.copy_from_slice(b);
                }
            }
        }
        if k.size == 2 && k.host == F::Rgba8Unorm {
            let wide = out.as_chunks::<2>().0.iter().flat_map(|&b| widen(self.format, u16::from_be_bytes(b))).collect();
            return (wide, columns as u32 * 4);
        }
        (out, line as u32)
    }
}

/// Red, green, blue and alpha of a point of 16 bits.
fn widen(format: u8, v: u16) -> [u8; 4] {
    let part = |at: u32, n: u32| {
        let most = (1u32 << n) - 1;
        ((u32::from(v) >> at & most) * 255 / most) as u8
    };
    match format {
        0x82 => [part(10, 5), part(5, 5), part(0, 5), part(15, 1)],
        0x83 => [part(8, 4), part(4, 4), part(0, 4), part(12, 4)],
        0x84 => [part(11, 5), part(5, 6), part(0, 5), 255],
        0x97 => [part(11, 5), part(6, 5), part(1, 5), part(0, 1)],
        _ => [part(10, 5), part(5, 5), part(0, 5), 255],
    }
}

/// The chip's own order: the bits of x, y and z take turns, from the lowest, for as long as each has any.
pub struct Order {
    bits: [Vec<u32>; 3],
}

impl Order {
    pub fn new(width: usize, height: usize, depth: usize) -> Self {
        let sizes = [width, height, depth].map(|n| n.next_power_of_two().trailing_zeros());
        let mut bits = [const { Vec::new() }; 3];
        let mut at = 0;
        for n in 0..16 {
            for (axis, &size) in sizes.iter().enumerate() {
                if n < size {
                    bits[axis].push(at);
                    at += 1;
                }
            }
        }
        Self { bits }
    }

    pub fn place(&self, x: usize, y: usize, z: usize) -> usize {
        let spread = |v: usize, to: &[u32]| to.iter().enumerate().fold(0, |sum, (n, &at)| sum | (v >> n & 1) << at);
        spread(x, &self.bits[0]) | spread(y, &self.bits[1]) | spread(z, &self.bits[2])
    }
}

/// How unit `n` samples: the host's sampler, and what is added to the level.
pub fn sampler(s: &State, n: u32, levels: u8) -> (Sampler, f32) {
    let get = |r: u32| s.get(0x1A00 + n * 32 + r);
    let (wrap, control, filter) = (get(8), get(0x0C), get(0x14));
    let mode = |at: u32| (wrap >> at & 15) as u8;
    let small = (filter >> 16 & 7) as u8;
    let bias = ((filter & 0x1FFF) << 19) as i32 >> 19;
    let level = |v: u32| (v & 0xFFF) as u16;
    let sampler = Sampler {
        wrap: [mode(0), mode(8), mode(16)],
        small,
        large: (filter >> 24 & 7) as u8,
        least: level(control >> 19),
        most: if small < 3 || levels < 2 { 0 } else { level(control >> 7) },
        anisotropy: [1, 2, 4, 6, 8, 10, 12, 16][(control >> 4 & 7) as usize],
    };
    (sampler, bias as f32 / 256.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sampler {
    wrap: [u8; 3],
    small: u8,
    large: u8,
    /// Levels, in 256ths.
    least: u16,
    most: u16,
    anisotropy: u16,
}

impl Sampler {
    pub fn make(&self, device: &wgpu::Device) -> wgpu::Sampler {
        use wgpu::{AddressMode as A, FilterMode as M, MipmapFilterMode as P};
        let mode = |n: u8| match n {
            1 => A::Repeat,
            2 | 6..=8 => A::MirrorRepeat,
            _ => A::ClampToEdge,
        };
        let smooth = |yes: bool| if yes { M::Linear } else { M::Nearest };
        let (large, small) = (self.large != 1, matches!(self.small, 2 | 4 | 6 | 7));
        let between = matches!(self.small, 5 | 6);
        // A card only takes more than one sample if all is smooth.
        let anisotropy = if large && small && between { self.anisotropy } else { 1 };
        let least = f32::from(self.least) / 256.0;
        device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: mode(self.wrap[0]),
            address_mode_v: mode(self.wrap[1]),
            address_mode_w: mode(self.wrap[2]),
            mag_filter: smooth(large),
            min_filter: smooth(small),
            mipmap_filter: if between { P::Linear } else { P::Nearest },
            lod_min_clamp: least,
            lod_max_clamp: (f32::from(self.most) / 256.0).max(least),
            anisotropy_clamp: anisotropy,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(format: u8, width: u16, height: u16, levels: u8) -> Texture {
        Texture {
            address: 0,
            format,
            swizzled: true,
            cube: false,
            dimension: 2,
            levels,
            width,
            height,
            depth: 1,
            pitch: 0,
            remap: 0xAAE4,
        }
    }

    #[test]
    fn the_chips_order() {
        let o = Order::new(8, 2, 1);
        let line = |y| (0..8).map(|x| o.place(x, y, 0)).collect::<Vec<_>>();
        assert_eq!(line(0), [0, 1, 4, 5, 8, 9, 12, 13]);
        assert_eq!(line(1), [2, 3, 6, 7, 10, 11, 14, 15]);
        // Every place once, for any shape.
        let o = Order::new(4, 16, 2);
        let mut all: Vec<_> = (0..128).map(|n| o.place(n % 4, n / 4 % 16, n / 64)).collect();
        all.sort_unstable();
        assert_eq!(all, (0..128).collect::<Vec<_>>());
    }

    #[test]
    fn small_levels_of_blocks_take_a_whole_block() {
        let (p, size) = texture(0x88, 16, 8, 5).pictures();
        assert_eq!(p.iter().map(|p| p.offset).collect::<Vec<_>>(), [0, 128, 160, 176, 192]);
        assert_eq!(size, 208);
    }

    #[test]
    fn points_of_two_bytes() {
        let mut t = texture(0x84, 2, 1, 1);
        t.swizzled = false;
        let memory = [0xF8, 0x00, 0x07, 0xE0];
        assert_eq!(t.contents(&memory, &t.pictures().0[0]), (vec![255, 0, 0, 255, 0, 255, 0, 255], 8));
        assert_eq!(widen(0x83, 0x8421), [0x44, 0x22, 0x11, 0x88]);
    }

    #[test]
    fn parts_go_where_the_game_wants() {
        let t = texture(0x85, 1, 1, 1);
        // As it lies: alpha first.
        assert_eq!(t.swizzle(false), wgpu::TextureComponentSwizzle { r: C::G, g: C::B, b: C::A, a: C::R });
        assert_eq!(t.swizzle(true), wgpu::TextureComponentSwizzle { r: C::R, g: C::G, b: C::B, a: C::A });
        // Alpha from blue, the others one.
        let t = Texture { remap: 0b01_01_01_10_00_00_00_11, ..texture(0x81, 1, 1, 1) };
        assert_eq!(t.swizzle(false), wgpu::TextureComponentSwizzle { r: C::One, g: C::One, b: C::One, a: C::R });
    }
}
