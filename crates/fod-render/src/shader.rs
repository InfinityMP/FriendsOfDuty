//! The chip's own shader programs, turned into WGSL.
//!
//! A vertex program is four words for each instruction, which has a vector half and a scalar half that both read
//! before either writes. A fragment program is four words for each instruction as well, with its two halves of each
//! word swapped, and a constant of four numbers after each instruction that uses one.

use std::fmt::Write;
use xxhash_rust::xxh3::Xxh3;

const LANES: [char; 4] = ['x', 'y', 'z', 'w'];

/// What both kinds of shader get for each drawing.
pub const COMMON: &str = "
struct Draw {
    scale: vec4f,
    offset: vec4f,
    // alpha reference, 1 / picture scale, the bits a vertex program may jump by, and whether the window has another
    // shape than the picture; if so, how much of it the picture is wide (scale.w) and high (offset.w)
    misc: vec4f,
    // where an input's array begins (in bytes) and its stride
    arrays: array<vec4u, 16>,
    inputs: array<vec4f, 16>,
    // scale of the coordinates, and the level bias
    textures: array<vec4f, 16>,
}
@group(0) @binding(0) var<uniform> c: array<vec4f, 512>;
@group(0) @binding(1) var<uniform> d: Draw;
@group(0) @binding(2) var<uniform> k: array<vec4f, 256>;
@group(0) @binding(3) var<storage, read> v: array<u32>;
// The world shows more to the sides. What is flat on the screen keeps its shape in the middle, unless it goes up to
// the edge or beyond: that covers all of the window.
fn fit(p: vec4f) -> vec4f {
    if d.misc.w == 0.0 { return p; }
    let part = vec2f(d.scale.w, d.offset.w);
    if p.w != 1.0 { return vec4f(p.xy * part, p.zw); }
    if d.misc.w > 1.0 { return p; }
    return vec4f(select(p.xy * part, p.xy, abs(p.xy) >= vec2f(0.998)), p.zw);
}
struct Between {
    @builtin(position) p: vec4f,
    @location(0) c0: vec4f,
    @location(1) c1: vec4f,
    @location(2) fog: vec4f,
    @location(3) t0: vec4f,
    @location(4) t1: vec4f,
    @location(5) t2: vec4f,
    @location(6) t3: vec4f,
    @location(7) t4: vec4f,
    @location(8) t5: vec4f,
    @location(9) t6: vec4f,
    @location(10) t7: vec4f,
    @location(11) t8: vec4f,
    @location(12) t9: vec4f,
}
fn lit(s: vec4f) -> vec4f {
    let shine = select(0.0, exp2(clamp(s.w, -128.0, 128.0) * log2(max(s.y, 1e-10))), s.x > 0.0);
    return vec4f(1.0, max(s.x, 0.0), shine, 1.0);
}
";

const FETCH: &str = "
fn word(at: u32) -> u32 {
    let s = (at & 3u) * 8u;
    let low = v[at >> 2u];
    if s == 0u { return low; }
    return (low >> s) | (v[(at >> 2u) + 1u] << (32u - s));
}
fn turned(at: u32) -> u32 {
    let w = word(at);
    return (w << 24u) | ((w & 0xff00u) << 8u) | ((w >> 8u) & 0xff00u) | (w >> 24u);
}
fn number(at: u32) -> f32 { return bitcast<f32>(turned(at)); }
fn half(at: u32) -> f32 { return unpack2x16float(turned(at) >> 16u).x; }
fn short(at: u32) -> f32 { return f32(bitcast<i32>(turned(at)) >> 16u); }
fn byte(at: u32) -> f32 { return f32(word(at) & 0xffu); }
";

fn bits(w: u32, at: u32, n: u32) -> u32 {
    w >> at & ((1 << n) - 1)
}

fn swizzle(s: [u32; 4]) -> String {
    let t: String = s.iter().map(|&n| LANES[n as usize]).collect();
    if t == "xyzw" { String::new() } else { format!(".{t}") }
}

/// The comparison a condition's three bits (less, equal, greater) stand for.
fn compare(bits: u32) -> &'static str {
    ["", "<", "==", "<=", ">", "!=", ">=", ""][bits as usize & 7]
}

#[derive(Default, Debug)]
pub struct Vertex {
    pub body: String,
    /// The constants it uses, in the order the shader has them; all of them, in place, if this is `None`.
    pub constants: Option<Vec<u16>>,
    pub inputs: u16,
    /// Kinds of instruction it needs and we do not have.
    pub missing: Vec<String>,
}

/// Where a jump of a vertex program goes, if the instruction is one: 0x8 to 0xB, and 0x11 and 0x12 by a fixed bit.
fn target(d: &[u32]) -> Option<u32> {
    matches!(bits(d[1], 27, 5), 0x8..=0xB | 0x11 | 0x12)
        .then(|| bits(d[0], 23, 1) << 9 | bits(d[2], 0, 6) << 3 | bits(d[3], 29, 3))
}

