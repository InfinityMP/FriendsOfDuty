//! The pages of the options, and how they look.

use crate::buttons::{self, Button, Cap, Look};
use crate::figures::Figures;
use crate::letters::{self, Weight};
use crate::shape::{COAL, Color, DANGER, DIM, FOG, IRON, MUTED, SIGNAL, thin};
use crate::{LINES, MOUSE, Overlay, Picture, RATES, Settings, Shape, Spot, Style};

pub const NAMES: [&str; 5] = ["VIDEO", "SOUND", "CONTROLS", "KEYS", "GAME"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Row {
    FullScreen,
    Rate,
    Lines,
    Smooth,
    Picture,
    Hud,
    Figures,
    Volume,
    Quiet,
    Mouse,
    Buttons,
    Continue,
    Restore,
    Quit,
}

const PAGES: [&[Row]; NAMES.len()] = [
    &[Row::FullScreen, Row::Rate, Row::Lines, Row::Smooth, Row::Picture, Row::Hud, Row::Figures],
    &[Row::Volume, Row::Quiet],
    &[Row::Mouse, Row::Buttons],
    &[],
    &[Row::Continue, Row::Restore, Row::Quit],
];

const STYLES: [Style; 5] = [Style::Automatic, Style::Keyboard, Style::Xbox, Style::PlayStation, Style::Nintendo];

/// The soldier's keys, for reading.
const KEYS: [(&str, &[Cap]); 16] = [
    ("MOVE", &[Cap::Text("W"), Cap::Text("A"), Cap::Text("S"), Cap::Text("D")]),
    ("FIRE", &[Cap::MouseLeft]),
    ("AIM", &[Cap::MouseRight]),
    ("MELEE", &[Cap::Text("SHIFT"), Cap::Text("V")]),
    ("RELOAD", &[Cap::Text("R")]),
    ("USE", &[Cap::Text("F")]),
    ("JUMP, STAND UP", &[Cap::Space]),
    ("CROUCH", &[Cap::Text("C")]),
    ("LIE DOWN", &[Cap::Text("Z"), Cap::Text("CTRL")]),
    ("LEAN", &[Cap::Text("Q"), Cap::Text("E")]),
    ("NEXT WEAPON", &[Cap::Wheel]),
    ("WEAPONS", &[Cap::Text("1"), Cap::Text("2"), Cap::Text("3")]),
    ("GRENADE", &[Cap::Text("4"), Cap::Text("G")]),
    ("SCORES", &[Cap::Text("TAB")]),
    ("VOTE YES, NO", &[Cap::Text("F3"), Cap::Text("F4")]),
    ("GAME MENU", &[Cap::Text("ESC")]),
];

impl Row {
    fn name(self) -> &'static str {
        match self {
            Self::FullScreen => "FULL SCREEN",
            Self::Rate => "PICTURES PER SECOND",
            Self::Lines => "RESOLUTION",
            Self::Smooth => "ANTI-ALIASING",
            Self::Picture => "PICTURE SHAPE",
            Self::Hud => "HUD PROPORTION",
            Self::Figures => "PERFORMANCE FIGURES",
            Self::Volume => "VOLUME",
            Self::Quiet => "SOUND IN THE BACKGROUND",
            Self::Mouse => "MOUSE SENSITIVITY",
            Self::Buttons => "BUTTON PICTURES",
            Self::Continue => "BACK TO THE GAME",
            Self::Restore => "RESTORE ALL OPTIONS",
            Self::Quit => "CLOSE THE GAME",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Self::FullScreen => "FILLS THE SCREEN. F11 AND ALT+ENTER DO THE SAME AT ANY TIME.",
            Self::Rate => "THE CONSOLE SHOWS 60. 120 NEEDS A SCREEN AND A GRAPHICS CARD THAT KEEP UP.",
            Self::Lines => "HOW FINELY THE GAME IS DRAWN, WHATEVER THE SIZE OF THE WINDOW. THE CONSOLE HAS 720 LINES.",
            Self::Smooth => "SMOOTHS THE EDGES OF WHAT IS DRAWN, WITH FOUR SAMPLES FOR EACH POINT.",
            Self::Picture => "ON A SCREEN THAT IS NOT 16:9, SHOWS MORE OF THE WORLD INSTEAD OF BLACK BARS.",
            Self::Hud => "WHETHER THE HUD AND THE MENUS KEEP THEIR SHAPE WHEN THE PICTURE FILLS THE WINDOW.",
            Self::Figures => {
                "HOW WELL THE GAME RUNS, IN THE CORNER. F2 OR BOTH STICKS PRESSED DO THE SAME AT ANY TIME."
            }
            Self::Volume => "OF EVERYTHING THE GAME PLAYS.",
            Self::Quiet => "WHETHER THE GAME IS HEARD WHILE ANOTHER WINDOW IS IN FRONT.",
            Self::Mouse => "HOW FAR THE VIEW TURNS WHEN THE MOUSE MOVES.",
            Self::Buttons => "THE BUTTONS IN THE GAME'S HINTS. AUTOMATIC SHOWS THOSE OF WHAT YOU USED LAST.",
            Self::Continue => "CLOSES THESE OPTIONS.",
            Self::Restore => "SETS EVERY PAGE TO WHAT IT WAS AT FIRST.",
            Self::Quit => "LEAVES A MATCH AND CLOSES THE WINDOW.",
        }
    }

    fn value(self, s: &Settings) -> String {
        let on = |v| if v { "ON" } else { "OFF" };
        match self {
            Self::FullScreen => on(s.full_screen).into(),
            Self::Rate => s.rate.to_string(),
            Self::Lines => format!("{} X {}", s.lines * 16 / 9, s.lines),
            Self::Smooth => if s.smooth { "4X" } else { "OFF" }.into(),
            Self::Picture => if s.picture == Picture::Fill { "FILL THE WINDOW" } else { "16:9" }.into(),
            Self::Hud => if s.wide_hud { "STRETCHED" } else { "KEPT" }.into(),
            Self::Figures => match s.figures {
                Figures::Off => "OFF",
                Figures::Rate => "FPS",
                Figures::All => "ALL",
            }
            .into(),
            Self::Quiet => on(!s.quiet_behind).into(),
            Self::Buttons => match s.buttons {
                Style::Automatic => "AUTOMATIC",
                Style::Keyboard => "KEYBOARD",
                Style::Xbox => "XBOX",
                Style::PlayStation => "PLAYSTATION",
                Style::Nintendo => "NINTENDO",
            }
            .into(),
            Self::Volume => s.volume.to_string(),
            Self::Mouse => format!("{:.2}", s.mouse as f32 / 100.0),
            Self::Continue | Self::Restore | Self::Quit => String::new(),
        }
    }

    /// Whether there is something before and after what is chosen; `None` for what is no choice.
    fn ends(self, s: &Settings) -> Option<(bool, bool)> {
        Some(match self {
            Self::Rate => (s.rate > RATES[0], s.rate < RATES[RATES.len() - 1]),
            Self::Lines => (s.lines > LINES[0], s.lines < LINES[LINES.len() - 1]),
            Self::FullScreen
            | Self::Smooth
            | Self::Picture
            | Self::Hud
            | Self::Quiet
            | Self::Buttons
            | Self::Figures => (true, true),
            _ => return None,
        })
    }

    /// How far a slider is along.
    fn part(self, s: &Settings) -> Option<f32> {
        match self {
            Self::Volume => Some(s.volume as f32 / 100.0),
            Self::Mouse => {
                // Twice as fast is as far everywhere.
                let (a, b) = (*MOUSE.start() as f32, *MOUSE.end() as f32);
                Some((s.mouse as f32 / a).ln() / (b / a).ln())
            }
            _ => None,
        }
    }

    /// Whether it would do anything now.
    fn works(self, s: &Settings) -> bool {
        self != Self::Hud || s.picture == Picture::Fill
    }
}

