//! Pictures of buttons and keys, all of our own shapes and plain letters.

use crate::letters::{self, Weight};
use crate::shape::{COAL, Color, FOG, IRON, MUTED, SIGNAL, Shape, rgb};
use serde::{Deserialize, Serialize};

/// The buttons the game has a picture of.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Button {
    Cross,
    Circle,
    Square,
    Triangle,
    L1,
    R1,
    L2,
    R2,
    L3,
    R3,
    Start,
    Select,
    Pad,
    Up,
    Down,
    Left,
    Right,
}

/// Whose buttons are shown.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    #[default]
    Keyboard,
    Xbox,
    PlayStation,
    Nintendo,
}

/// A key of the keyboard or a part of the mouse.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cap {
    Text(&'static str),
    Enter,
    Space,
    /// Across and down.
    Arrow(f32, f32),
    MouseLeft,
    MouseRight,
    MouseMiddle,
    Wheel,
}

/// The side of the square that pictures are drawn in here.
const SIDE: f32 = 64.0;

const GREEN: Color = rgb(0x8DB255);
const RED: Color = rgb(0xCF5A48);
const BLUE: Color = rgb(0x6A9BC3);
const YELLOW: Color = rgb(0xE0B541);
const PINK: Color = rgb(0xC98AA8);

fn middle(out: &mut Vec<Shape>, text: &str, at: [f32; 2], size: f32, color: Color) {
    let wide = letters::width(text, size);
    letters::write(out, text, [at[0] - wide / 2.0, at[1] - size / 2.0], size, Weight::Bold, color);
}

/// As large as fits.
fn fitted(out: &mut Vec<Shape>, text: &str, at: [f32; 2], most: f32, size: f32, color: Color) {
    let size = size.min(size * most / letters::width(text, size).max(1.0));
    middle(out, text, at, size, color);
}

fn arrow(out: &mut Vec<Shape>, at: [f32; 2], way: (f32, f32), size: f32, color: Color) {
    let (x, y) = way;
    let tip = [at[0] + x * size, at[1] + y * size];
    let back = [at[0] - x * size, at[1] - y * size];
    out.push(Shape::round_line(back, tip, size * 0.42, color));
    for side in [-1.0, 1.0] {
        let end = [tip[0] - (x + y * side) * size * 0.85, tip[1] - (y + x * side) * size * 0.85];
        out.push(Shape::round_line(tip, end, size * 0.42, color));
    }
}

/// A key, `wide` by 64.
fn cap(out: &mut Vec<Shape>, wide: f32) {
    out.push(Shape::cut([3.0, 5.0, wide - 6.0, 56.0], 8.0, COAL));
    out.push(Shape::cut([3.0, 3.0, wide - 6.0, 52.0], 8.0, IRON));
    out.push(Shape::cut([3.0, 3.0, wide - 6.0, 52.0], 8.0, FOG).frame(3.5));
}

fn mouse(out: &mut Vec<Shape>, part: Cap) {
    let body = [13.0, 3.0, 38.0, 58.0];
    out.push(Shape::round(body, 18.0, IRON));
    match part {
        Cap::MouseLeft => out.push(Shape::round([15.0, 5.0, 16.0, 24.0], 14.0, SIGNAL)),
        Cap::MouseRight => out.push(Shape::round([33.0, 5.0, 16.0, 24.0], 14.0, SIGNAL)),
        _ => {}
    }
    out.push(Shape::round(body, 18.0, FOG).frame(3.5));
    out.push(Shape::line([14.0, 30.0], [50.0, 30.0], 3.0, FOG));
    let wheel = if matches!(part, Cap::MouseMiddle | Cap::Wheel) { SIGNAL } else { FOG };
    if part == Cap::Wheel {
        out.push(Shape::round([26.0, 9.0, 12.0, 34.0], 6.0, IRON));
        arrow(out, [32.0, 16.0], (0.0, -1.0), 4.5, wheel);
        arrow(out, [32.0, 36.0], (0.0, 1.0), 4.5, wheel);
    } else {
        out.push(Shape::round([27.0, 11.0, 10.0, 16.0], 5.0, COAL));
        out.push(Shape::round([29.0, 12.0, 6.0, 14.0], 3.0, wheel));
    }
}