/// The vertex program that begins with instruction `start`: that number, then its words.
pub fn vertex_program(program: &[u32; 2048], start: usize) -> Vec<u32> {
    let mut last = start;
    let mut n = start;
    while n < 511 {
        let d = &program[n * 4..][..4];
        last = last.max(target(d).map_or(0, |t| t as usize & 511));
        if d[3] & 1 != 0 && n >= last {
            break;
        }
        n += 1;
    }
    let mut out = vec![start as u32];
    out.extend(&program[start * 4..(n + 1) * 4]);
    out
}

/// Puts instructions together, each with the jump it ends with. A shader has no jumps, so the pieces between them
/// become the cases of a loop.
fn flow(start: u32, parts: &[(String, Option<String>, bool)], targets: &[u32]) -> String {
    if parts.iter().all(|p| p.1.is_none()) {
        return parts.iter().map(|p| p.0.as_str()).collect();
    }
    let mut out = String::from("var at = 0u; var level = 0u; var back: array<u32, 8>;\n");
    out.push_str("for (var turns = 0u; turns < 4096u && at != 999u; turns++) {\nswitch at {\n");
    let begins = |n: usize| n == 0 || parts[n - 1].1.is_some() || targets.contains(&(start + n as u32));
    let mut n = 0;
    while n < parts.len() {
        let _ = writeln!(out, "case {n}u: {{");
        loop {
            let (code, jump, end) = &parts[n];
            out.push_str(code);
            n += 1;
            if let Some(j) = jump {
                let _ = writeln!(out, "at = {}u;\n{j}", if *end { 999 } else { n });
                break;
            }
            if *end || n == parts.len() {
                out.push_str("at = 999u;\n");
                break;
            }
            if begins(n) {
                let _ = writeln!(out, "at = {n}u;");
                break;
            }
        }
        out.push_str("}\n");
    }
    out.push_str("default: { at = 999u; }\n}\n}\n");
    out
}

