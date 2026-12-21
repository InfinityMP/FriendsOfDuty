//! Our own letters: narrow capitals of straight strokes, as if painted through a stencil.

use crate::shape::{Color, Shape};

/// A letter is 6 high and this much narrower than its numbers say.
const NARROW: f32 = 0.86;
/// Between two letters, and for a space.
const GAP: f32 = 1.75;
const SPACE: f32 = 2.6;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Weight {
    Plain,
    Bold,
    /// Bold, with the bridges that hold a stencil together.
    Stencil,
}

impl Weight {
    fn width(self) -> f32 {
        if self == Self::Plain { 0.8 } else { 1.15 }
    }
}

/// How wide a letter is and its strokes: points of two digits, across and down; a comma lifts the brush.
fn strokes(c: char) -> Option<(f32, &'static str)> {
    // Letters with accents do without them.
    let c = match c.to_ascii_uppercase() {
        'à'..='å' | 'À'..='Å' => 'A',
        'ç' | 'Ç' => 'C',
        'è'..='ë' | 'È'..='Ë' => 'E',
        'ì'..='ï' | 'Ì'..='Ï' => 'I',
        'ñ' | 'Ñ' => 'N',
        'ò'..='ö' | 'Ò'..='Ö' => 'O',
        'ù'..='ü' | 'Ù'..='Ü' => 'U',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        '\u{2013}' | '\u{2014}' => '-',
        c => c,
    };
    let s = match c {
        'A' => (4, "06 01 10 30 41 46,03 43"),
        'B' => (4, "00 30 41 42 33 03,33 44 45 36 06 00"),
        'C' => (4, "41 30 10 01 05 16 36 45"),
        'D' => (4, "06 00 30 41 45 36 06"),
        'E' => (3, "30 00 06 36,03 23"),
        'F' => (3, "30 00 06,03 23"),
        'G' => (4, "41 30 10 01 05 16 36 45 43 23"),
        'H' => (4, "00 06,40 46,03 43"),
        'I' => (0, "00 06"),
        'J' => (3, "30 35 26 16 05"),
        'K' => (4, "00 06,40 03 46"),
        'L' => (3, "00 06 36"),
        'M' => (5, "06 00 10 24 34 40 50 56"),
        'N' => (4, "06 00 10 36 46 40"),
        'O' | '0' => (4, "10 30 41 45 36 16 05 01 10"),
        'P' => (4, "06 00 30 41 42 33 03"),
        'Q' => (4, "10 30 41 45 36 16 05 01 10,24 46"),
        'R' => (4, "06 00 30 41 42 33 03,23 46"),
        'S' => (4, "41 30 10 01 02 13 33 44 45 36 16 05"),
        'T' => (4, "00 40,20 26"),
        'U' => (4, "00 05 16 36 45 40"),
        'V' => (4, "00 03 26 43 40"),
        'W' => (6, "00 04 16 32 56 64 60"),
        'X' => (4, "00 46,40 06"),
        'Y' => (4, "00 01 23 41 40,23 26"),
        'Z' => (4, "00 40 41 05 06 46"),
        '1' => (1, "01 10 16"),
        '2' => (4, "01 10 30 41 42 05 06 46"),
        '3' => (4, "01 10 30 41 42 33 44 45 36 16 05,13 33"),
        '4' => (4, "30 04 44,32 36"),
        '5' => (4, "40 00 02 32 43 45 36 16 05"),
        '6' => (4, "41 30 10 01 05 16 36 45 43 32 02"),
        '7' => (4, "00 40 41 24 26"),
        '8' => (4, "10 30 41 42 33 44 45 36 16 05 04 13 02 01 10,13 33"),
        '9' => (4, "05 16 36 45 41 30 10 01 03 14 44"),
        '.' => (0, "06"),
        ',' => (0, "06 07"),
        ':' => (0, "02,05"),
        '\'' => (0, "00 01"),
        '"' => (2, "00 01,20 21"),
        '!' => (0, "00 03,06"),
        '?' => (4, "01 10 30 41 42 23,26"),
        '-' => (3, "03 33"),
        '+' => (4, "03 43,21 25"),
        '/' => (4, "06 40"),
        '(' => (1, "10 01 05 16"),
        ')' => (1, "00 11 15 06"),
        '%' => (4, "06 40,01,45"),
        '<' => (3, "30 03 36"),
        '>' => (3, "00 33 06"),
        '=' => (4, "02 42,04 44"),
        '&' => (4, "46 12 11 20 31 32 05 16 26 44"),
        '_' => (4, "06 46"),
        '*' => (4, "21 25,02 44,42 04"),
        '#' => (4, "11 15,31 35,02 42,04 44"),
        '@' => (4, "34 24 22 32 35 45 41 30 10 01 05 16 36"),
        ';' => (0, "02,05 07"),
        '[' => (2, "20 00 06 26"),
        ']' => (2, "00 20 26 06"),
        _ => return None,
    };
    Some((s.0 as f32, s.1))
}

/// Letters that would lose their insides without bridges.
const BRIDGED: &str = "ABCDGOPQRS02356890";

/// How wide `text` is if its capitals are `size` high.
pub fn width(text: &str, size: f32) -> f32 {
    let wide = |c| if c == ' ' { SPACE } else { strokes(c).map_or(0.0, |s| s.0 * NARROW + GAP) };
    (text.chars().map(wide).sum::<f32>() - GAP).max(0.0) * size / 6.0
}