/// The step from one speed of the mouse to the next: small for the small ones.
fn fine(speed: u32) -> u32 {
    match speed {
        0..20 => 1,
        20..100 => 5,
        100..200 => 10,
        200..500 => 20,
        _ => 100,
    }
}

/// What to draw, and what the mouse can point at.
#[derive(Default)]
pub struct Layout {
    pub shapes: Vec<Shape>,
    pub spots: Vec<(Spot, [f32; 4])>,
}

/// The panel, on a screen of 1280 by 720.
const PANEL: [f32; 4] = [150.0, 48.0, 980.0, 624.0];
const LEFT: f32 = PANEL[0] + 40.0;
const RIGHT: f32 = PANEL[0] + PANEL[2] - 40.0;
const TABS: f32 = 128.0;
const ROWS: f32 = 200.0;
const ROW: f32 = 46.0;
/// Where the values begin, and how far they go.
const VALUES: [f32; 2] = [650.0, RIGHT - 16.0];
const HELP: f32 = 540.0;
const FOOT: f32 = 616.0;

/// Draws in places of a screen of 1280 by 720, whatever the window's size.
pub struct Painter {
    pub out: Layout,
    scale: f32,
    by: [f32; 2],
    pointer: Option<[f32; 2]>,
}

impl Painter {
    pub fn new([w, h]: [f32; 2], pointer: Option<[f32; 2]>) -> Self {
        let scale = (w / 1280.0).min(h / 720.0);
        let by = [(w - 1280.0 * scale) / 2.0, (h - 720.0 * scale) / 2.0];
        Self { out: Layout::default(), scale, by, pointer }
    }

