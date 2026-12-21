//! What everything of ours is drawn with: boxes and lines, on the graphics card or, for small pictures, here.

/// A colour: red, green, blue and how much it covers.
pub type Color = [f32; 4];

pub const fn rgb(v: u32) -> Color {
    [(v >> 16 & 0xFF) as f32 / 255.0, (v >> 8 & 0xFF) as f32 / 255.0, (v & 0xFF) as f32 / 255.0, 1.0]
}

pub const COAL: Color = rgb(0x080B0D);
pub const IRON: Color = rgb(0x1B2328);
pub const FOG: Color = rgb(0xD8DDDC);
pub const MUTED: Color = rgb(0x849095);
pub const SIGNAL: Color = rgb(0xE7A83E);
pub const DIM: Color = rgb(0xA86D24);
pub const DANGER: Color = rgb(0xA94A3E);

/// `c`, letting through what is behind it.
pub const fn thin(c: Color, much: f32) -> Color {
    [c[0], c[1], c[2], c[3] * much]
}

const ROUND_BOX: f32 = 0.0;
const CUT_BOX: f32 = 1.0;
const LINE: f32 = 2.0;
const ROUND_LINE: f32 = 3.0;

/// One thing to draw. `SHADER` knows the same shapes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Shape {
    /// Two corners of a box, or the ends of a line.
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub color: Color,
    kind: f32,
    /// How much of a box's corners is taken off.
    corner: f32,
    /// How thick a line is, or the frame of a box; a box with 0 is filled.
    width: f32,
    /// How far the edge fades, besides the one point that makes it smooth.
    soft: f32,
}

impl Shape {
    const fn new(kind: f32, from: [f32; 2], to: [f32; 2], color: Color) -> Self {
        Self { from, to, color, kind, corner: 0.0, width: 0.0, soft: 0.0 }
    }

    /// A box with round corners; `r` is x, y, width and height.
    pub fn round(r: [f32; 4], corner: f32, color: Color) -> Self {
        Self { corner, ..Self::new(ROUND_BOX, [r[0], r[1]], [r[0] + r[2], r[1] + r[3]], color) }
    }

    /// A box with its corners cut off.
    pub fn cut(r: [f32; 4], corner: f32, color: Color) -> Self {
        Self { kind: CUT_BOX, ..Self::round(r, corner, color) }
    }

    pub fn disc(middle: [f32; 2], radius: f32, color: Color) -> Self {
        Self::round([middle[0] - radius, middle[1] - radius, radius * 2.0, radius * 2.0], radius, color)
    }

    /// With ends that are cut straight.
    pub fn line(from: [f32; 2], to: [f32; 2], width: f32, color: Color) -> Self {
        Self { width, ..Self::new(LINE, from, to, color) }
    }

    pub fn round_line(from: [f32; 2], to: [f32; 2], width: f32, color: Color) -> Self {
        Self { width, ..Self::new(ROUND_LINE, from, to, color) }
    }

    /// Only the frame of a box, this thick.
    pub fn frame(self, width: f32) -> Self {
        Self { width, ..self }
    }

    pub fn soft(self, soft: f32) -> Self {
        Self { soft, ..self }
    }

    /// Made larger, then moved.
    pub fn placed(self, scale: f32, by: [f32; 2]) -> Self {
        let at = |p: [f32; 2]| [p[0] * scale + by[0], p[1] * scale + by[1]];
        Self {
            from: at(self.from),
            to: at(self.to),
            corner: self.corner * scale,
            width: self.width * scale,
            soft: self.soft * scale,
            ..self
        }
    }

    fn is_line(&self) -> bool {
        self.kind >= LINE
    }