/// Writes `text` with the top left of its first letter at `at`.
pub fn write(out: &mut Vec<Shape>, text: &str, at: [f32; 2], size: f32, weight: Weight, color: Color) {
    let unit = size / 6.0;
    let mut x = at[0];
    for c in text.chars() {
        let Some((wide, paths)) = strokes(c) else {
            x += if c == ' ' { SPACE * unit } else { 0.0 };
            continue;
        };
        let bridge = weight == Weight::Stencil && BRIDGED.contains(c.to_ascii_uppercase());
        for path in paths.split(',') {
            stroke(path, wide, weight.width(), bridge, |a, b| {
                let place = |p: [f32; 2]| [x + p[0] * unit, at[1] + p[1] * unit];
                out.push(Shape::line(place(a), place(b), weight.width() * unit, color));
            });
        }
        x += (wide * NARROW + GAP) * unit;
    }
}

/// Gives the straight parts of one stroke, long enough at their ends to meet without a notch.
fn stroke(path: &str, wide: f32, width: f32, bridge: bool, mut line: impl FnMut([f32; 2], [f32; 2])) {
    let number = |b: u8| f32::from(b - b'0');
    let p: Vec<[f32; 2]> =
        path.split(' ').map(|p| [number(p.as_bytes()[0]) * NARROW, number(p.as_bytes()[1])]).collect();
    let half = width / 2.0;
    let ways: Vec<[f32; 2]> = p
        .windows(2)
        .map(|w| {
            let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
            let long = d[0].hypot(d[1]);
            [d[0] / long, d[1] / long]
        })
        .collect();
    if ways.is_empty() {
        return line([p[0][0], p[0][1] - half], [p[0][0], p[0][1] + half]);
    }
    let closed = p[0] == p[p.len() - 1];
    // Where two parts meet at an angle, each goes on for half its width times the tangent of half the angle.
    let more = |before: Option<&[f32; 2]>, after: Option<&[f32; 2]>| match (before, after) {
        (Some(a), Some(b)) => {
            let turn = (a[0] * b[1] - a[1] * b[0]).abs().atan2(a[0] * b[0] + a[1] * b[1]);
            half * (turn.min(std::f32::consts::FRAC_PI_2) / 2.0).tan()
        }
        _ => half,
    };
    let around = |n: usize| if closed { ways.get(n) } else { None };
    let last = ways.len() - 1;
    for (n, way) in ways.iter().enumerate() {
        let before = if n > 0 { ways.get(n - 1) } else { around(last) };
        let after = if n < last { ways.get(n + 1) } else { around(0) };
        let (first, then) = (more(before, Some(way)), more(Some(way), after));
        let a = [p[n][0] - way[0] * first, p[n][1] - way[1] * first];
        let b = [p[n + 1][0] + way[0] * then, p[n + 1][1] + way[1] * then];
        let (middle, hole) = (wide * NARROW / 2.0, 0.42);
        let (low, high) = (a[0].min(b[0]), a[0].max(b[0]));
        if bridge && way[1] == 0.0 && low < middle - hole && high > middle + hole {
            line([low, a[1]], [middle - hole, a[1]]);
            line([middle + hole, a[1]], [high, a[1]]);
        } else {
            line(a, b);
        }
    }
}

/// `text` in lines that are no wider than `most`.
pub fn wrap(text: &str, size: f32, most: f32) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace().flat_map(|w| broken(w, size, most)) {
        let last = lines.last_mut().expect("never empty");
        let longer = if last.is_empty() { word.clone() } else { format!("{last} {word}") };
        if last.is_empty() || width(&longer, size) <= most {
            *last = longer;
        } else {
            lines.push(word);
        }
    }
    lines
}

/// A word in pieces that are no wider than `most`.
fn broken(word: &str, size: f32, most: f32) -> Vec<String> {
    let mut pieces = vec![String::new()];
    for c in word.chars() {
        let last = pieces.last_mut().expect("never empty");
        if !last.is_empty() && width(&format!("{last}{c}"), size) > most {
            pieces.push(c.into());
        } else {
            last.push(c);
        }
    }
    pieces
}

/// Whether every letter of `text` can be written.
pub fn knows(text: &str) -> bool {
    text.chars().all(|c| c == ' ' || strokes(c).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_stay_in_their_place() {
        for c in (' '..='~').filter(|c| strokes(*c).is_some()) {
            let text = c.to_string();
            for weight in [Weight::Plain, Weight::Bold, Weight::Stencil] {
                let mut out = Vec::new();
                write(&mut out, &text, [10.0, 10.0], 60.0, weight, [1.0; 4]);
                assert!(!out.is_empty(), "{c}");
                let most = 10.0 + width(&text, 60.0) + 8.0;
                for p in out.iter().flat_map(|s| [s.from, s.to]) {
                    assert!(p[0] >= 2.0 && p[0] <= most, "{c} is at {p:?}, wider than {most}");
                    assert!(p[1] >= 2.0 && p[1] <= 86.0, "{c} is at {p:?}");
                }
            }
        }
        assert!(knows("ABC xyz 019 ä") && !knows("ж"));
    }

    #[test]
    fn a_stencil_has_bridges() {
        let count = |w| {
            let mut out = Vec::new();
            write(&mut out, "O", [0.0; 2], 6.0, w, [1.0; 4]);
            out.len()
        };
        assert_eq!([count(Weight::Bold), count(Weight::Stencil)], [8, 10]);
    }

    #[test]
    fn lines_are_no_wider_than_asked() {
        let lines = wrap("one two three four five six seven", 12.0, 90.0);
        assert!(lines.len() > 1 && lines.iter().all(|l| width(l, 12.0) <= 90.0));
        assert_eq!(lines.join(" "), "one two three four five six seven");
    }
}
