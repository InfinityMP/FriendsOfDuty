//! Drawing: a picture behind, our shapes over it, and what the mouse can point at.

use fod_overlay::letters::{self, Weight};
use fod_overlay::shape::{Color, Shape};

/// Everything is laid out on a picture this size, then made to fit the window.
pub const WIDE: f32 = 1280.0;
pub const HIGH: f32 = 720.0;

/// A picture read from a file: red, green, blue and alpha for each point.
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Picture {
    /// Reads a PNG. Ours are built in, so a fault here is ours and not the player's.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().map_err(|e| e.to_string())?;
        let mut raw = vec![0; reader.output_buffer_size().ok_or("a picture too large to read")?];
        let info = reader.next_frame(&mut raw).map_err(|e| e.to_string())?;
        let (width, height) = (info.width as usize, info.height as usize);
        let pixels = match info.color_type {
            png::ColorType::Rgba => raw,
            png::ColorType::Rgb => raw.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
            png::ColorType::Grayscale => raw.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
            other => return Err(format!("a picture of a kind we do not read: {other:?}")),
        };
        Ok(Self { width, height, pixels })
    }

    /// The colour at a place given from 0 to 1, taking the nearest point.
    fn at(&self, u: f32, v: f32) -> [u8; 4] {
        let x = ((u * self.width as f32) as usize).min(self.width.saturating_sub(1));
        let y = ((v * self.height as f32) as usize).min(self.height.saturating_sub(1));
        let n = (y * self.width + x) * 4;
        self.pixels.get(n..n + 4).map_or([0, 0, 0, 255], |p| [p[0], p[1], p[2], p[3]])
    }

    /// Draws this picture into `out` at a place given on the layout picture, keeping its shape.
    pub fn stamp(&self, out: &mut [u8], width: usize, height: usize, spot: Spot) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        let much = (width as f32 / WIDE).min(height as f32 / HIGH);
        let by = [(width as f32 - WIDE * much) / 2.0, (height as f32 - HIGH * much) / 2.0];
        let fit = (spot[2] / self.width as f32).min(spot[3] / self.height as f32);
        let (shown, tall) = (self.width as f32 * fit, self.height as f32 * fit);
        let left = (spot[0] + (spot[2] - shown) / 2.0) * much + by[0];
        let top = (spot[1] + (spot[3] - tall) / 2.0) * much + by[1];
        let (shown, tall) = (shown * much, tall * much);
        for y in (top.max(0.0) as usize)..((top + tall).ceil().max(0.0) as usize).min(height) {
            for x in (left.max(0.0) as usize)..((left + shown).ceil().max(0.0) as usize).min(width) {
                let c = self.at((x as f32 - left) / shown, (y as f32 - top) / tall);
                let a = f32::from(c[3]) / 255.0;
                let n = (y * width + x) * 4;
                for k in 0..3 {
                    out[n + k] = (f32::from(c[k]) * a + f32::from(out[n + k]) * (1.0 - a)) as u8;
                }
            }
        }
    }

    /// Fills a picture of this size, keeping its shape and cutting off what does not fit.
    pub fn filling(&self, width: usize, height: usize, dim: f32) -> Vec<u8> {
        let mut out = vec![0u8; width * height * 4];
        if self.width == 0 || self.height == 0 || width == 0 || height == 0 {
            return out;
        }
        let (w, h) = (width as f32, height as f32);
        let much = (w / self.width as f32).max(h / self.height as f32);
        let (shown, tall) = (self.width as f32 * much, self.height as f32 * much);
        let (left, top) = ((w - shown) / 2.0, (h - tall) / 2.0);
        for y in 0..height {
            for x in 0..width {
                let c = self.at((x as f32 - left) / shown, (y as f32 - top) / tall);
                let n = (y * width + x) * 4;
                for k in 0..3 {
                    out[n + k] = (f32::from(c[k]) * dim) as u8;
                }
                out[n + 3] = 255;
            }
        }
        out
    }
}

/// Where something stands on the layout picture: left, top, width, height.
pub type Spot = [f32; 4];

pub fn inside(spot: Spot, p: [f32; 2]) -> bool {
    p[0] >= spot[0] && p[0] < spot[0] + spot[2] && p[1] >= spot[1] && p[1] < spot[1] + spot[3]
}

/// Collects shapes on the layout picture, and remembers what can be pointed at.
pub struct Painter<T> {
    pub shapes: Vec<Shape>,
    pub spots: Vec<(Spot, T)>,
}

impl<T> Default for Painter<T> {
    fn default() -> Self {
        Self { shapes: Vec::new(), spots: Vec::new() }
    }
}

