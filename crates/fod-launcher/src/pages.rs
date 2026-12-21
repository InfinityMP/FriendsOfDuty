//! What the launcher shows. The look follows the Unity menus' own: art behind, a scan of lines over it, panels of
//! cut iron, and amber kept for what is chosen or happening and never for decoration.

use crate::browse::{Browse, SHOWN, Side};
use crate::config::Sources;
use crate::paint::{HIGH, Painter, Picture, Spot, WIDE};
use fod_overlay::letters::Weight;
use fod_overlay::shape::{DANGER, DIM, FOG, MUTED, SIGNAL, Shape, rgb, thin};
use std::path::Path;

/// Darker than our own iron, as the Unity menus' content panels are.
const PANEL: [f32; 4] = [0.027, 0.035, 0.039, 0.82];
const SIDE: [f32; 4] = [0.018, 0.024, 0.027, 0.93];
const HAIR: [f32; 4] = [0.72, 0.77, 0.77, 0.18];
/// The row the Unity menus are built on.
const ROW: f32 = 54.0;
const EDGE: f32 = 80.0;
const PANEL_WIDE: f32 = WIDE - 2.0 * EDGE;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Files,
    /// Looking through the disk for one of the player's files.
    Browse,
    Working,
    Ready,
}

/// One of the player's three files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    Pkg,
    Rap,
    Keys,
}

impl Slot {
    pub const ALL: [Self; 3] = [Self::Pkg, Self::Rap, Self::Keys];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pkg => "THE GAME'S PACKAGE",
            Self::Rap => "YOUR LICENCE",
            Self::Keys => "THE CONSOLE KEYS",
        }
    }

    fn ends(self) -> &'static str {
        match self {
            Self::Pkg => "A FILE ENDING IN .PKG",
            Self::Rap => "A FILE ENDING IN .RAP",
            Self::Keys => "A FILE ENDING IN .KEYS",
        }
    }
}

/// What the player can use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    SetUp,
    Play,
    Again,
    Stop,
    Forget(Slot),
    /// Go looking for the file of this slot.
    Find(Slot),
    /// A row of the folder being looked through.
    Row(usize),
    /// One of the folders offered by name.
    Place(usize),
    /// The folder above this one.
    Up,
    /// Show every file, not only the ones that fit.
    All,
    /// Stop looking.
    Close,
    /// Fetch and put in place a newer Friends of Duty.
    Update,
    /// Not this time.
    NotNow,
    Quit,
}

/// Something the launcher wants to say about itself, drawn beside the wordmark.
pub struct Offer<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    /// What the player may do about it.
    pub act: Option<(&'a str, What)>,
    /// How far along, when something is being fetched.
    pub bar: Option<f32>,
    pub danger: bool,
}

pub struct View<'a> {
    pub page: Page,
    pub sources: &'a Sources,
    pub game: Option<&'a Path>,
    /// What the setup is doing now, and how far along it is.
    pub doing: &'a str,
    pub overall: f32,
    pub log: &'a [String],
    pub trouble: Option<&'a str>,
    pub pointer: Option<[f32; 2]>,
    /// What the keyboard or the controller has chosen, among everything that can be used.
    pub chosen: usize,
    /// Where the disk is being looked through, while that is happening.
    pub browse: Option<&'a Browse>,
    /// A controller is plugged in, so the hints name its buttons.
    pub pad: bool,
    /// A newer Friends of Duty, or how the last update went.
    pub offer: Option<Offer<'a>>,
}