/// How wide a key is that is `size` high.
pub fn cap_width(c: Cap, size: f32) -> f32 {
    let wide = match c {
        Cap::Text(t) => (letters::width(t, 24.0) + 30.0).max(SIDE),
        Cap::Space => 100.0,
        _ => SIDE,
    };
    wide * size / SIDE
}

/// Draws a key with its top left at `at`.
pub fn key(out: &mut Vec<Shape>, c: Cap, at: [f32; 2], size: f32) {
    let mut own = Vec::new();
    let wide = cap_width(c, SIDE);
    on_cap(&mut own, c, wide, 24.0);
    out.extend(own.into_iter().map(|s| s.placed(size / SIDE, at)));
}

fn on_cap(out: &mut Vec<Shape>, c: Cap, wide: f32, size: f32) {
    if matches!(c, Cap::MouseLeft | Cap::MouseRight | Cap::MouseMiddle | Cap::Wheel) {
        return mouse(out, c);
    }
    cap(out, wide);
    let at = [wide / 2.0, 29.0];
    match c {
        Cap::Text(t) => fitted(out, t, at, wide - 22.0, size, FOG),
        Cap::Enter => {
            let line = |a, b| Shape::round_line(a, b, 5.0, FOG);
            out.extend([
                line([46.0, 17.0], [46.0, 34.0]),
                line([46.0, 34.0], [19.0, 34.0]),
                line([19.0, 34.0], [28.0, 25.0]),
                line([19.0, 34.0], [28.0, 43.0]),
            ]);
        }
        Cap::Space => {
            let (left, right) = (wide / 2.0 - 17.0, wide / 2.0 + 17.0);
            let line = |a, b| Shape::round_line(a, b, 5.0, FOG);
            out.extend([
                line([left, 26.0], [left, 37.0]),
                line([left, 37.0], [right, 37.0]),
                line([right, 37.0], [right, 26.0]),
            ]);
        }
        Cap::Arrow(x, y) => arrow(out, at, (x, y), 12.0, FOG),
        _ => {}
    }
}

/// The key that does what a button does, in a menu or while playing; `None` if no key does.
fn cap_of(b: Button, menu: bool) -> Option<Cap> {
    Some(match (b, menu) {
        (Button::Cross, true) => Cap::Enter,
        (Button::Cross, false) => Cap::Space,
        (Button::Circle, true) => Cap::Text("ESC"),
        (Button::Circle, false) => Cap::Text("C"),
        (Button::Square, true) => Cap::Text("R"),
        (Button::Square, false) => Cap::Text("F"),
        (Button::Triangle, true) => Cap::Text("F"),
        (Button::Triangle, false) => Cap::Text("2"),
        (Button::L1, _) => Cap::Text("Q"),
        (Button::R1, _) => Cap::Text("E"),
        (Button::Start, true) => Cap::Text("P"),
        (Button::Start, false) => Cap::Text("ESC"),
        (Button::Select, _) => Cap::Text("TAB"),
        (Button::Up, _) => Cap::Arrow(0.0, -1.0),
        (Button::Down, _) => Cap::Arrow(0.0, 1.0),
        (Button::Left, _) => Cap::Arrow(-1.0, 0.0),
        (Button::Right, _) => Cap::Arrow(1.0, 0.0),
        _ => return None,
    })
}

fn disc(out: &mut Vec<Shape>, ring: Color) {
    out.push(Shape::disc([32.0; 2], 30.0, COAL));
    out.push(Shape::disc([32.0; 2], 29.0, ring).frame(4.0));
}