/// `program` is as `vertex_program` gives it.
pub fn vertex(program: &[u32]) -> Vertex {
    let mut out = Vertex::default();
    let Some((&start, words)) = program.split_first() else { return out };
    let mut parts = Vec::new();
    let targets: Vec<u32> = words.as_chunks::<4>().0.iter().filter_map(|d| target(d)).collect();
    let by_index = words.as_chunks::<4>().0.iter().any(|d| d[3] & 2 != 0);
    let mut constants: Vec<u16> = Vec::new();
    for d in words.as_chunks::<4>().0 {
        let mut code = String::new();
        let (vector, scalar) = (bits(d[1], 22, 5), bits(d[1], 27, 5));
        let mut source = |n: usize| {
            let (s, absolute) = match n {
                0 => (d[2] >> 23 | bits(d[1], 0, 8) << 9, bits(d[0], 21, 1)),
                1 => (bits(d[2], 6, 17), bits(d[0], 22, 1)),
                _ => (d[3] >> 21 | bits(d[2], 0, 6) << 11, bits(d[0], 23, 1)),
            };
            let from = match s & 3 {
                1 => format!("r{}", bits(s, 2, 6)),
                2 => {
                    let i = bits(d[1], 8, 4);
                    out.inputs |= 1 << i;
                    format!("i{i}")
                }
                3 => {
                    let c = bits(d[1], 12, 10) as u16;
                    if d[3] & 2 != 0 {
                        let lane = LANES[bits(d[0], 0, 2) as usize];
                        format!("c[u32(a{}.{lane} + {c}) & 511u]", bits(d[0], 24, 1))
                    } else if by_index {
                        format!("c[{}]", c & 511)
                    } else {
                        let at = constants.iter().position(|&x| x == c).unwrap_or_else(|| {
                            constants.push(c);
                            constants.len() - 1
                        });
                        format!("c[{at}]")
                    }
                }
                _ => "vec4f(0.0)".into(),
            };
            let lanes = swizzle([bits(s, 14, 2), bits(s, 12, 2), bits(s, 10, 2), bits(s, 8, 2)]);
            let t = if absolute != 0 { format!("abs({from}{lanes})") } else { format!("{from}{lanes}") };
            if s >> 16 & 1 != 0 { format!("(-{t})") } else { t }
        };
        let mut wanted = |op: u32| -> Option<String> {
            let is = |op: &str, a: String, b: String| format!("vec4f({a} {op} {b})");
            Some(match op {
                1 => source(0),
                2 => format!("{} * {}", source(0), source(1)),
                3 => format!("{} + {}", source(0), source(2)),
                4 => format!("{} * {} + {}", source(0), source(1), source(2)),
                5 => format!("vec4f(dot(({}).xyz, ({}).xyz))", source(0), source(1)),
                6 => format!("vec4f(dot(vec4f(({}).xyz, 1.0), {}))", source(0), source(1)),
                7 => format!("vec4f(dot({}, {}))", source(0), source(1)),
                8 => {
                    let (a, b) = (source(0), source(1));
                    format!("vec4f(1.0, ({a}).y * ({b}).y, ({a}).z, ({b}).w)")
                }
                9 => format!("min({}, {})", source(0), source(1)),
                10 => format!("max({}, {})", source(0), source(1)),
                11 => is("<", source(0), source(1)),
                12 => is(">=", source(0), source(1)),
                13 => format!("vec4i(floor({}))", source(0)),
                14 => format!("fract({})", source(0)),
                15 => format!("floor({})", source(0)),
                16 => is("==", source(0), source(1)),
                17 => "vec4f(0.0)".into(),
                18 => is(">", source(0), source(1)),
                19 => is("<=", source(0), source(1)),
                20 => is("!=", source(0), source(1)),
                21 => "vec4f(1.0)".into(),
                22 => format!("sign({})", source(0)),
                _ => return None,
            })
        };
        let vector_code = (vector != 0).then(|| wanted(vector));
        let jumps = matches!(scalar, 0x8..=0xC | 0x11 | 0x12);
        let scalar_code = (scalar != 0 && !jumps).then(|| {
            let s = source(2);
            Some(match scalar {
                1 => s,
                2 => format!("1.0 / {s}"),
                3 => format!("clamp(1.0 / {s}, vec4f(5.42101e-20), vec4f(1.884467e19))"),
                4 => format!("inverseSqrt(max(abs({s}), vec4f(1e-10)))"),
                5 => format!("vec4f(exp2(floor(({s}).x)), fract(({s}).x), exp2(({s}).x), 1.0)"),
                6 => format!(
                    "vec4f(floor(log2(max(abs(({s}).x), 1e-10))), abs(({s}).x) / exp2(floor(log2(max(abs(({s}).x), \
                     1e-10)))), log2(max(abs(({s}).x), 1e-10)), 1.0)"
                ),
                7 => format!("lit({s})"),
                13 => format!("log2(max({s}, vec4f(1e-10)))"),
                14 => format!("exp2({s})"),
                15 => format!("sin({s})"),
                16 => format!("cos({s})"),
                _ => return None,
            })
        });
        for (what, op, code) in [("vector", vector, &vector_code), ("scalar", scalar, &scalar_code)] {
            if let Some(None) = code {
                out.missing.push(format!("vertex program {what} instruction {op:#x}"));
            }
        }
        // Both halves read before either writes.
        code.push_str("{\n");
        let saturate = |t: String| if bits(d[0], 26, 1) != 0 { format!("saturate({t})") } else { t };
        if let Some(Some(t)) = &vector_code {
            let t = if vector == 13 { t.clone() } else { saturate(t.clone()) };
            let _ = writeln!(code, "let p = {t};");
        }
        if let Some(Some(t)) = &scalar_code {
            let _ = writeln!(code, "let q = {};", saturate(t.clone()));
        }
        let (tested, condition) = (bits(d[0], 13, 1) != 0, bits(d[0], 10, 3));
        let flags = [bits(d[0], 8, 2), bits(d[0], 6, 2), bits(d[0], 4, 2), bits(d[0], 2, 2)];
        let mut give = |to: &str, from: &str, mask: u32| {
            for n in (0..4).filter(|n| mask >> (3 - n) & 1 != 0) {
                let lane = LANES[n];
                let _ = match (tested, condition) {
                    (false, _) | (true, 7) => writeln!(code, "{to}.{lane} = {from}.{lane};"),
                    (true, 0) => Ok(()),
                    _ => writeln!(
                        code,
                        "{to}.{lane} = select({to}.{lane}, {from}.{lane}, cc{}.{} {} 0.0);",
                        bits(d[0], 25, 1),
                        LANES[flags[n] as usize],
                        compare(condition),
                    ),
                };
            }
        };
        let (output, to_output) = (bits(d[3], 2, 5), bits(d[0], 30, 1) != 0);
        let flag = format!("cc{}", bits(d[0], 25, 1));
        for (there, from, mask, temporary, to_output) in [
            (matches!(vector_code, Some(Some(_))), "p", bits(d[3], 13, 4), bits(d[0], 15, 6), to_output),
            (matches!(scalar_code, Some(Some(_))), "q", bits(d[3], 17, 4), bits(d[3], 7, 6), !to_output),
        ] {
            if !there {
                continue;
            }
            // The masks have x highest.
            if from == "p" && vector == 13 {
                give(&format!("a{}", temporary & 1), from, mask);
                continue;
            }
            let to_output = to_output && output != 31;
            if to_output {
                give(&format!("o{}", output & 15), from, mask);
            }
            if temporary != 63 {
                give(&format!("r{temporary}"), from, mask);
            } else if !to_output {
                give(&flag, from, mask);
            }
        }
        code.push_str("}\n");
        let jump = jumps.then(|| {
            let flag = format!("cc{}{}", bits(d[0], 25, 1), swizzle(flags));
            let when = match (scalar, condition) {
                (0x11 | 0x12, _) => {
                    let (bit, set) = (bits(d[3], 23, 5), bits(d[3], 28, 1));
                    format!("(bitcast<u32>(d.misc.z) >> {bit}u & 1u) == {set}u")
                }
                (_, 7) => "true".into(),
                (_, 0) => "false".into(),
                _ => format!("any({flag} {} vec4f(0.0))", compare(condition)),
            };
            let to = target(d).unwrap_or(start).wrapping_sub(start);
            let go = match scalar {
                0xA | 0xB | 0x12 => format!("back[level & 7u] = at; level++; at = {to}u;"),
                0xC => "if level == 0u { at = 999u; } else { level--; at = back[level & 7u]; }".into(),
                _ => format!("at = {to}u;"),
            };
            format!("if {when} {{ {go} }}")
        });
        parts.push((code, jump, d[3] & 1 != 0));
    }
    out.body = flow(start, &parts, &targets);
    out.constants = (!by_index).then_some(constants);
    out
}