    /// The same, but the top right corner is that of the window.
    pub fn corner([w, h]: [f32; 2]) -> Self {
        let mut p = Self::new([w, h], None);
        p.by = [w - 1280.0 * p.scale, 0.0];
        p
    }

    /// Darkens the whole window.
    pub fn shade(&mut self, much: f32) {
        let [x, y] = self.by.map(|b| -b / self.scale - 4.0);
        self.add(Shape::round([x, y, 1280.0 - 2.0 * x, 720.0 - 2.0 * y], 0.0, thin(COAL, much)));
    }

    pub fn add(&mut self, s: Shape) {
        self.out.shapes.push(s.placed(self.scale, self.by));
    }

    fn all(&mut self, s: impl IntoIterator<Item = Shape>) {
        s.into_iter().for_each(|s| self.add(s));
    }

    pub fn text(&mut self, text: &str, at: [f32; 2], size: f32, weight: Weight, color: Color) {
        let mut out = Vec::new();
        letters::write(&mut out, text, at, size, weight, color);
        self.all(out);
    }

    pub fn middle(&mut self, text: &str, at: [f32; 2], size: f32, weight: Weight, color: Color) {
        let wide = letters::width(text, size);
        self.text(text, [at[0] - wide / 2.0, at[1] - size / 2.0], size, weight, color);
    }

    /// Makes a place the mouse can point at, and tells whether it does.
    pub fn spot(&mut self, s: Spot, r: [f32; 4]) -> bool {
        let r = [r[0] * self.scale + self.by[0], r[1] * self.scale + self.by[1], r[2] * self.scale, r[3] * self.scale];
        self.out.spots.push((s, r));
        self.pointer.is_some_and(|[x, y]| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3])
    }

    pub fn button(&mut self, b: Button, look: Look, at: [f32; 2], size: f32) {
        self.all(buttons::button(b, look, true).into_iter().map(|s| s.placed(size, at)));
    }
}

