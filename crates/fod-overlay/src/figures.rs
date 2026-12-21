//! How well the game runs, in the top right corner: only the pictures a second, or all there is to know.

use crate::letters::{self, Weight};
use crate::pages::Painter;
use crate::shape::{COAL, Color, DANGER, FOG, IRON, MUTED, SIGNAL, thin};
use crate::{Overlay, Shape};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Figures {
    #[default]
    Off,
    /// Pictures a second.
    Rate,
    All,
}

impl Figures {
    /// What comes after it, and before the first one again.
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Rate,
            Self::Rate => Self::All,
            Self::All => Self::Off,
        }
    }
}

/// One line: what it is, and up to three values. An empty one keeps its place.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub name: &'static str,
    pub values: Vec<String>,
}

impl Line {
    pub fn new(name: &'static str, values: impl IntoIterator<Item = String>) -> Self {
        Self { name, values: values.into_iter().collect() }
    }
}

/// What is known now. Times are in milliseconds.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Facts {
    /// Pictures a second.
    pub rate: f32,
    /// The same for the slowest hundredth and thousandth.
    pub low: Option<(f32, f32)>,
    pub apart: f32,
    pub longest: f32,
    /// Pictures of the last minute that were not ready in time.
    pub late: u32,
    /// How far apart they should be.
    pub due: f32,
    /// How far apart the last ones were, the newest last.
    pub times: Vec<f32>,
    pub groups: Vec<Vec<Line>>,
    /// At the very end, small.
    pub names: Vec<String>,
}

/// The panel, on a screen of 1280 by 720 whose top right corner is the window's.
const WIDE: f32 = 292.0;
const EDGE: f32 = 12.0;
const INSIDE: f32 = 12.0;
const LINE: f32 = 16.0;
const SIZE: f32 = 8.5;
const GRAPH: f32 = 46.0;
/// How far apart the ends of the three values are.
const COLUMN: f32 = 70.0;
/// As many pictures as the graph shows.
pub const TIMES: usize = 134;

fn color(time: f32, due: f32) -> Color {
    match time / due.max(0.1) {
        ..1.4 => FOG,
        ..2.4 => SIGNAL,
        _ => DANGER,
    }
}

impl Overlay {
    pub(crate) fn lay_figures(&self) -> Vec<Shape> {
        match self.settings.figures {
            Figures::Off => Vec::new(),
            Figures::Rate => self.rate(),
            Figures::All => self.all(),
        }
    }

    fn rate(&self) -> Vec<Shape> {
        let f = &self.facts;
        let mut p = Painter::corner(self.size);
        let main = format!("{:.0} FPS", f.rate);
        let low = f.low.map(|(a, b)| format!("1% {a:.0}   0.1% {b:.0}")).unwrap_or_default();
        let (size, small) = (12.0, 9.0);
        // As wide as three digits, so that it does not jump about.
        let first = letters::width("000 FPS", size).max(letters::width(&main, size));
        let second = if low.is_empty() { 0.0 } else { letters::width(&low, small) + 14.0 };
        let wide = first + second + 2.0 * INSIDE;
        let x = 1280.0 - EDGE - wide;
        p.add(Shape::cut([x, EDGE, wide, 28.0], 6.0, thin(COAL, 0.72)));
        p.text(&main, [x + INSIDE, EDGE + 8.0], size, Weight::Bold, SIGNAL);
        p.text(&low, [x + INSIDE + first + 14.0, EDGE + 9.5], small, Weight::Plain, FOG);
        p.out.shapes
    }

