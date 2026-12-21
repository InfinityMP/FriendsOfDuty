//! Our own options, drawn over the game: what they are, where they stand, and what the player does with them.
//!
//! Nothing here knows of windows, controllers or the game. Whoever has them gives `Input` and the size of the window,
//! and gets shapes to draw and settings to follow.

pub mod buttons;
pub mod chord;
pub mod figures;
pub mod letters;
mod message;
mod pages;
pub mod shape;

use buttons::Look;
use figures::{Facts, Figures};
pub use message::Ask;
use serde::{Deserialize, Serialize};
pub use shape::Shape;

/// Whose buttons the player wants to see.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Those of whatever was used last.
    #[default]
    Automatic,
    Keyboard,
    Xbox,
    PlayStation,
    Nintendo,
}

/// What a window of another shape than the console's shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Picture {
    /// 16 to 9, with black beside it.
    #[default]
    Console,
    /// More of the world, up to the window's edges.
    Fill,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub full_screen: bool,
    /// Pictures a second.
    pub rate: u32,
    /// How many lines the game's picture has.
    pub lines: u32,
    pub smooth: bool,
    pub picture: Picture,
    /// Whether what stands on the screen is as wide as the window, instead of keeping its shape.
    pub wide_hud: bool,
    /// Of 100.
    pub volume: u32,
    /// No sound while another window is in front.
    pub quiet_behind: bool,
    /// Of 100, which is the usual speed. In the file its name is not `mouse`: that was counted in twentieths of this.
    #[serde(rename = "mouse_speed")]
    pub mouse: u32,
    pub buttons: Style,
    /// How well it runs, in the corner.
    pub figures: Figures,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            full_screen: false,
            rate: 60,
            lines: 1080,
            smooth: true,
            picture: Picture::default(),
            wide_hud: false,
            volume: 100,
            quiet_behind: false,
            mouse: 100,
            buttons: Style::default(),
            figures: Figures::default(),
        }
    }
}

pub const RATES: [u32; 3] = [30, 60, 120];
pub const LINES: [u32; 5] = [720, 1080, 1440, 2160, 2880];
/// Wide, as mice differ: some send ten times as many steps as others.
pub const MOUSE: std::ops::RangeInclusive<u32> = 5..=1000;

impl Settings {
    /// Takes what a file says only where it makes sense.
    pub fn checked(mut self) -> Self {
        let usual = Self::default();
        if !RATES.contains(&self.rate) {
            self.rate = usual.rate;
        }
        self.lines = self.lines.clamp(180, LINES[LINES.len() - 1]);
        self.volume = self.volume.min(100);
        self.mouse = self.mouse.clamp(*MOUSE.start(), *MOUSE.end());
        self
    }

    /// How much finer than the console the game is drawn.
    pub fn scale(&self) -> f32 {
        self.lines as f32 / 720.0
    }
}

/// What the player does, whatever with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Input {
    Toggle,
    /// The figures of how well it runs: the next kind of them.
    Figures,
    Up,
    Down,
    Left,
    Right,
    Accept,
    Back,
    Before,
    Next,
    /// The mouse, in points of the window.
    Point(f32, f32),
    Press,
    Release,
}

/// What came of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Nothing,
    /// The settings are not what they were.
    Changed,
    Quit,
    /// To the message: yes, or that it is read.
    Yes,
    No,
}

/// Something the mouse can point at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Spot {
    Tab(usize),
    Row(usize),
    Less(usize),
    More(usize),
    /// A slider, from its left end to its right one.
    Slider(usize),
    Before,
    Next,
    Close,
    /// The answers to a message.
    Yes,
    No,
}

#[derive(Default)]
pub struct Overlay {
    pub settings: Settings,
    pub open: bool,
    /// What the player used last.
    pub device: Look,
    /// Whether a menu of the game has the keys, and not the soldier.
    pub menu: bool,
    /// How well it runs now, for the corner.
    pub facts: Facts,
    message: Option<message::Message>,
    page: usize,
    row: usize,
    /// Asked to close the game once; the second time counts.
    sure: bool,
    pointer: Option<[f32; 2]>,
    slides: Option<usize>,
    size: [f32; 2],
}