impl Overlay {
    pub(crate) fn rows(&self) -> &'static [Row] {
        PAGES[self.page]
    }

    /// Moves the value of row `n`. `around` goes on at the other end.
    pub(crate) fn step(&mut self, n: usize, by: i32, around: bool) {
        let Some(&row) = self.rows().get(n) else { return };
        let s = &mut self.settings;
        let next = |at: usize, len: usize| {
            let to = at as i32 + by;
            if around { to.rem_euclid(len as i32) as usize } else { to.clamp(0, len as i32 - 1) as usize }
        };
        match row {
            Row::FullScreen => s.full_screen = !s.full_screen,
            Row::Rate => s.rate = RATES[next(RATES.iter().position(|r| *r == s.rate).unwrap_or(1), RATES.len())],
            Row::Lines => {
                // A size of a file's own lies between two of ours.
                let at = LINES.iter().rposition(|l| *l <= s.lines).unwrap_or(0);
                let own = LINES[at] != s.lines && by < 0;
                s.lines = LINES[if own { at } else { next(at, LINES.len()) }];
            }
            Row::Smooth => s.smooth = !s.smooth,
            Row::Picture => {
                s.picture = if s.picture == Picture::Fill { Picture::Console } else { Picture::Fill };
            }
            Row::Hud if row.works(s) => s.wide_hud = !s.wide_hud,
            // Three of them: twice forward is once back.
            Row::Figures => s.figures = if by > 0 { s.figures.next() } else { s.figures.next().next() },
            Row::Quiet => s.quiet_behind = !s.quiet_behind,
            Row::Buttons => {
                let at = STYLES.iter().position(|b| *b == s.buttons).unwrap_or(0) as i32;
                s.buttons = STYLES[(at + by).rem_euclid(STYLES.len() as i32) as usize];
            }
            Row::Volume => s.volume = s.volume.saturating_add_signed(by * 5).min(100),
            Row::Mouse => {
                let step = fine(if by > 0 { s.mouse } else { s.mouse - 1 }) as i32;
                s.mouse = s.mouse.saturating_add_signed(by * step).clamp(*MOUSE.start(), *MOUSE.end());
            }
            Row::Hud | Row::Continue | Row::Restore | Row::Quit => {}
        }
    }

    /// Puts a slider this far along.
    pub(crate) fn set_part(&mut self, n: usize, part: f32) {
        let s = &mut self.settings;
        match PAGES[self.page].get(n) {
            Some(Row::Volume) => s.volume = (part * 20.0).round() as u32 * 5,
            Some(Row::Mouse) => {
                let (a, b) = (*MOUSE.start() as f32, *MOUSE.end() as f32);
                let speed = a * (b / a).powf(part);
                let step = fine(speed.round() as u32);
                s.mouse = (speed / step as f32).round() as u32 * step;
            }
            _ => {}
        }
    }

    /// The button that says yes, on row `n`; gives whether the game is to end.
    pub(crate) fn accept(&mut self, n: usize, sure: bool) -> bool {
        match self.rows().get(n) {
            Some(Row::Continue) => self.open = false,
            Some(Row::Restore) => self.settings = Settings::default(),
            Some(Row::Quit) if sure => return true,
            Some(Row::Quit) => self.sure = true,
            Some(row) if row.part(&self.settings).is_none() => self.step(n, 1, true),
            _ => {}
        }
        false
    }

    pub(crate) fn lay_out(&self) -> Layout {
        // Under a message nothing can be pointed at.
        let mut p = Painter::new(self.size, self.pointer.filter(|_| !self.asks()));
        p.shade(0.62);
        self.panel(&mut p);
        self.tabs(&mut p);
        let rows = self.rows();
        for (n, row) in rows.iter().enumerate() {
            self.row(&mut p, n, *row);
        }
        if rows.is_empty() {
            keys(&mut p);
        } else {
            self.help(&mut p, rows[self.row.min(rows.len() - 1)]);
        }
        self.foot(&mut p);
        p.out
    }

    fn panel(&self, p: &mut Painter) {
        plate(p, PANEL);
        p.text("FRIENDS OF DUTY", [LEFT + 6.0, 76.0], 27.0, Weight::Stencil, FOG);
        // Stripes like those on a vehicle.
        for n in 0..9 {
            let at = RIGHT - 210.0 + n as f32 * 18.0;
            p.add(Shape::line([at, 102.0], [at + 18.0, 77.0], 7.0, if n % 2 == 0 { DIM } else { IRON }));
        }
        let place = [RIGHT - 32.0, 73.0, 34.0, 34.0];
        let color = if p.spot(Spot::Close, place) { SIGNAL } else { MUTED };
        p.add(Shape::cut(place, 6.0, color).frame(2.0));
        p.middle("X", [RIGHT - 15.0, 90.0], 14.0, Weight::Bold, color);
    }

    fn tabs(&self, p: &mut Painter) {
        let look = self.look();
        let line = TABS + 42.0;
        p.add(Shape::line([LEFT, line], [RIGHT, line], 2.0, IRON));
        for (spot, b, x) in [(Spot::Before, Button::L1, LEFT), (Spot::Next, Button::R1, RIGHT - 38.0)] {
            p.spot(spot, [x, TABS, 38.0, 38.0]);
            p.button(b, look, [x + 2.0, TABS + 2.0], 34.0);
        }
        let (first, wide) = (LEFT + 50.0, (RIGHT - LEFT - 100.0) / NAMES.len() as f32);
        for (n, name) in NAMES.iter().enumerate() {
            let r = [first + n as f32 * wide + 4.0, TABS, wide - 8.0, 42.0];
            let hot = p.spot(Spot::Tab(n), r);
            let here = n == self.page;
            if here {
                p.add(Shape::cut(r, 9.0, SIGNAL));
                p.add(Shape::round([r[0], r[1] + 20.0, r[2], 22.0], 0.0, SIGNAL));
            } else {
                p.add(Shape::cut(r, 9.0, thin(IRON, if hot { 1.0 } else { 0.55 })));
            }
            let color = match (here, hot) {
                (true, _) => COAL,
                (_, true) => FOG,
                _ => MUTED,
            };
            p.middle(name, [r[0] + r[2] / 2.0, r[1] + 21.0], 16.0, Weight::Bold, color);
        }
    }

    fn row(&self, p: &mut Painter, n: usize, row: Row) {
        let s = &self.settings;
        let y = ROWS + n as f32 * ROW;
        let r = [LEFT, y, RIGHT - LEFT, ROW - 6.0];
        p.spot(Spot::Row(n), r);
        let here = n == self.row;
        let works = row.works(s);
        let middle = y + r[3] / 2.0;
        p.add(Shape::cut(r, 7.0, thin(IRON, if here { 1.0 } else { 0.35 })));
        if here {
            p.add(Shape::round([LEFT, y + 7.0, 5.0, r[3] - 14.0], 0.0, SIGNAL));
        }
        let [name_color, color] = match (works, here) {
            (false, _) => [thin(MUTED, 0.5); 2],
            (_, true) => [FOG, SIGNAL],
            _ => [MUTED, FOG],
        };
        let at = [LEFT + 24.0, middle - 7.5];
        if row == Row::Quit && self.sure && here {
            p.text("PRESS ONCE MORE TO CLOSE THE GAME", at, 15.0, Weight::Bold, DANGER);
        } else {
            p.text(row.name(), at, 15.0, Weight::Plain, name_color);
        }
        let [left, right] = VALUES;
        let value = row.value(s);
        if let Some(part) = row.part(s) {
            let end = right - 66.0;
            p.text(&value, [right - letters::width(&value, 15.0), middle - 7.5], 15.0, Weight::Bold, color);
            let count = 24;
            let step = (end - left) / count as f32;
            for k in 0..count {
                let on = k as f32 + 0.5 < part * count as f32 || (k == 0 && part > 0.0);
                let high = if on { 20.0 } else { 12.0 };
                let at = [left + k as f32 * step + 2.0, middle - high / 2.0, step - 5.0, high];
                p.add(Shape::cut(at, 2.0, if on { color } else { thin(MUTED, 0.45) }));
            }
            p.spot(Spot::Slider(n), [left, y, end - left, r[3]]);
        }
        let Some((before, after)) = row.ends(s) else { return };
        for (spot, x, way, more) in [(Spot::Less(n), left, -1.0, before), (Spot::More(n), right - 34.0, 1.0, after)] {
            let hot = p.spot(spot, [x, y, 34.0, r[3]]);
            let color = match (works && more, hot) {
                (false, _) => thin(MUTED, 0.4),
                (true, true) => SIGNAL,
                (true, false) => FOG,
            };
            let tip = [x + 17.0 + way * 4.0, middle];
            for side in [-8.0, 8.0] {
                p.add(Shape::round_line([x + 17.0 - way * 4.0, middle + side], tip, 3.4, color));
            }
        }
        if row == Row::Buttons {
            let wide = letters::width(&value, 15.0);
            let from = (left + right) / 2.0 - (wide + 14.0 + 4.0 * 32.0) / 2.0;
            p.text(&value, [from, middle - 7.5], 15.0, Weight::Bold, color);
            for (k, b) in [Button::Cross, Button::Circle, Button::Square, Button::Triangle].into_iter().enumerate() {
                p.button(b, self.look(), [from + wide + 14.0 + k as f32 * 32.0, middle - 14.0], 28.0);
            }
        } else {
            p.middle(&value, [(left + right) / 2.0, middle], 15.0, Weight::Bold, color);
        }
    }

    fn help(&self, p: &mut Painter, row: Row) {
        p.add(Shape::line([LEFT, HELP - 14.0], [RIGHT, HELP - 14.0], 1.5, IRON));
        for (n, line) in letters::wrap(row.help(), 13.0, RIGHT - LEFT - 48.0).iter().enumerate() {
            p.text(line, [LEFT + 24.0, HELP + 2.0 + n as f32 * 22.0], 13.0, Weight::Plain, MUTED);
        }
    }

    fn foot(&self, p: &mut Painter) {
        let look = self.look();
        let mut x = LEFT + 6.0;
        let mut hint = |p: &mut Painter, b: &[Button], what: &str| {
            for b in b {
                p.button(*b, look, [x, FOOT], 30.0);
                x += 34.0;
            }
            p.text(what, [x + 6.0, FOOT + 8.5], 13.0, Weight::Plain, FOG);
            x += letters::width(what, 13.0) + 36.0;
        };
        if !self.rows().is_empty() {
            hint(p, &[Button::Up, Button::Down], "CHOOSE");
            if self.page + 1 < NAMES.len() {
                hint(p, &[Button::Left, Button::Right], "CHANGE");
            } else {
                hint(p, &[Button::Cross], "SELECT");
            }
        }
        hint(p, &[Button::Circle], "CLOSE");
        let keys = look == Look::Keyboard;
        let how = if keys { "F1 OPENS THIS AT ANY TIME" } else { "OPENS THIS AT ANY TIME" };
        let at = RIGHT - letters::width(how, 11.0) - 14.0;
        p.text(how, [at, FOOT + 9.5], 11.0, Weight::Plain, MUTED);
        if !keys {
            p.button(Button::Select, look, [at - 36.0, FOOT + 1.0], 28.0);
            p.button(Button::Start, look, [at - 68.0, FOOT + 1.0], 28.0);
        }
    }
}