/// The four on the right of a controller.
fn face(out: &mut Vec<Shape>, b: Button, look: Look) {
    let at = [32.0; 2];
    if look == Look::PlayStation {
        disc(out, MUTED);
        let line = |a, b, c| Shape::round_line(a, b, 5.5, c);
        match b {
            Button::Cross => {
                out.extend([line([22.0, 22.0], [42.0, 42.0], BLUE), line([42.0, 22.0], [22.0, 42.0], BLUE)])
            }
            Button::Circle => out.push(Shape::disc(at, 14.5, RED).frame(5.5)),
            Button::Square => out.push(Shape::round([19.5, 19.5, 25.0, 25.0], 2.0, PINK).frame(5.5)),
            _ => out.extend([
                line([32.0, 17.5], [45.5, 40.5], GREEN),
                line([45.5, 40.5], [18.5, 40.5], GREEN),
                line([18.5, 40.5], [32.0, 17.5], GREEN),
            ]),
        }
        return;
    }
    // By place, not by letter: the lowest button is the lowest on every controller.
    let place = match b {
        Button::Cross => 0,
        Button::Circle => 1,
        Button::Square => 2,
        _ => 3,
    };
    if look == Look::Xbox {
        let color = [GREEN, RED, BLUE, YELLOW][place];
        disc(out, color);
        middle(out, ["A", "B", "X", "Y"][place], at, 27.0, color);
    } else {
        out.push(Shape::disc(at, 30.0, COAL));
        out.push(Shape::disc(at, 28.5, FOG));
        middle(out, ["B", "A", "Y", "X"][place], at, 27.0, COAL);
    }
}

fn shoulder(out: &mut Vec<Shape>, text: &str, second: bool) {
    let r = if second { [3.0, 8.0, 58.0, 48.0] } else { [2.0, 15.0, 60.0, 34.0] };
    let corner = if second { 18.0 } else { 9.0 };
    out.push(Shape::round(r, corner, COAL));
    out.push(Shape::round(r, corner, FOG).frame(3.5));
    fitted(out, text, [32.0; 2], 38.0, 21.0, FOG);
}

fn directions(out: &mut Vec<Shape>, way: Option<(f32, f32)>) {
    for (grown, color) in [(3.0, COAL), (0.0, MUTED)] {
        let (a, b) = (4.0 + 3.0 - grown, 22.0 - grown);
        out.push(Shape::round([a, b, 64.0 - 2.0 * a, 64.0 - 2.0 * b], 4.0, color));
        out.push(Shape::round([b, a, 64.0 - 2.0 * b, 64.0 - 2.0 * a], 4.0, color));
    }
    let ways = [(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)];
    for w in ways {
        let at = [32.0 + w.0 * 16.5, 32.0 + w.1 * 16.5];
        if way == Some(w) {
            out.push(Shape::round([at[0] - 9.0, at[1] - 9.0, 18.0, 18.0], 4.0, SIGNAL));
        }
        arrow(out, at, w, 4.5, COAL);
    }
}

fn stick(out: &mut Vec<Shape>, side: &str) {
    out.push(Shape::disc([32.0; 2], 30.0, COAL));
    out.push(Shape::disc([32.0; 2], 29.0, MUTED).frame(3.0));
    out.push(Shape::disc([32.0; 2], 22.0, IRON));
    out.push(Shape::disc([32.0; 2], 22.0, FOG).frame(3.0));
    middle(out, side, [32.0; 2], 20.0, FOG);
}

fn small(out: &mut Vec<Shape>, start: bool, look: Look) {
    let line = |a, b| Shape::round_line(a, b, 5.0, FOG);
    match look {
        Look::Xbox => {
            disc(out, MUTED);
            if start {
                out.extend([22.0, 32.0, 42.0].map(|y| line([21.0, y], [43.0, y])));
            } else {
                out.push(Shape::round([17.0, 19.0, 21.0, 17.0], 3.0, FOG).frame(4.0));
                out.push(Shape::round([26.0, 27.0, 21.0, 17.0], 3.0, COAL));
                out.push(Shape::round([26.0, 27.0, 21.0, 17.0], 3.0, FOG).frame(4.0));
            }
        }
        Look::Nintendo => {
            disc(out, MUTED);
            out.push(line([20.0, 32.0], [44.0, 32.0]));
            if start {
                out.push(line([32.0, 20.0], [32.0, 44.0]));
            }
        }
        _ => {
            let r = [1.0, 18.0, 62.0, 28.0];
            out.push(Shape::round(r, 14.0, COAL));
            out.push(Shape::round(r, 14.0, FOG).frame(3.0));
            fitted(out, if start { "START" } else { "SELECT" }, [32.0; 2], 45.0, 14.0, FOG);
        }
    }
}