impl<T> Painter<T> {
    pub fn add(&mut self, s: Shape) {
        self.shapes.push(s);
    }

    pub fn text(&mut self, text: &str, at: [f32; 2], size: f32, weight: Weight, color: Color) {
        letters::write(&mut self.shapes, text, at, size, weight, color);
    }

    /// Text whose middle is at `x`.
    pub fn middle(&mut self, text: &str, x: f32, y: f32, size: f32, weight: Weight, color: Color) {
        let wide = letters::width(text, size);
        self.text(text, [x - wide / 2.0, y], size, weight, color);
    }

    /// Text whose right end is at `x`.
    pub fn right(&mut self, text: &str, x: f32, y: f32, size: f32, weight: Weight, color: Color) {
        let wide = letters::width(text, size);
        self.text(text, [x - wide, y], size, weight, color);
    }

    /// Says that this part of the picture stands for `what`.
    pub fn spot(&mut self, spot: Spot, what: T) {
        self.spots.push((spot, what));
    }

    /// What the mouse is on.
    pub fn under(&self, p: [f32; 2]) -> Option<&T>
    where
        T: PartialEq,
    {
        self.spots.iter().rev().find(|(s, _)| inside(*s, p)).map(|(_, w)| w)
    }

    /// Draws everything onto a picture of this size, over `behind` if there is one.
    pub fn picture(&self, width: usize, height: usize, behind: Option<&[u8]>) -> Vec<u8> {
        let much = (width as f32 / WIDE).min(height as f32 / HIGH);
        let by = [(width as f32 - WIDE * much) / 2.0, (height as f32 - HIGH * much) / 2.0];
        let placed: Vec<Shape> = self.shapes.iter().map(|s| s.placed(much, by)).collect();
        let over = fod_overlay::shape::picture(&placed, width, height);
        let mut out = behind.map_or_else(|| vec![0u8; width * height * 4], <[u8]>::to_vec);
        out.resize(width * height * 4, 0);
        for n in (0..width * height * 4).step_by(4) {
            let a = f32::from(over[n + 3]) / 255.0;
            for k in 0..3 {
                out[n + k] = (f32::from(over[n + k]) * a + f32::from(out[n + k]) * (1.0 - a)) as u8;
            }
            out[n + 3] = 255;
        }
        out
    }

    /// Where a point of the window falls on the layout picture.
    pub fn place(window: [u32; 2], p: [f64; 2]) -> [f32; 2] {
        let (w, h) = (window[0].max(1) as f32, window[1].max(1) as f32);
        let much = (w / WIDE).min(h / HIGH);
        let by = [(w - WIDE * much) / 2.0, (h - HIGH * much) / 2.0];
        [(p[0] as f32 - by[0]) / much, (p[1] as f32 - by[1]) / much]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fod_overlay::shape::SIGNAL;

    #[test]
    fn a_point_of_the_window_lands_where_it_looks() {
        // A window twice as wide as the layout: black bars left and right.
        let window = [2560, 720];
        let middle = Painter::<()>::place(window, [1280.0, 360.0]);
        assert!((middle[0] - WIDE / 2.0).abs() < 0.01 && (middle[1] - HIGH / 2.0).abs() < 0.01, "{middle:?}");
        let corner = Painter::<()>::place(window, [640.0, 0.0]);
        assert!((corner[0] - 0.0).abs() < 0.01 && (corner[1] - 0.0).abs() < 0.01, "{corner:?}");
    }

    #[test]
    fn what_is_pointed_at_is_the_one_on_top() {
        let mut p = Painter::default();
        p.spot([0.0, 0.0, 100.0, 100.0], 1);
        p.spot([50.0, 50.0, 100.0, 100.0], 2);
        assert_eq!(p.under([10.0, 10.0]), Some(&1));
        assert_eq!(p.under([60.0, 60.0]), Some(&2), "the later one is on top");
        assert_eq!(p.under([900.0, 10.0]), None);
    }

    #[test]
    fn what_is_drawn_covers_what_is_behind() {
        let mut p: Painter<()> = Painter::default();
        p.add(Shape::round([0.0, 0.0, WIDE, HIGH], 0.0, SIGNAL));
        let behind = vec![0u8; 64 * 36 * 4];
        let out = p.picture(64, 36, Some(&behind));
        assert_eq!(out.len(), 64 * 36 * 4);
        let middle = (18 * 64 + 32) * 4;
        assert!(out[middle] > 200 && out[middle + 3] == 255, "{:?}", &out[middle..middle + 4]);
    }
}