/// The whole vertex shader. `formats` has for each input the type (bits 0 to 3) and number (4 to 7) of its values, 0
/// for one that is the same for every vertex.
pub fn vertex_shader(p: &Vertex, formats: &[u8; 16]) -> String {
    let mut s = format!("{COMMON}{FETCH}@vertex fn main(@builtin(vertex_index) n: u32) -> Between {{\n");
    for i in (0..16).filter(|i| p.inputs >> i & 1 != 0) {
        let (kind, count) = (formats[i] & 15, u32::from(formats[i] >> 4));
        if count == 0 {
            let _ = writeln!(s, "let i{i} = d.inputs[{i}];");
            continue;
        }
        let _ = writeln!(s, "let e{i} = d.arrays[{i}].x + n * d.arrays[{i}].y;");
        if kind == 6 {
            let _ = writeln!(
                s,
                "let w{i} = bitcast<i32>(turned(e{i}));\nlet i{i} = vec4f(max(f32((w{i} << 21u) >> 21u) / 1023.0, -1.0), \
                 max(f32((w{i} << 10u) >> 21u) / 1023.0, -1.0), max(f32(w{i} >> 22u) / 511.0, -1.0), 1.0);"
            );
            continue;
        }
        let lanes: Vec<_> = (0..4)
            .map(|n| match (n < count, kind) {
                (false, _) => if n == 3 { "1.0" } else { "0.0" }.into(),
                (_, 1) => format!("max(short(e{i} + {}u) / 32767.0, -1.0)", n * 2),
                (_, 2) => format!("number(e{i} + {}u)", n * 4),
                (_, 3) => format!("half(e{i} + {}u)", n * 2),
                (_, 4) => format!("byte(e{i} + {n}u) / 255.0"),
                (_, 5) => format!("short(e{i} + {}u)", n * 2),
                _ => format!("byte(e{i} + {n}u)"),
            })
            .collect();
        let _ = writeln!(s, "let i{i} = vec4f({});", lanes.join(", "));
    }
    let used = |name: &str| p.body.contains(name);
    for n in 0..64 {
        if used(&format!("r{n}.")) || used(&format!("r{n} ")) || used(&format!("r{n})")) || used(&format!("r{n};")) {
            let _ = writeln!(s, "var r{n}: vec4f;");
        }
    }
    s.push_str("var a0: vec4i; var a1: vec4i; var cc0: vec4f; var cc1: vec4f;\n");
    for n in 0..16 {
        let _ = writeln!(s, "var o{n} = vec4f(0.0, 0.0, 0.0, 1.0);");
    }
    s.push_str(&p.body);
    s.push_str(
        "var b: Between;\n\
         b.p = fit(vec4f(o0.xyz * d.scale.xyz + o0.w * d.offset.xyz, o0.w));\n\
         b.c0 = o1; b.c1 = o2; b.fog = o5.xxxx;\n\
         b.t0 = o7; b.t1 = o8; b.t2 = o9; b.t3 = o10; b.t4 = o11; b.t5 = o12; b.t6 = o13; b.t7 = o14; b.t8 = o15; \
         b.t9 = o6;\n\
         return b;\n}\n",
    );
    s
}

fn turned(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]]).rotate_left(16)
}

fn operation(w: &[u32; 4]) -> u32 {
    bits(w[0], 24, 6) | (w[2] >> 31) << 6
}