    /// How far `p` is outside; less than nothing is inside.
    fn distance(&self, p: [f32; 2]) -> f32 {
        let middle = [0, 1].map(|n| (self.from[n] + self.to[n]) / 2.0);
        let d = [p[0] - middle[0], p[1] - middle[1]];
        let along = [self.to[0] - self.from[0], self.to[1] - self.from[1]];
        let outside = |q: [f32; 2]| q[0].max(0.0).hypot(q[1].max(0.0)) + q[0].max(q[1]).min(0.0);
        if self.is_line() {
            let long = along[0].hypot(along[1]);
            let u = if long > 0.0 { [along[0] / long, along[1] / long] } else { [1.0, 0.0] };
            let (a, b) = ((d[0] * u[0] + d[1] * u[1]).abs() - long / 2.0, (d[1] * u[0] - d[0] * u[1]).abs());
            return if self.kind == LINE {
                outside([a, b - self.width / 2.0])
            } else {
                a.max(0.0).hypot(b) - self.width / 2.0
            };
        }
        let q = [d[0].abs() - along[0] / 2.0, d[1].abs() - along[1] / 2.0];
        let r = self.corner;
        let d = if self.kind == CUT_BOX {
            outside(q).max((q[0] + q[1] + r) * std::f32::consts::FRAC_1_SQRT_2)
        } else {
            outside([q[0] + r, q[1] + r]) - r
        };
        if self.width > 0.0 { d.max(-d - self.width) } else { d }
    }

    /// How much of the point around `p` it covers.
    fn covers(&self, p: [f32; 2]) -> f32 {
        (0.5 - self.distance(p) / (1.0 + self.soft)).clamp(0.0, 1.0)
    }
}

/// Draws into a picture of red, green, blue and alpha, which begins empty.
pub fn picture(shapes: &[Shape], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![[0.0f32; 4]; width * height];
    for s in shapes {
        let more = 1.0 + s.soft + if s.is_line() { s.width / 2.0 } else { 0.0 };
        let span = |n: usize, most: usize| {
            let (a, b) = (s.from[n].min(s.to[n]) - more, s.from[n].max(s.to[n]) + more);
            (a.max(0.0) as usize)..(b.ceil().max(0.0) as usize).min(most)
        };
        for y in span(1, height) {
            for x in span(0, width) {
                let a = s.covers([x as f32 + 0.5, y as f32 + 0.5]) * s.color[3];
                let to = &mut out[y * width + x];
                let whole = a + to[3] * (1.0 - a);
                if whole > 0.0 {
                    for n in 0..3 {
                        to[n] = (s.color[n] * a + to[n] * to[3] * (1.0 - a)) / whole;
                    }
                    to[3] = whole;
                }
            }
        }
    }
    // An empty point next to a drawn one has its colour, so that nothing dark comes in when it is made smaller.
    let known = |x: usize, y: usize| {
        let near = |v: usize, most: usize| v.saturating_sub(2)..(v + 3).min(most);
        near(y, height)
            .flat_map(|y| near(x, width).map(move |x| (x, y)))
            .map(|(x, y)| out[y * width + x])
            .max_by(|a, b| a[3].total_cmp(&b[3]))
            .unwrap_or_default()
    };
    (0..width * height)
        .flat_map(|n| {
            let p = out[n];
            let c = if p[3] > 0.0 { p } else { known(n % width, n / width) };
            [c[0], c[1], c[2], p[3]].map(|v| (v * 255.0).round() as u8)
        })
        .collect()
}

/// Draws shapes, one for each instance, six corners each. `size` is that of the picture.
pub const SHADER: &str = "
struct Shape {
    @location(0) ends: vec4f,
    @location(1) color: vec4f,
    @location(2) form: vec4f, // kind, corner, width, soft
}
struct Between {
    @builtin(position) at: vec4f,
    @location(0) @interpolate(flat) ends: vec4f,
    @location(1) @interpolate(flat) color: vec4f,
    @location(2) @interpolate(flat) form: vec4f,
}
@group(0) @binding(0) var<uniform> size: vec4f;