    fn all(&self) -> Vec<Shape> {
        let f = &self.facts;
        let mut p = Painter::corner(self.size);
        let lines: usize = f.groups.iter().map(Vec::len).sum();
        let high =
            60.0 + GRAPH + lines as f32 * LINE + f.groups.len() as f32 * 9.0 + f.names.len() as f32 * 13.0 + 10.0;
        let (left, right) = (1280.0 - EDGE - WIDE + INSIDE, 1280.0 - EDGE - INSIDE);
        let panel = [1280.0 - EDGE - WIDE, EDGE, WIDE, high];
        p.add(Shape::cut(panel, 9.0, thin(COAL, 0.78)));
        p.add(Shape::cut(panel, 9.0, IRON).frame(1.5));

        let end = |p: &mut Painter, text: &str, x: f32, y: f32, color: Color| {
            p.text(text, [x - letters::width(text, SIZE), y], SIZE, Weight::Plain, color);
        };
        p.text(&format!("{:.0} FPS", f.rate), [left, EDGE + 13.0], 17.0, Weight::Bold, SIGNAL);
        if let Some((a, b)) = f.low {
            end(&mut p, &format!("1% {a:.0}"), right - COLUMN, EDGE + 13.0, FOG);
            end(&mut p, &format!("0.1% {b:.0}"), right, EDGE + 13.0, FOG);
        }
        end(&mut p, &format!("{:.1} MS", f.apart), right - COLUMN, EDGE + 27.0, MUTED);
        end(&mut p, &format!("MOST {:.1}", f.longest), right, EDGE + 27.0, color(f.longest, f.due));

        // The time between pictures: a line where it should be, and twice as much at the top.
        let foot = EDGE + 42.0 + GRAPH;
        let top = f.due.max(1.0) * 2.0;
        let place = |time: f32| foot - GRAPH * (time / top).min(1.0);
        let step = (right - left) / TIMES as f32;
        p.add(Shape::round([left, foot - GRAPH, right - left, GRAPH], 0.0, thin(IRON, 0.55)));
        let times = &f.times[f.times.len().saturating_sub(TIMES)..];
        for (n, time) in times.iter().enumerate() {
            let x = right - (times.len() - n) as f32 * step;
            let y = place(*time);
            p.add(Shape::round([x, y, step * 0.8, foot - y], 0.0, thin(color(*time, f.due), 0.75)));
        }
        p.add(Shape::line([left, place(f.due)], [right, place(f.due)], 1.0, thin(SIGNAL, 0.8)));

        let mut y = foot + 8.0;
        let late = Line::new("LATE IN THE LAST MINUTE", [f.late.to_string()]);
        for (n, line) in std::iter::once(&late).chain(f.groups.iter().flatten()).enumerate() {
            let begins = f.groups.iter().scan(1, |at, g| Some(std::mem::replace(at, *at + g.len()))).any(|at| at == n);
            if begins {
                p.add(Shape::line([left, y + 1.0], [right, y + 1.0], 1.0, IRON));
                y += 9.0;
            }
            let bad = n == 0 && f.late > 0;
            p.text(line.name, [left, y], SIZE, Weight::Plain, MUTED);
            for (k, v) in line.values.iter().rev().enumerate() {
                end(&mut p, v, right - k as f32 * COLUMN, y, if bad { SIGNAL } else { FOG });
            }
            y += LINE;
        }
        for name in &f.names {
            p.text(name, [left, y], 7.0, Weight::Plain, thin(MUTED, 0.8));
            y += 13.0;
        }
        p.out.shapes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Answer, Input, Settings};

    fn facts() -> Facts {
        Facts {
            rate: 119.6,
            low: Some((101.0, 88.0)),
            due: 8.3,
            times: vec![8.3; 400],
            groups: vec![vec![Line::new("CPU", ["100 %".into(), "OURS 100 %".into()])]; 3],
            names: vec!["A CARD".into()],
            ..Facts::default()
        }
    }

    #[test]
    fn one_key_goes_through_all_of_them() {
        let mut o = Overlay::new(Settings::default());
        for (now, drawn) in [(Figures::Rate, true), (Figures::All, true), (Figures::Off, false)] {
            assert_eq!(o.give(Input::Figures), Answer::Changed);
            assert_eq!(o.settings.figures, now);
            assert_eq!(!o.draw(1280.0, 720.0).is_empty(), drawn);
            assert!(!o.takes(), "the game goes on");
        }
    }

    #[test]
    fn they_stay_in_their_corner() {
        for figures in [Figures::Rate, Figures::All] {
            for (w, h) in [(1280.0, 720.0), (2560.0, 1600.0), (3440.0, 1440.0), (640.0, 720.0)] {
                let mut o = Overlay::new(Settings { figures, ..Settings::default() });
                o.facts = facts();
                let shapes = o.draw(w, h);
                assert!(!shapes.is_empty());
                for s in shapes {
                    let (x0, x1) = (s.from[0].min(s.to[0]), s.from[0].max(s.to[0]));
                    assert!(x0 >= w * 0.5 && x1 <= w && s.from[1].min(s.to[1]) >= 0.0, "{w} x {h}: {s:?}");
                    assert!(s.from[1].max(s.to[1]) <= h * 0.75, "{w} x {h}: {s:?}");
                }
            }
        }
    }
}