/// A plate of iron with a screw in each corner.
pub fn plate(p: &mut Painter, r: [f32; 4]) {
    let [x, y, w, h] = r;
    p.add(Shape::cut([x + 5.0, y + 9.0, w, h], 20.0, thin(COAL, 0.6)).soft(22.0));
    p.add(Shape::cut(r, 20.0, thin(COAL, 0.95)));
    p.add(Shape::cut(r, 20.0, IRON).frame(3.0));
    p.add(Shape::cut([x + 8.0, y + 8.0, w - 16.0, h - 16.0], 15.0, IRON).frame(1.2));
    for (a, b) in [(25.0, 25.0), (w - 25.0, 25.0), (25.0, h - 25.0), (w - 25.0, h - 25.0)] {
        let at = [x + a, y + b];
        p.add(Shape::disc(at, 5.0, IRON));
        p.add(Shape::line([at[0] - 2.8, at[1] + 2.0], [at[0] + 2.8, at[1] - 2.0], 1.4, COAL));
    }
}

fn keys(p: &mut Painter) {
    let half = KEYS.len() / 2;
    let wide = (RIGHT - LEFT - 20.0) / 2.0;
    for (n, (what, caps)) in KEYS.iter().enumerate() {
        let (x, y) = (LEFT + (n / half) as f32 * (wide + 20.0), ROWS - 10.0 + (n % half) as f32 * 42.0);
        p.add(Shape::cut([x, y, wide, 38.0], 6.0, thin(IRON, if n % 2 == 0 { 0.55 } else { 0.3 })));
        p.text(what, [x + 18.0, y + 12.5], 13.0, Weight::Plain, FOG);
        let mut at = x + wide - 14.0;
        for c in caps.iter().rev() {
            at -= buttons::cap_width(*c, 32.0);
            let mut out = Vec::new();
            buttons::key(&mut out, *c, [at, y + 3.0], 32.0);
            p.all(out);
            at -= 5.0;
        }
    }
    p.text(CONTROLLER, [LEFT + 6.0, FOOT - 62.0], 12.0, Weight::Plain, MUTED);
}