/// How many sources an instruction reads; `None` for one we do not have.
fn operands(op: u32) -> Option<usize> {
    Some(match op {
        0x00 | 0x20 | 0x21 | 0x12 | 0x3D | 0x3E => 0,
        0x01 | 0x10 | 0x11 | 0x13..=0x18 | 0x1A..=0x1E | 0x22..=0x25 | 0x27..=0x2A | 0x2C | 0x2D | 0x39 | 0x3C => 1,
        0x02 | 0x03 | 0x05..=0x0F | 0x26 | 0x2F | 0x31 | 0x36 | 0x38 | 0x3A | 0x3B => 2,
        0x04 | 0x19 | 0x1F | 0x2B | 0x2E => 3,
        _ => return None,
    })
}

/// What a fragment program is, apart from its constants, and what those are.
pub struct Fragment {
    pub hash: u64,
    pub words: Vec<[u32; 4]>,
    pub constants: Vec<[f32; 4]>,
}

/// Reads the program at the start of `memory`.
pub fn fragment_program(memory: &[u8]) -> Fragment {
    let mut out = Fragment { hash: 0, words: Vec::new(), constants: Vec::new() };
    let mut hash = Xxh3::new();
    let mut at = memory.as_chunks::<16>().0.iter();
    while let Some(b) = at.next() {
        hash.update(b);
        let w = [turned(b), turned(&b[4..]), turned(&b[8..]), turned(&b[12..])];
        out.words.push(w);
        let n = operands(operation(&w)).unwrap_or(0);
        if w[1..][..n].iter().any(|s| s & 3 == 2)
            && let Some(c) = at.next()
        {
            out.constants.push([0, 4, 8, 12].map(|n| f32::from_bits(turned(&c[n..]))));
        }
        if w[0] & 1 != 0 || out.words.len() == 512 {
            break;
        }
    }
    out.hash = hash.digest();
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Shape {
    #[default]
    None,
    Flat,
    Cube,
    Solid,
}

/// Which half of a register pair holds its newest value.
#[derive(Clone, Copy, PartialEq)]
enum Newest {
    Both,
    Whole,
    Halves,
}

pub struct FragmentCode {
    pub code: String,
    /// The texture units it reads.
    pub units: u16,
    pub missing: Vec<String>,
}

/// `whole` is whether the result is in the first whole register instead of the first half one; `test` the alpha
/// comparison, 7 for none.
pub fn fragment_shader(words: &[[u32; 4]], shapes: &[Shape; 16], whole: bool, test: u32) -> FragmentCode {
    let mut out = FragmentCode { code: String::new(), units: 0, missing: Vec::new() };
    let mut body = String::new();
    let mut newest = [[Newest::Both; 4]; 64];
    let mut constants = 0;
    // The names that hold the same bits: lane n of a whole register is two lanes of a half one.
    let half = |r: usize, n: usize| (r * 2 + n / 2, if n.is_multiple_of(2) { "xy" } else { "zw" });
    let gather = |body: &mut String, newest: &mut [[Newest; 4]; 64], r: usize, n: usize| {
        if newest[r & 63][n] == Newest::Halves {
            let (h, lanes) = half(r, n);
            let _ = writeln!(body, "r{r}.{} = bitcast<f32>(pack2x16float(h{h}.{lanes}));", LANES[n]);
            newest[r & 63][n] = Newest::Both;
        }
    };
    let spread = |body: &mut String, newest: &mut [[Newest; 4]; 64], r: usize, n: usize| {
        if newest[r & 63][n] == Newest::Whole {
            let (h, lanes) = half(r, n);
            let _ = writeln!(
                body,
                "{{ let u = unpack2x16float(bitcast<u32>(r{r}.{})); h{h}.{} = u.x; h{h}.{} = u.y; }}",
                LANES[n],
                &lanes[..1],
                &lanes[1..]
            );
            newest[r & 63][n] = Newest::Both;
        }
    };
    for w in words {
        let op = operation(w);
        let count = operands(op);
        let here = constants;
        if w[1..][..count.unwrap_or(0)].iter().any(|s| s & 3 == 2) {
            constants += 1;
        }
        let mut source = |n: usize| {
            let s = w[n];
            let lanes = [bits(s, 9, 2), bits(s, 11, 2), bits(s, 13, 2), bits(s, 15, 2)];
            let absolute = if n == 1 { bits(s, 29, 1) } else { bits(s, 18, 1) };
            let mut t = match s & 3 {
                0 => {
                    let r = bits(s, 2, 6) as usize;
                    if s >> 8 & 1 != 0 {
                        lanes.iter().for_each(|&l| spread(&mut body, &mut newest, r / 2, r % 2 * 2 + l as usize / 2));
                        format!("h{r}")
                    } else {
                        lanes.iter().for_each(|&l| gather(&mut body, &mut newest, r, l as usize));
                        format!("r{r}")
                    }
                }
                1 => {
                    let i = bits(w[0], 13, 4);
                    let flat = w[3] >> 31 != 0;
                    match i {
                        0 => "vec4f(b.p.xy * d.misc.y, b.p.zw)".into(),
                        1 | 2 => format!("saturate(b.c{})", i - 1),
                        3 => "b.fog".into(),
                        4..=13 if flat => format!("(b.t{} * b.p.w)", i - 4),
                        4..=13 => format!("b.t{}", i - 4),
                        _ => "vec4f(select(-1.0, 1.0, front))".into(),
                    }
                }
                2 => format!("k[{here}]"),
                _ => "vec4f(0.0)".into(),
            };
            t += &swizzle(lanes);
            if absolute != 0 {
                t = format!("abs({t})");
            }
            if s >> 17 & 1 != 0 { format!("(-{t})") } else { t }
        };
        let unit = bits(w[0], 17, 4) as usize;
        let mut sample = |at: String, divided: bool, how: &str, more: &str| {
            out.units |= 1 << unit;
            let (lanes, size) = match shapes[unit] {
                Shape::Cube | Shape::Solid => ("xyz", "xyz"),
                _ => ("xy", "xy"),
            };
            let at = if divided { format!("({at}).{lanes} / ({at}).w") } else { format!("({at}).{lanes}") };
            let t = format!("{how}(t{unit}, s{unit}, {at} * d.textures[{unit}].{size}{more})");
            if bits(w[0], 21, 1) != 0 { format!("({t} * 2.0 - 1.0)") } else { t }
        };
        let is = |op: &str, a: String, b: String| format!("vec4f({a} {op} {b})");
        let bias = format!(", d.textures[{unit}].w");
        let t = match op {
            0x00 | 0x3D | 0x3E => continue,
            0x01 => source(1),
            0x02 => format!("{} * {}", source(1), source(2)),
            0x03 => format!("{} + {}", source(1), source(2)),
            0x04 => format!("{} * {} + {}", source(1), source(2), source(3)),
            0x05 => format!("vec4f(dot(({}).xyz, ({}).xyz))", source(1), source(2)),
            0x06 => format!("vec4f(dot({}, {}))", source(1), source(2)),
            0x07 => {
                let (a, b) = (source(1), source(2));
                format!("vec4f(1.0, ({a}).y * ({b}).y, ({a}).z, ({b}).w)")
            }
            0x08 => format!("min({}, {})", source(1), source(2)),
            0x09 => format!("max({}, {})", source(1), source(2)),
            0x0A => is("<", source(1), source(2)),
            0x0B => is(">=", source(1), source(2)),
            0x0C => is("<=", source(1), source(2)),
            0x0D => is(">", source(1), source(2)),
            0x0E => is("!=", source(1), source(2)),
            0x0F => is("==", source(1), source(2)),
            0x10 => format!("fract({})", source(1)),
            0x11 => format!("floor({})", source(1)),
            0x12 => String::new(),
            0x15 => format!("dpdx({})", source(1)),
            0x16 => format!("dpdy({})", source(1)),
            0x17 => sample(source(1), false, "textureSampleBias", &bias),
            0x18 => sample(source(1), true, "textureSampleBias", &bias),
            0x19 => {
                let lanes = if matches!(shapes[unit], Shape::Cube | Shape::Solid) { "xyz" } else { "xy" };
                let more = format!(", ({}).{lanes}, ({}).{lanes}", source(2), source(3));
                sample(source(1), false, "textureSampleGrad", &more)
            }
            0x1A => format!("vec4f(1.0 / ({}).x)", source(1)),
            0x1B => format!("vec4f(inverseSqrt(abs(({}).x)))", source(1)),
            0x1C => format!("vec4f(exp2(({}).x))", source(1)),
            0x1D => format!("vec4f(log2(({}).x))", source(1)),
            0x1E => format!("lit({})", source(1)),
            0x1F => format!("mix({}, {}, {})", source(3), source(2), source(1)),
            0x20 => "vec4f(1.0)".into(),
            0x21 => "vec4f(0.0)".into(),
            0x22 => format!("vec4f(cos(({}).x))", source(1)),
            0x23 => format!("vec4f(sin(({}).x))", source(1)),
            0x26 => format!("vec4f(pow(max(({}).x, 0.0), ({}).x))", source(1), source(2)),
            0x2E => format!("vec4f(dot(({}).xy, ({}).xy) + ({}).x)", source(1), source(2), source(3)),
            0x2F => {
                let more = format!(", ({}).x", source(2));
                sample(source(1), false, "textureSampleLevel", &more)
            }
            0x31 => {
                let more = format!("{bias} + ({}).x", source(2));
                sample(source(1), false, "textureSampleBias", &more)
            }
            0x36 => {
                let (a, b) = (source(1), source(2));
                format!("vec4f(({b}).xyz - 2.0 * dot(({a}).xyz, ({b}).xyz) * ({a}).xyz, 0.0)")
            }
            0x38 => format!("vec4f(dot(({}).xy, ({}).xy))", source(1), source(2)),
            0x39 => format!("normalize(({}).xyz).xyzz", source(1)),
            0x3A => format!("{} / ({}).x", source(1), source(2)),
            0x3B => format!("{} * inverseSqrt(max(abs(({}).x), 1e-20))", source(1), source(2)),
            _ => {
                out.missing.push(format!("fragment program instruction {op:#x}"));
                continue;
            }
        };
        let (condition, tested) = (bits(w[1], 18, 3), format!("cc{}", bits(w[1], 31, 1)));
        let flags = [bits(w[1], 21, 2), bits(w[1], 23, 2), bits(w[1], 25, 2), bits(w[1], 27, 2)];
        if condition == 0 {
            continue;
        }
        if op == 0x12 {
            let _ = match condition {
                7 => writeln!(body, "discard;"),
                _ => writeln!(
                    body,
                    "if any({tested}{} {} vec4f(0.0)) {{ discard; }}",
                    swizzle(flags),
                    compare(condition)
                ),
            };
            continue;
        }
        let mut t = match bits(w[2], 28, 3) {
            1 => format!("({t}) * 2.0"),
            2 => format!("({t}) * 4.0"),
            3 => format!("({t}) * 8.0"),
            5 => format!("({t}) * 0.5"),
            6 => format!("({t}) * 0.25"),
            7 => format!("({t}) * 0.125"),
            _ => t,
        };
        t = match (w[0] >> 31, bits(w[0], 22, 2)) {
            (1, _) => format!("saturate({t})"),
            (_, 2) => format!("clamp({t}, vec4f(-2.0), vec4f(2.0))"),
            (_, 3) => format!("clamp({t}, vec4f(-1.0), vec4f(1.0))"),
            _ => t,
        };
        let (r, is_half) = (bits(w[0], 1, 6) as usize, w[0] >> 7 & 1 != 0);
        let name = if is_half { format!("h{r}") } else { format!("r{r}") };
        let _ = writeln!(body, "{{ let p = {t};");
        let lanes: Vec<usize> = (0..4).filter(|n| w[0] >> (9 + n) & 1 != 0).collect();
        let mut after = String::new();
        for &n in &lanes {
            let lane = LANES[n];
            let choose = |to: &str| match condition {
                7 => format!("{to}.{lane} = p.{lane};\n"),
                _ => format!(
                    "{to}.{lane} = select({to}.{lane}, p.{lane}, {tested}.{} {} 0.0);\n",
                    LANES[flags[n] as usize],
                    compare(condition)
                ),
            };
            if w[0] >> 30 & 1 == 0 {
                body.push_str(&choose(&name));
                let place = if is_half { (r / 2, r % 2 * 2 + n / 2) } else { (r, n) };
                newest[place.0 & 63][place.1] = if is_half { Newest::Halves } else { Newest::Whole };
            }
            if w[0] >> 8 & 1 != 0 {
                after.push_str(&choose(&format!("cc{}", bits(w[1], 30, 1))));
            }
        }
        body.push_str(&after);
        body.push_str("}\n");
    }
    let result = if whole {
        (0..4).for_each(|n| gather(&mut body, &mut newest, 0, n));
        "r0"
    } else {
        (0..2).for_each(|n| spread(&mut body, &mut newest, 0, n));
        "h0"
    };
    let _ = writeln!(body, "let result = {result};");
    let _ = match test & 7 {
        7 => Ok(()),
        0 => writeln!(body, "discard;"),
        t => writeln!(body, "if !(result.w {} d.misc.x) {{ discard; }}", compare(t)),
    };
    body.push_str("return result;\n}\n");

    let mut s = String::from(COMMON);
    for n in (0..16).filter(|n| out.units >> n & 1 != 0) {
        let kind = match shapes[n] {
            Shape::Cube => "cube",
            Shape::Solid => "3d",
            _ => "2d",
        };
        let _ = writeln!(s, "@group(1) @binding({}) var t{n}: texture_{kind}<f32>;", n * 2);
        let _ = writeln!(s, "@group(1) @binding({}) var s{n}: sampler;", n * 2 + 1);
    }
    s.push_str("@fragment fn main(b: Between, @builtin(front_facing) front: bool) -> @location(0) vec4f {\n");
    for n in 0..96 {
        for kind in ['r', 'h'] {
            let name = format!("{kind}{n}");
            if [".", " ", ")", ";", ","].iter().any(|e| body.contains(&format!("{name}{e}"))) {
                let _ = writeln!(s, "var {name}: vec4f;");
            }
        }
    }
    s.push_str("var cc0: vec4f; var cc1: vec4f;\n");
    s.push_str(&body);
    out.code = s;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid(code: &str) {
        let module = wgpu::naga::front::wgsl::parse_str(code).unwrap_or_else(|e| panic!("{}", e.emit_to_string(code)));
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}\n{code}", e.emit_to_string(code)));
    }

    #[test]
    fn a_vertex_program() {
        // The four products of a position with a matrix, as the game's own programs have them.
        let words =
            [0, 0x401F_9C6C, 0x01D0_000D, 0x8106_C0C3, 0x6041_FF80, 0x401F_9C6C, 0x01D0_100D, 0x8106_C0C3, 0x6041_1F81];
        let v = vertex(&words);
        assert!(v.missing.is_empty(), "{:?}", v.missing);
        assert_eq!(v.inputs, 1);
        assert_eq!(v.constants, Some(vec![0x100, 0x101]));
        valid(&vertex_shader(&v, &[0x32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        for kind in 1..=7 {
            valid(&vertex_shader(&v, &[0x40 | kind; 16]));
        }
    }

    #[test]
    fn jumps_in_a_vertex_program() {
        let product = [0x401F_9C6C, 0x01D0_000D, 0x8106_C0C3, 0x6041_FF80];
        // Goes over the next instruction if a flag is above 0; the program begins at instruction 5.
        let jump = [0x401F_9C6C & !(7 << 10) | 4 << 10, 0x9 << 27 | 0xD, 0x8106_C0C0, 7 << 29 | 0x1F << 2];
        let last = [product[0], product[1], product[2], product[3] | 1];
        let mut memory = [0u32; 2048];
        for (n, i) in [product, jump, last, last].iter().enumerate() {
            memory[(5 + n) * 4..][..4].copy_from_slice(i);
        }
        let p = vertex_program(&memory, 5);
        assert_eq!((p[0], p.len()), (5, 1 + 3 * 4), "up to the first end no jump goes past");
        let v = vertex(&p);
        assert!(v.missing.is_empty(), "{:?}", v.missing);
        assert!(v.body.contains("if any(cc0 > vec4f(0.0)) { at = 2u; }"), "{}", v.body);
        valid(&vertex_shader(&v, &[0x32; 16]));
    }

    /// An instruction as it lies in memory.
    fn lie(w: [u32; 4]) -> Vec<u8> {
        w.iter().flat_map(|w| w.rotate_left(16).to_be_bytes()).collect()
    }

    const ALL: u32 = 7 << 18 | 1 << 23 | 2 << 25 | 3 << 27;
    const PLAIN: u32 = 1 << 11 | 2 << 13 | 3 << 15;

    #[test]
    fn every_fragment_instruction_is_valid() {
        for op in (0..0x40).filter(|&op| operands(op).is_some()) {
            // From an input, a constant and a temporary register, into whole register 0.
            let word = 1 | 15 << 9 | 4 << 13 | op << 24;
            let mut memory = lie([word, 1 | PLAIN | ALL, 2 | PLAIN, PLAIN]);
            memory.extend(lie([1f32.to_bits(), 0, 0, 0]));
            let p = fragment_program(&memory);
            assert_eq!(p.words.len(), 1);
            for shape in [Shape::Flat, Shape::Cube, Shape::Solid] {
                let s = fragment_shader(&p.words, &[shape; 16], true, 4);
                if s.missing.is_empty() {
                    valid(&s.code);
                }
            }
        }
    }

    #[test]
    fn constants_do_not_change_what_a_program_is() {
        let program = |v: f32| {
            let mut m = lie([1 | 15 << 9 | 1 << 24, 2 | PLAIN | ALL, 0, 0]);
            m.extend(lie([v.to_bits(), 0, 0, 0]));
            fragment_program(&m)
        };
        let (a, b) = (program(1.0), program(2.0));
        assert_eq!(a.hash, b.hash);
        assert_eq!((a.constants, b.constants), (vec![[1.0, 0.0, 0.0, 0.0]], vec![[2.0, 0.0, 0.0, 0.0]]));
    }

    #[test]
    fn a_half_register_reads_what_the_whole_one_got() {
        // whole 0 from an input, then half 2 from half 0
        let p = [
            [15 << 9 | 4 << 13 | 1 << 24, 1 | PLAIN | ALL, 0, 0],
            [1 | 2 << 1 | 1 << 7 | 15 << 9 | 1 << 24, 1 << 8 | PLAIN | ALL, 0, 0],
        ];
        let s = fragment_shader(&p, &[Shape::Flat; 16], false, 7);
        assert!(s.code.contains("unpack2x16float(bitcast<u32>(r0.x))"), "{}", s.code);
        valid(&s.code);
    }
}