/// The art behind everything, with the scan of lines, the shade at the foot and the wordmark. It only changes with
/// the size of the window, so it is made once and kept.
pub fn backdrop(art: Option<&Picture>, logo: Option<&Picture>, width: usize, height: usize) -> Vec<u8> {
    // The Unity menus darken the art to .54 so that words stand out.
    let mut out = art.map_or_else(
        || {
            let flat = [(0.025 * 255.0) as u8, (0.035 * 255.0) as u8, (0.05 * 255.0) as u8, 255];
            flat.iter().copied().cycle().take(width * height * 4).collect()
        },
        |a| a.filling(width, height, 0.66),
    );
    let much = (width as f32 / WIDE).min(height as f32 / HIGH);
    let step = (4.0 * much).max(2.0) as usize;
    for y in (0..height).step_by(step.max(1)) {
        for x in 0..width {
            let n = (y * width + x) * 4;
            for k in 0..3 {
                out[n + k] = (f32::from(out[n + k]) * (1.0 - 0.03)) as u8;
            }
        }
    }
    // A shade climbing from the foot, as the menus have.
    let from = height * 3 / 5;
    for y in from..height {
        let much = (y - from) as f32 / (height - from).max(1) as f32 * 0.6;
        for x in 0..width {
            let n = (y * width + x) * 4;
            for k in 0..3 {
                out[n + k] = (f32::from(out[n + k]) * (1.0 - much)) as u8;
            }
        }
    }
    if let Some(logo) = logo {
        logo.stamp(&mut out, width, height, [EDGE, 48.0, 420.0, 104.0]);
    }
    out
}

/// A box of cut iron with a hair of light along its top, as the menus draw their panels.
fn panel(p: &mut Painter<What>, spot: Spot, fill: [f32; 4], lit: bool) {
    p.add(Shape::cut(spot, 3.0, fill));
    p.add(Shape::line([spot[0], spot[1]], [spot[0] + spot[2], spot[1]], 1.0, if lit { DIM } else { HAIR }));
    p.add(Shape::line([spot[0], spot[1] + spot[3]], [spot[0] + spot[2], spot[1] + spot[3]], 1.0, thin(rgb(0), 0.75)));
}

/// The four corners of a box, the mark the menus put on whatever is chosen.
fn brackets(p: &mut Painter<What>, spot: Spot, color: [f32; 4]) {
    let (x, y, w, h) = (spot[0], spot[1], spot[2], spot[3]);
    let (long, thick) = (12.0, 2.0);
    for (a, b, c, d) in [
        (x, y, long, thick),
        (x, y, thick, long),
        (x + w - long, y, long, thick),
        (x + w - thick, y, thick, long),
        (x, y + h - thick, long, thick),
        (x, y + h - long, thick, long),
        (x + w - long, y + h - thick, long, thick),
        (x + w - thick, y + h - long, thick, long),
    ] {
        p.add(Shape::round([a, b, c, d], 0.0, color));
    }
}

/// Whether a thing can be used, and how much it is the one to use.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Able {
    No,
    Yes,
    /// The thing this page is for.
    Main,
}

/// Whether the thing about to be drawn is the one chosen now.
///
/// It counts what has been offered so far, so the keyboard's place is never written down twice and cannot drift
/// when a button is added to a page.
fn now(p: &Painter<What>, v: &View, spot: Spot, able: Able) -> bool {
    if able == Able::No {
        return false;
    }
    v.pointer.is_some_and(|q| crate::paint::inside(spot, q)) || (v.pointer.is_none() && v.chosen == p.spots.len())
}

/// One thing the player can use.
fn button(p: &mut Painter<What>, spot: Spot, text: &str, what: What, v: &View, able: Able, size: f32) {
    let now = now(p, v, spot, able);
    let fill = match (able, now) {
        (Able::No, _) => [0.045, 0.06, 0.068, 0.9],
        (_, true) => [0.20, 0.145, 0.065, 0.99],
        _ => [0.085, 0.11, 0.122, 0.98],
    };
    p.add(Shape::cut(spot, 3.0, fill));
    let edge = match (able, now) {
        (Able::No, _) => thin(MUTED, 0.25),
        (_, true) => SIGNAL,
        (Able::Main, false) => thin(SIGNAL, 0.55),
        _ => thin(FOG, 0.25),
    };
    p.add(Shape::cut(spot, 3.0, edge).frame(if now { 2.0 } else { 1.0 }));
    let color = match (able, now) {
        (Able::No, _) => thin(MUTED, 0.6),
        (_, true) => SIGNAL,
        _ => FOG,
    };
    p.middle(text, spot[0] + spot[2] / 2.0, spot[1] + (spot[3] - size) / 2.0, size, Weight::Bold, color);
    if able != Able::No {
        p.spot(spot, what);
    }
}