impl Overlay {
    pub fn new(settings: Settings) -> Self {
        Self { settings, size: [1280.0, 720.0], menu: true, ..Self::default() }
    }

    /// Whose buttons to show now.
    pub fn look(&self) -> Look {
        match self.settings.buttons {
            Style::Automatic => self.device,
            Style::Keyboard => Look::Keyboard,
            Style::Xbox => Look::Xbox,
            Style::PlayStation => Look::PlayStation,
            Style::Nintendo => Look::Nintendo,
        }
    }

    /// What to draw over a window of this size.
    pub fn draw(&mut self, width: f32, height: f32) -> Vec<Shape> {
        self.size = [width, height];
        let mut shapes = self.lay_figures();
        if self.open {
            shapes.extend(self.lay_out().shapes);
        }
        shapes.extend(self.lay_message().into_iter().flat_map(|l| l.shapes));
        shapes
    }

    /// Whether what the player does is for us, and not for the game.
    pub fn takes(&self) -> bool {
        self.open || self.asks()
    }

    pub fn give(&mut self, i: Input) -> Answer {
        if let Input::Point(x, y) = i {
            self.pointer = Some([x, y]);
        }
        if i == Input::Figures {
            self.settings.figures = self.settings.figures.next();
            return Answer::Changed;
        }
        if self.asks() {
            return self.reply(i);
        }
        if i == Input::Toggle {
            self.open = !self.open;
            (self.sure, self.slides) = (false, None);
            return Answer::Nothing;
        }
        if !self.open {
            return Answer::Nothing;
        }
        let before = self.settings.clone();
        let quits = self.follow(i);
        if quits {
            Answer::Quit
        } else if self.settings != before {
            Answer::Changed
        } else {
            Answer::Nothing
        }
    }

    fn follow(&mut self, i: Input) -> bool {
        let rows = self.rows().len();
        let sure = self.sure;
        if !matches!(i, Input::Point(..) | Input::Release) {
            self.sure = false;
        }
        match i {
            Input::Up if rows > 0 => self.row = (self.row + rows - 1) % rows,
            Input::Down if rows > 0 => self.row = (self.row + 1) % rows,
            Input::Left => self.step(self.row, -1, false),
            Input::Right => self.step(self.row, 1, false),
            Input::Accept => return self.accept(self.row, sure),
            Input::Back => self.open = false,
            Input::Before => self.turn(pages::NAMES.len() - 1),
            Input::Next => self.turn(1),
            Input::Point(..) => {
                if let Some(n) = self.slides {
                    self.slide(n);
                } else if let Some(Spot::Row(n) | Spot::Less(n) | Spot::More(n) | Spot::Slider(n)) = self.under() {
                    self.sure &= n == self.row;
                    self.row = n;
                }
            }
            Input::Press => match self.under() {
                Some(Spot::Tab(n)) => (self.page, self.row) = (n, 0),
                Some(Spot::Row(n)) => return self.accept(n, sure),
                Some(Spot::Less(n)) => self.step(n, -1, true),
                Some(Spot::More(n)) => self.step(n, 1, true),
                Some(Spot::Slider(n)) => {
                    self.slides = Some(n);
                    self.slide(n);
                }
                Some(Spot::Before) => self.turn(pages::NAMES.len() - 1),
                Some(Spot::Next) => self.turn(1),
                Some(Spot::Close) => self.open = false,
                Some(Spot::Yes | Spot::No) | None => {}
            },
            Input::Release => self.slides = None,
            _ => {}
        }
        false
    }

    fn turn(&mut self, by: usize) {
        self.page = (self.page + by) % pages::NAMES.len();
        self.row = 0;
    }