/// The picture of a button in a square of 1 by 1.
pub fn button(b: Button, look: Look, menu: bool) -> Vec<Shape> {
    let mut out = Vec::new();
    draw(&mut out, b, look, menu);
    out.into_iter().map(|s| s.placed(1.0 / SIDE, [0.0; 2])).collect()
}

fn draw(out: &mut Vec<Shape>, b: Button, look: Look, menu: bool) {
    if look == Look::Keyboard {
        if let Some(c) = cap_of(b, menu) {
            return on_cap(out, c, SIDE, 30.0);
        }
        if b == Button::Pad {
            for (x, y) in [(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)] {
                let at = [32.0 + x * 20.0, if y < 0.0 { 20.0 } else { 44.0 }];
                out.push(Shape::cut([at[0] - 9.5, at[1] - 10.5, 19.0, 21.0], 4.0, IRON));
                out.push(Shape::cut([at[0] - 9.5, at[1] - 10.5, 19.0, 21.0], 4.0, FOG).frame(2.0));
                arrow(out, at, (x, y), 4.5, FOG);
            }
            return;
        }
        // No key does this: it is named as the console has it.
        return draw(out, b, Look::PlayStation, menu);
    }
    let named = |names: [&'static str; 3]| match look {
        Look::Xbox => names[0],
        Look::Nintendo => names[1],
        _ => names[2],
    };
    match b {
        Button::Cross | Button::Circle | Button::Square | Button::Triangle => face(out, b, look),
        Button::L1 => shoulder(out, named(["LB", "L", "L1"]), false),
        Button::R1 => shoulder(out, named(["RB", "R", "R1"]), false),
        Button::L2 => shoulder(out, named(["LT", "ZL", "L2"]), true),
        Button::R2 => shoulder(out, named(["RT", "ZR", "R2"]), true),
        Button::L3 => stick(out, "L"),
        Button::R3 => stick(out, "R"),
        Button::Start => small(out, true, look),
        Button::Select => small(out, false, look),
        Button::Pad => directions(out, None),
        Button::Up => directions(out, Some((0.0, -1.0))),
        Button::Down => directions(out, Some((0.0, 1.0))),
        Button::Left => directions(out, Some((-1.0, 0.0))),
        Button::Right => directions(out, Some((1.0, 0.0))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::picture;

    const ALL: [Button; 17] = {
        use Button::*;
        [Cross, Circle, Square, Triangle, L1, R1, L2, R2, L3, R3, Start, Select, Pad, Up, Down, Left, Right]
    };

    #[test]
    fn every_picture_fits_and_differs_from_the_others() {
        for look in [Look::Keyboard, Look::Xbox, Look::PlayStation, Look::Nintendo] {
            let mut seen = Vec::new();
            for b in ALL {
                let shapes: Vec<_> = button(b, look, true).into_iter().map(|s| s.placed(64.0, [8.0, 8.0])).collect();
                let p = picture(&shapes, 80, 80);
                let alpha = |x: usize, y: usize| p[(y * 80 + x) * 4 + 3];
                let edge = (0..80).any(|n| [(n, 5), (n, 74), (5, n), (74, n)].iter().any(|&(x, y)| alpha(x, y) > 0));
                assert!(!edge, "{b:?} of {look:?} is too large");
                assert!(p.as_chunks::<4>().0.iter().filter(|p| p[3] > 200).count() > 600, "{b:?} of {look:?} is empty");
                assert!(!seen.contains(&p), "{b:?} of {look:?} looks like another");
                seen.push(p);
            }
        }
    }

    #[test]
    fn keys_depend_on_what_has_them() {
        assert_ne!(button(Button::Cross, Look::Keyboard, true), button(Button::Cross, Look::Keyboard, false));
        assert_eq!(button(Button::Cross, Look::Xbox, true), button(Button::Cross, Look::Xbox, false));
    }
}