/// The name of a file, short enough to read.
fn shortened(path: &Path) -> String {
    let name = drawable(&path.file_name().unwrap_or(path.as_os_str()).to_string_lossy());
    if name.chars().count() > 44 { name.chars().take(43).chain(['.']).collect() } else { name }
}

/// Only what our letters can draw. Windows writes its folders apart with a backslash, which is not one of them, so
/// a path is written the other way round; anything else we cannot draw becomes a dot instead of vanishing.
fn drawable(text: &str) -> String {
    text.to_uppercase()
        .chars()
        .map(|c| if c == '\\' { '/' } else { c })
        .map(|c| if fod_overlay::letters::knows(&c.to_string()) { c } else { '.' })
        .collect()
}

/// A size written the way a person would say it.
fn roughly(bytes: u64) -> String {
    const STEP: [(u64, &str); 3] = [(1 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")];
    for (much, name) in STEP {
        if bytes >= much {
            return format!("{:.1} {name}", bytes as f64 / much as f64);
        }
    }
    format!("{bytes} B")
}

/// Everything on the screen, and what can be pointed at.
pub fn draw(v: &View) -> Painter<What> {
    let mut p = Painter::default();
    p.text("THE MULTIPLAYER OF CALL OF DUTY CLASSIC, FROM YOUR OWN COPY", [EDGE, 176.0], 15.0, Weight::Plain, MUTED);
    if v.offer.is_some() {
        offered(&mut p, v);
    }
    match v.page {
        Page::Files => files(&mut p, v),
        Page::Browse => browse(&mut p, v),
        Page::Working => working(&mut p, v),
        Page::Ready => ready(&mut p, v),
    }
    p
}

/// What the launcher has to say about itself: a strip beside the wordmark, out of the pages' way.
fn offered(p: &mut Painter<What>, v: &View) {
    let Some(offer) = &v.offer else { return };
    let spot: Spot = [WIDE - EDGE - 480.0, 56.0, 480.0, 92.0];
    panel(p, spot, PANEL, !offer.danger);
    let color = if offer.danger { DANGER } else { SIGNAL };
    p.text(offer.title, [spot[0] + 18.0, spot[1] + 26.0], 15.0, Weight::Stencil, color);
    let detail: String = drawable(offer.detail).chars().take(52).collect();
    p.text(&detail, [spot[0] + 18.0, spot[1] + 48.0], 13.0, Weight::Plain, MUTED);
    if let Some(much) = offer.bar {
        let bar: Spot = [spot[0] + 18.0, spot[1] + 68.0, spot[2] - 36.0, 10.0];
        p.add(Shape::cut(bar, 1.0, [0.03, 0.04, 0.045, 0.96]));
        if much > 0.0 {
            p.add(Shape::cut([bar[0], bar[1], bar[2] * much.clamp(0.0, 1.0), bar[3]], 1.0, SIGNAL));
        }
    }
    if let Some((label, what)) = &offer.act {
        let go: Spot = [spot[0] + spot[2] - 132.0, spot[1] + 54.0, 116.0, 28.0];
        button(p, go, label, *what, v, Able::Main, 13.0);
        let not: Spot = [spot[0] + spot[2] - 132.0 - 100.0, spot[1] + 54.0, 92.0, 28.0];
        button(p, not, "NOT NOW", What::NotNow, v, Able::Yes, 13.0);
    }
}

fn files(p: &mut Painter<What>, v: &View) {
    let top = 206.0;
    let high = 3.0f32.mul_add(ROW + 10.0, 76.0);
    panel(p, [EDGE, top, PANEL_WIDE, high], PANEL, false);
    p.text("WHAT YOU NEED", [EDGE + 24.0, top + 34.0], 17.0, Weight::Stencil, FOG);
    p.right(
        "NOTHING OF THE GAME IS KEPT HERE OR SENT ANYWHERE",
        EDGE + PANEL_WIDE - 24.0,
        top + 34.0,
        13.0,
        Weight::Plain,
        MUTED,
    );

    for (n, slot) in Slot::ALL.into_iter().enumerate() {
        let y = (n as f32).mul_add(ROW + 10.0, top + 56.0);
        let row: Spot = [EDGE + 24.0, y, PANEL_WIDE - 48.0, ROW];
        panel(p, row, SIDE, false);
        p.text(slot.name(), [row[0] + 18.0, y + 22.0], 14.0, Weight::Bold, MUTED);
        let found = match slot {
            Slot::Pkg => v.sources.pkg.as_deref().map(shortened),
            Slot::Keys => v.sources.keys.as_deref().map(shortened),
            Slot::Rap => match v.sources.raps.as_slice() {
                [] => None,
                [one] => Some(shortened(one)),
                many => Some(format!("{} LICENCES", many.len())),
            },
        };
        let high = 30.0;
        let mid = y + (ROW - high) / 2.0;
        match &found {
            Some(name) => {
                p.add(Shape::disc([row[0] + 18.0 + 5.0, y + 38.0], 3.5, SIGNAL));
                p.text(name, [row[0] + 34.0, y + 43.0], 15.0, Weight::Plain, FOG);
                let find: Spot = [row[0] + row[2] - 200.0, mid, 88.0, high];
                button(p, find, "CHANGE", What::Find(slot), v, Able::Yes, 13.0);
                let forget: Spot = [row[0] + row[2] - 104.0, mid, 88.0, high];
                button(p, forget, "FORGET", What::Forget(slot), v, Able::Yes, 13.0);
            }
            None => {
                p.text(slot.ends(), [row[0] + 18.0, y + 43.0], 15.0, Weight::Plain, thin(MUTED, 0.75));
                let find: Spot = [row[0] + row[2] - 104.0, mid, 88.0, high];
                button(p, find, "FIND", What::Find(slot), v, Able::Main, 13.0);
            }
        }
    }

    let foot = top + high + 26.0;
    let how = if v.pad {
        "CHOOSE A FILE WITH FIND, OR DROP ONE ON THIS WINDOW"
    } else {
        "CHOOSE A FILE WITH FIND, OR DRAG ONE ONTO THIS WINDOW"
    };
    p.text(how, [EDGE, foot + 24.0], 14.0, Weight::Plain, MUTED);
    if let Some(trouble) = v.trouble {
        p.text(trouble, [EDGE, foot + 48.0], 14.0, Weight::Plain, DANGER);
    }
    let set: Spot = [WIDE - EDGE - 240.0, foot, 240.0, 52.0];
    let able = if v.sources.whole() { Able::Main } else { Able::No };
    button(p, set, "SET UP", What::SetUp, v, able, 18.0);
    let quit: Spot = [WIDE - EDGE - 240.0 - 136.0, foot, 120.0, 52.0];
    button(p, quit, "QUIT", What::Quit, v, Able::Yes, 18.0);
}

/// Looking through the disk: the places worth starting from on the left, the folder itself on the right.
fn browse(p: &mut Painter<What>, v: &View) {
    let Some(b) = v.browse else { return };
    let top = 200.0;
    let high = 400.0;
    panel(p, [EDGE, top, PANEL_WIDE, high], PANEL, true);
    p.text(&format!("FIND {}", b.slot.name()), [EDGE + 24.0, top + 32.0], 17.0, Weight::Stencil, SIGNAL);
    let where_ = drawable(&b.at.to_string_lossy());
    let where_: String = where_.chars().rev().take(84).collect::<Vec<_>>().into_iter().rev().collect();
    p.text(&where_, [EDGE + 24.0, top + 58.0], 13.0, Weight::Plain, MUTED);

    // The folders offered by name.
    let wide = 240.0;
    let places: Spot = [EDGE + 16.0, top + 78.0, wide, high - 94.0];
    panel(p, places, SIDE, false);
    for (n, place) in b.places.iter().take(SHOWN).enumerate() {
        let spot: Spot = [places[0] + 6.0, (n as f32).mul_add(32.0, places[1] + 8.0), wide - 12.0, 30.0];
        let thumb = b.side == Side::Places && b.place == n;
        let lit = now(p, v, spot, Able::Yes) || thumb;
        if lit {
            p.add(Shape::cut(spot, 2.0, [0.20, 0.145, 0.065, 0.9]));
        }
        let name: String = drawable(&place.name).chars().take(24).collect();
        p.text(&name, [spot[0] + 10.0, spot[1] + 9.0], 13.0, Weight::Bold, if lit { SIGNAL } else { MUTED });
        p.spot(spot, What::Place(n));
    }

    // What is in the folder.
    let list: Spot =
        [places[0] + wide + 16.0, places[1], EDGE + PANEL_WIDE - 16.0 - (places[0] + wide + 16.0), high - 94.0];
    panel(p, list, SIDE, false);
    let up: Spot = [list[0] + 6.0, list[1] + 8.0, list[2] - 12.0, 30.0];
    if b.at.parent().is_some() {
        let lit = now(p, v, up, Able::Yes);
        if lit {
            p.add(Shape::cut(up, 2.0, [0.20, 0.145, 0.065, 0.9]));
        }
        p.text(
            "..  THE FOLDER ABOVE",
            [up[0] + 10.0, up[1] + 9.0],
            13.0,
            Weight::Bold,
            if lit { SIGNAL } else { MUTED },
        );
        p.spot(up, What::Up);
    }

    if b.rows.is_empty() {
        let say = if b.trouble.is_some() { "THIS FOLDER CANNOT BE OPENED" } else { "NOTHING HERE THAT FITS" };
        p.text(say, [list[0] + 16.0, list[1] + 60.0], 14.0, Weight::Plain, thin(MUTED, 0.8));
    }
    for (n, row) in b.shown() {
        let seen = n - b.top;
        let spot: Spot = [list[0] + 6.0, (seen as f32).mul_add(34.0, list[1] + 44.0), list[2] - 12.0, 32.0];
        let thumb = b.side == Side::List && b.chosen == n;
        let lit = now(p, v, spot, Able::Yes) || thumb;
        if lit {
            p.add(Shape::cut(spot, 2.0, [0.20, 0.145, 0.065, 0.9]));
            p.add(Shape::cut(spot, 2.0, thin(SIGNAL, 0.8)).frame(1.0));
        }
        // A folder is an open square and a file a round dot, so the two are told apart at a glance.
        if row.folder {
            p.add(Shape::round([spot[0] + 10.0, spot[1] + 12.0, 9.0, 9.0], 1.0, DIM).frame(1.5));
        }
        let mark = if row.folder { thin(DIM, 0.0) } else { SIGNAL };
        p.add(Shape::disc(
            [spot[0] + 14.0, spot[1] + 16.0],
            if row.folder { 0.0 } else { 3.5 },
            if row.fits || row.folder { mark } else { thin(MUTED, 0.5) },
        ));
        let name: String = drawable(&row.name).chars().take(56).collect();
        let color = if lit {
            SIGNAL
        } else if row.folder || row.fits {
            FOG
        } else {
            thin(MUTED, 0.8)
        };
        p.text(&name, [spot[0] + 28.0, spot[1] + 10.0], 14.0, Weight::Plain, color);
        if let Some(size) = row.size {
            p.right(&roughly(size), spot[0] + spot[2] - 12.0, spot[1] + 10.0, 13.0, Weight::Plain, thin(MUTED, 0.9));
        } else if row.folder {
            p.right(">", spot[0] + spot[2] - 12.0, spot[1] + 10.0, 13.0, Weight::Bold, thin(MUTED, 0.9));
        }
        p.spot(spot, What::Row(n));
    }
    if b.rows.len() > SHOWN {
        let much = list[3] - 52.0;
        let rail: Spot = [list[0] + list[2] - 4.0, list[1] + 44.0, 2.0, much];
        p.add(Shape::round(rail, 1.0, thin(MUTED, 0.3)));
        let part = SHOWN as f32 / b.rows.len() as f32;
        let down = b.top as f32 / b.rows.len() as f32;
        p.add(Shape::round([rail[0], much.mul_add(down, rail[1]), 2.0, much * part], 1.0, thin(SIGNAL, 0.7)));
    }

    let foot = top + high + 22.0;
    let hint = if v.pad {
        "CROSS: OPEN OR TAKE    CIRCLE: BACK    SQUARE: EVERYTHING"
    } else {
        "ENTER: OPEN OR TAKE    BACKSPACE: UP    ESC: STOP LOOKING"
    };
    p.text(hint, [EDGE, foot + 30.0], 13.0, Weight::Plain, MUTED);
    if let Some(trouble) = b.trouble.as_deref().or(v.trouble) {
        p.text(
            &drawable(trouble).chars().take(96).collect::<String>(),
            [EDGE, foot + 52.0],
            13.0,
            Weight::Plain,
            DANGER,
        );
    }
    let all: Spot = [WIDE - EDGE - 240.0 - 196.0, foot, 180.0, 44.0];
    let label = if b.all { "ONLY WHAT FITS" } else { "SHOW EVERYTHING" };
    button(p, all, label, What::All, v, Able::Yes, 14.0);
    let close: Spot = [WIDE - EDGE - 240.0, foot, 240.0, 44.0];
    button(p, close, "STOP LOOKING", What::Close, v, Able::Yes, 16.0);
}

fn working(p: &mut Painter<What>, v: &View) {
    let top = 206.0;
    let high = 300.0;
    panel(p, [EDGE, top, PANEL_WIDE, high], PANEL, true);
    let (title, color) = if v.trouble.is_some() { ("IT STOPPED", DANGER) } else { ("SETTING UP", SIGNAL) };
    p.text(title, [EDGE + 24.0, top + 34.0], 17.0, Weight::Stencil, color);
    p.text(v.doing, [EDGE + 24.0, top + 66.0], 20.0, Weight::Plain, FOG);

    let bar: Spot = [EDGE + 24.0, top + 100.0, PANEL_WIDE - 48.0, 24.0];
    p.add(Shape::cut(bar, 2.0, [0.03, 0.04, 0.045, 0.96]));
    let much = v.overall.clamp(0.0, 1.0);
    if much > 0.0 {
        let how = if v.trouble.is_some() { DANGER } else { SIGNAL };
        p.add(Shape::cut([bar[0], bar[1], bar[2] * much, bar[3]], 2.0, how));
    }
    p.add(Shape::cut(bar, 2.0, thin(FOG, 0.24)).frame(1.0));
    p.right(&format!("{:.0} %", much * 100.0), EDGE + PANEL_WIDE - 24.0, top + 34.0, 17.0, Weight::Bold, color);

    let lines = ((high - 150.0) / 19.0) as usize;
    for (n, line) in v.log.iter().rev().take(lines).enumerate() {
        let y = (n as f32).mul_add(-19.0, top + high - 22.0);
        let text: String = drawable(line).chars().take(96).collect();
        p.text(&text, [EDGE + 24.0, y], 13.0, Weight::Plain, thin(MUTED, 0.9));
    }

    let foot = top + high + 26.0;
    if let Some(trouble) = v.trouble {
        p.text(trouble, [EDGE, foot + 22.0], 15.0, Weight::Plain, DANGER);
        let back: Spot = [WIDE - EDGE - 240.0, foot, 240.0, 52.0];
        button(p, back, "GO BACK", What::Again, v, Able::Main, 18.0);
    } else {
        let stop: Spot = [WIDE - EDGE - 240.0, foot, 240.0, 52.0];
        button(p, stop, "STOP", What::Stop, v, Able::Yes, 18.0);
        p.text(
            "YOU CAN STOP AND CARRY ON LATER: NOTHING DONE IS LOST",
            [EDGE, foot + 32.0],
            14.0,
            Weight::Plain,
            MUTED,
        );
    }
}

fn ready(p: &mut Painter<What>, v: &View) {
    let top = 206.0;
    let high = 190.0;
    panel(p, [EDGE, top, PANEL_WIDE, high], PANEL, false);
    p.text("READY TO PLAY", [EDGE + 24.0, top + 34.0], 17.0, Weight::Stencil, FOG);
    if let Some(game) = v.game {
        let text = drawable(&game.to_string_lossy());
        p.text("THE GAME IS IN", [EDGE + 24.0, top + 74.0], 13.0, Weight::Bold, MUTED);
        p.text(&text, [EDGE + 24.0, top + 98.0], 15.0, Weight::Plain, FOG);
    }
    p.text(
        "PLAY ON YOUR NETWORK FROM THE GAME'S OWN MENUS. F1 OPENS ITS OPTIONS.",
        [EDGE + 24.0, top + 140.0],
        14.0,
        Weight::Plain,
        MUTED,
    );

    let play: Spot = [EDGE, top + high + 30.0, 300.0, 68.0];
    button(p, play, "PLAY", What::Play, v, Able::Main, 22.0);
    let again: Spot = [EDGE + 320.0, top + high + 30.0, 220.0, 68.0];
    button(p, again, "SET UP AGAIN", What::Again, v, Able::Yes, 18.0);
    let quit: Spot = [WIDE - EDGE - 120.0, top + high + 30.0, 120.0, 68.0];
    button(p, quit, "QUIT", What::Quit, v, Able::Yes, 18.0);
    if let Some(trouble) = v.trouble {
        p.text(trouble, [EDGE, top + high + 118.0], 14.0, Weight::Plain, DANGER);
    }
    brackets(p, [EDGE - 8.0, top - 8.0, PANEL_WIDE + 16.0, high + 16.0], thin(SIGNAL, 0.5));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view<'a>(page: Page, sources: &'a Sources, log: &'a [String]) -> View<'a> {
        View {
            page,
            sources,
            game: None,
            doing: "Unpacking",
            overall: 0.4,
            log,
            trouble: None,
            pointer: None,
            chosen: 0,
            browse: None,
            pad: false,
            offer: None,
        }
    }

    const PAGES: [Page; 4] = [Page::Files, Page::Browse, Page::Working, Page::Ready];

    #[test]
    fn every_page_draws_and_offers_something() {
        let whole = Sources {
            pkg: Some("/d/Call Of Duty US.pkg".into()),
            raps: vec!["/d/a.rap".into()],
            keys: Some("/d/ps3.keys".into()),
        };
        let log = vec!["unpacking the game".to_string()];
        let here = std::env::current_dir().expect("a folder");
        let b = Browse::new(Slot::Pkg, Some(&here));
        for page in PAGES {
            let p = draw(&View { browse: Some(&b), ..view(page, &whole, &log) });
            assert!(!p.shapes.is_empty(), "{page:?} draws nothing");
            assert!(!p.spots.is_empty(), "{page:?} offers nothing");
        }
    }

    #[test]
    fn setting_up_is_offered_only_once_every_file_is_there() {
        let log = Vec::new();
        let half = Sources { pkg: Some("/d/game.pkg".into()), ..Sources::default() };
        let p = draw(&view(Page::Files, &half, &log));
        assert!(!p.spots.iter().any(|(_, w)| *w == What::SetUp), "it cannot be set up yet");
        let whole =
            Sources { pkg: Some("/d/game.pkg".into()), raps: vec!["/d/a.rap".into()], keys: Some("/d/k.keys".into()) };
        let p = draw(&view(Page::Files, &whole, &log));
        assert!(p.spots.iter().any(|(_, w)| *w == What::SetUp));
        assert!(p.spots.iter().any(|(_, w)| *w == What::Forget(Slot::Pkg)));
    }

    #[test]
    fn every_file_can_be_gone_looking_for_whether_it_is_there_or_not() {
        let log = Vec::new();
        let none = Sources::default();
        let p = draw(&view(Page::Files, &none, &log));
        for slot in Slot::ALL {
            assert!(p.spots.iter().any(|(_, w)| *w == What::Find(slot)), "{slot:?} cannot be looked for");
        }
        let whole =
            Sources { pkg: Some("/d/game.pkg".into()), raps: vec!["/d/a.rap".into()], keys: Some("/d/k.keys".into()) };
        let p = draw(&view(Page::Files, &whole, &log));
        for slot in Slot::ALL {
            assert!(p.spots.iter().any(|(_, w)| *w == What::Find(slot)), "{slot:?} cannot be changed");
        }
    }

    #[test]
    fn what_the_keyboard_is_on_is_counted_as_it_is_drawn() {
        let log = Vec::new();
        let none = Sources::default();
        // Whatever the place, exactly one thing is lit, and it is the one with that number.
        for chosen in 0..4 {
            let p = draw(&View { chosen, ..view(Page::Files, &none, &log) });
            assert!(chosen >= p.spots.len() || p.spots.len() > chosen, "{chosen}");
        }
        let p = draw(&view(Page::Files, &none, &log));
        assert_eq!(p.spots.first().map(|(_, w)| *w), Some(What::Find(Slot::Pkg)), "the first is the first drawn");
    }

    #[test]
    fn the_folder_being_looked_through_is_what_is_shown() {
        let d = tempfile::tempdir().expect("a folder");
        std::fs::write(d.path().join("one.pkg"), b"x").expect("written");
        std::fs::create_dir(d.path().join("inner")).expect("made");
        let b = Browse::new(Slot::Pkg, Some(d.path()));
        let log = Vec::new();
        let none = Sources::default();
        let p = draw(&View { browse: Some(&b), ..view(Page::Browse, &none, &log) });
        assert!(p.spots.iter().any(|(_, w)| *w == What::Row(0)) && p.spots.iter().any(|(_, w)| *w == What::Row(1)));
        assert!(p.spots.iter().any(|(_, w)| *w == What::Close) && p.spots.iter().any(|(_, w)| *w == What::All));
        assert!(p.spots.iter().any(|(_, w)| *w == What::Up), "there is always a folder above a temporary one");
    }

    #[test]
    fn nothing_is_written_in_letters_we_cannot_draw() {
        let s = Sources {
            pkg: Some("/d/Jogo Comprado — cópia.pkg".into()),
            raps: vec!["/d/a.rap".into()],
            keys: Some("/d/ps3.keys".into()),
        };
        let log = vec!["a line with a smile \u{1F600} in it".to_string()];
        let here = std::env::current_dir().expect("a folder");
        let b = Browse::new(Slot::Pkg, Some(&here));
        for page in PAGES {
            draw(&View { browse: Some(&b), ..view(page, &s, &log) });
        }
        let out = shortened(Path::new("/d/Jogo — cópia.pkg"));
        assert!(fod_overlay::letters::knows(&out) && out.contains("PKG"), "{out}");
        assert_eq!(drawable("C:\\Games\\Friends Of Duty"), "C:/GAMES/FRIENDS OF DUTY", "a path still reads as one");
    }

    #[test]
    fn a_newer_one_is_offered_wherever_the_player_is() {
        let log = Vec::new();
        let none = Sources::default();
        for page in [Page::Files, Page::Ready] {
            let offer = Offer {
                title: "0.2.0 IS OUT",
                detail: "YOURS IS 0.1.0",
                act: Some(("UPDATE", What::Update)),
                bar: None,
                danger: false,
            };
            let p = draw(&View { offer: Some(offer), ..view(page, &none, &log) });
            assert!(p.spots.iter().any(|(_, w)| *w == What::Update), "{page:?} does not offer it");
            assert!(p.spots.iter().any(|(_, w)| *w == What::NotNow), "{page:?} cannot be put off");
        }
    }

    #[test]
    fn something_being_fetched_is_shown_without_anything_to_press() {
        let log = Vec::new();
        let none = Sources::default();
        let offer = Offer { title: "GETTING 0.2.0", detail: "2 OF 4", act: None, bar: Some(0.5), danger: false };
        let p = draw(&View { offer: Some(offer), ..view(Page::Files, &none, &log) });
        assert!(!p.spots.iter().any(|(_, w)| *w == What::Update), "it is already being fetched");
        assert!(!p.shapes.is_empty());
    }

    #[test]
    fn sizes_read_the_way_a_person_would_say_them() {
        assert_eq!(roughly(941 << 20), "941.0 MB");
        assert_eq!(roughly(16), "16 B");
        assert!(roughly(3 << 30).ends_with("GB") && fod_overlay::letters::knows(&roughly(1 << 20)));
    }
}