const CONTROLLER: &str = "A CONTROLLER WORKS AS ON THE CONSOLE.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_can_be_written_and_fits() {
        for row in PAGES.iter().flat_map(|p| p.iter()) {
            assert!(letters::knows(row.name()) && letters::knows(row.help()), "{row:?}");
            assert!(LEFT + 24.0 + letters::width(row.name(), 15.0) < VALUES[0], "{row:?}");
            assert!(letters::wrap(row.help(), 13.0, RIGHT - LEFT - 48.0).len() <= 3, "{row:?}");
        }
        assert!(letters::knows(CONTROLLER) && KEYS.iter().all(|k| letters::knows(k.0)));
    }

    #[test]
    fn everything_stays_inside_the_panel() {
        for page in 0..NAMES.len() {
            for look in STYLES {
                let settings = Settings { buttons: look, picture: Picture::Fill, ..Default::default() };
                let o = Overlay { open: true, page, ..Overlay::new(settings) };
                // Behind the first shapes, which are the shade and the panel itself.
                for s in &o.lay_out().shapes[2..] {
                    for p in [s.from, s.to] {
                        assert!(p[0] >= PANEL[0] && p[0] <= PANEL[0] + PANEL[2] + 0.1, "{s:?} on {page}");
                        assert!(p[1] >= PANEL[1] && p[1] <= PANEL[1] + PANEL[3] + 0.1, "{s:?} on {page}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_slider_ends_where_it_is_put() {
        let mut o = Overlay { page: 2, ..Overlay::new(Settings::default()) };
        for mouse in [5, 12, 50, 100, 200, 440, 1000] {
            o.settings.mouse = mouse;
            let part = Row::Mouse.part(&o.settings).expect("a slider");
            o.set_part(0, part);
            assert_eq!(o.settings.mouse, mouse);
        }
        for (by, end) in [(1, 1000), (-1, 5)] {
            (0..90).for_each(|_| o.step(0, by, false));
            assert_eq!(o.settings.mouse, end);
        }
    }
}