    /// What the mouse points at.
    fn under(&self) -> Option<Spot> {
        let [x, y] = self.pointer?;
        let inside = |r: &[f32; 4]| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3];
        // What lies on top comes last.
        let layout = if self.asks() { self.lay_message()? } else { self.lay_out() };
        layout.spots.into_iter().rev().find(|s| inside(&s.1)).map(|s| s.0)
    }

    fn slide(&mut self, n: usize) {
        let Some([x, _]) = self.pointer else { return };
        let place = self.lay_out().spots.into_iter().find(|s| s.0 == Spot::Slider(n));
        if let Some((_, r)) = place {
            self.set_part(n, ((x - r[0]) / r[2]).clamp(0.0, 1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened() -> Overlay {
        let mut o = Overlay::new(Settings::default());
        o.give(Input::Toggle);
        o.draw(1280.0, 720.0);
        o
    }

    fn middle(o: &Overlay, s: Spot) -> Input {
        let r = o.lay_out().spots.into_iter().find(|x| x.0 == s).expect("it is there").1;
        Input::Point(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
    }

    #[test]
    fn it_draws_only_when_open() {
        let mut o = Overlay::new(Settings::default());
        assert!(o.draw(1280.0, 720.0).is_empty());
        assert_eq!(o.give(Input::Right), Answer::Nothing);
        o.give(Input::Toggle);
        assert!(!o.draw(1280.0, 720.0).is_empty());
        o.give(Input::Back);
        assert!(!o.open);
    }

    #[test]
    fn keys_change_settings() {
        let mut o = opened();
        assert_eq!(o.give(Input::Accept), Answer::Changed);
        assert!(o.settings.full_screen);
        o.give(Input::Down);
        assert_eq!(o.give(Input::Right), Answer::Changed);
        assert_eq!(o.settings.rate, 120);
        assert_eq!(o.give(Input::Right), Answer::Nothing, "there is nothing beyond the last");
        o.give(Input::Next);
        assert_eq!(o.give(Input::Right), Answer::Nothing);
        assert_eq!(o.give(Input::Left), Answer::Changed);
        assert_eq!(o.settings.volume, 95);
    }

    #[test]
    fn the_mouse_reaches_everything() {
        for size in [[1280.0, 720.0], [1280.0, 800.0], [3440.0, 1440.0], [640.0, 720.0]] {
            let mut o = opened();
            o.draw(size[0], size[1]);
            for page in 0..pages::NAMES.len() {
                let at = middle(&o, Spot::Tab(page));
                o.give(at);
                o.give(Input::Press);
                assert_eq!(o.page, page);
                for (_, r) in o.lay_out().spots {
                    assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[0] + r[2] <= size[0] && r[1] + r[3] <= size[1]);
                }
            }
        }
        let mut o = opened();
        for (i, rate) in [middle(&o, Spot::More(1)), middle(&o, Spot::Less(1))].into_iter().zip([120, 60]) {
            o.give(i);
            assert_eq!(o.give(Input::Press), Answer::Changed);
            assert_eq!(o.settings.rate, rate);
        }
    }

    #[test]
    fn a_slider_follows_until_it_is_let_go() {
        let mut o = opened();
        o.give(Input::Next);
        let at = middle(&o, Spot::Slider(0));
        o.give(at);
        assert_eq!(o.give(Input::Press), Answer::Changed);
        assert_eq!(o.settings.volume, 50);
        o.give(Input::Point(-50.0, 5.0));
        assert_eq!(o.settings.volume, 0);
        o.give(Input::Release);
        assert_eq!(o.give(Input::Point(5000.0, 5.0)), Answer::Nothing);
    }

    #[test]
    fn closing_the_game_is_asked_twice() {
        let mut o = opened();
        o.give(Input::Before);
        o.give(Input::Up);
        assert_eq!(o.give(Input::Accept), Answer::Nothing);
        o.give(Input::Up);
        o.give(Input::Down);
        assert_eq!(o.give(Input::Accept), Answer::Nothing);
        assert_eq!(o.give(Input::Accept), Answer::Quit);
    }

    #[test]
    fn strange_files_do_no_harm() {
        let s = Settings { rate: 7, lines: 9, volume: 900, mouse: 0, ..Settings::default() }.checked();
        assert_eq!((s.rate, s.lines, s.volume, s.mouse), (60, 180, 100, 5));
    }
}