@vertex fn corner(@builtin(vertex_index) n: u32, s: Shape) -> Between {
    var corners = array(vec2f(0, 0), vec2f(1, 0), vec2f(0, 1), vec2f(0, 1), vec2f(1, 0), vec2f(1, 1));
    let more = 1.0 + s.form.w + select(0.0, s.form.z * 0.5, s.form.x > 1.5);
    let low = min(s.ends.xy, s.ends.zw) - more;
    let high = max(s.ends.xy, s.ends.zw) + more;
    let p = mix(low, high, corners[n]);
    return Between(vec4f(p.x / size.x * 2.0 - 1.0, 1.0 - p.y / size.y * 2.0, 0.0, 1.0), s.ends, s.color, s.form);
}

fn outside(q: vec2f) -> f32 {
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0);
}

@fragment fn shape(b: Between) -> @location(0) vec4f {
    let d = b.at.xy - (b.ends.xy + b.ends.zw) * 0.5;
    let along = b.ends.zw - b.ends.xy;
    let r = b.form.y;
    let width = b.form.z;
    var far: f32;
    if b.form.x > 1.5 {
        let long = length(along);
        var u = vec2f(1.0, 0.0);
        if long > 0.0 { u = along / long; }
        let q = vec2f(abs(dot(d, u)) - long * 0.5, abs(d.y * u.x - d.x * u.y));
        if b.form.x < 2.5 {
            far = outside(q - vec2f(0.0, width * 0.5));
        } else {
            far = length(vec2f(max(q.x, 0.0), q.y)) - width * 0.5;
        }
    } else {
        let q = abs(d) - along * 0.5;
        if b.form.x > 0.5 {
            far = max(outside(q), (q.x + q.y + r) * 0.70710678);
        } else {
            far = outside(q + r) - r;
        }
        if width > 0.0 { far = max(far, -far - width); }
    }
    return vec4f(b.color.rgb, b.color.a * clamp(0.5 - far / (1.0 + b.form.w), 0.0, 1.0));
}
";

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(s: &[Shape], x: usize, y: usize) -> u8 {
        picture(s, 16, 16)[(y * 16 + x) * 4 + 3]
    }

    #[test]
    fn boxes() {
        let whole = [2.0, 2.0, 12.0, 12.0];
        let round = [Shape::round(whole, 6.0, FOG)];
        assert_eq!([alpha(&round, 8, 8), alpha(&round, 2, 2), alpha(&round, 0, 8)], [255, 0, 0]);
        assert_eq!(alpha(&[Shape::round(whole, 0.0, FOG)], 2, 2), 255);
        let cut = [Shape::cut(whole, 6.0, FOG)];
        assert_eq!([alpha(&cut, 2, 2), alpha(&cut, 3, 4), alpha(&cut, 6, 6)], [0, 0, 255]);
        let frame = [Shape::round(whole, 0.0, FOG).frame(2.0)];
        assert_eq!([alpha(&frame, 3, 8), alpha(&frame, 8, 8)], [255, 0]);
    }

    #[test]
    fn lines() {
        let straight = [Shape::line([4.0, 8.0], [12.0, 8.0], 4.0, FOG)];
        assert_eq!([alpha(&straight, 8, 7), alpha(&straight, 2, 8), alpha(&straight, 8, 11)], [255, 0, 0]);
        let round = [Shape::round_line([4.0, 8.0], [12.0, 8.0], 4.0, FOG)];
        assert!(alpha(&round, 2, 7) > 100);
    }

    #[test]
    fn what_is_empty_has_a_colour_near_an_edge() {
        let p = picture(&[Shape::round([4.0, 4.0, 8.0, 8.0], 0.0, FOG)], 16, 16);
        assert_eq!(p[(8 * 16 + 3) * 4..][..4], [0xD8, 0xDD, 0xDC, 0]);
        assert_eq!(p[..4], [0; 4]);
    }
}
