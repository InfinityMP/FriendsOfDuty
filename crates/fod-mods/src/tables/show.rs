//! Drawing over the picture and into it, and the menus.

use super::base::ask_name;
use crate::known::{client, main as program, menus, places};
use crate::shape::{axis, dot, get_axis, put_axis, put_vec3, vec3, watching};
use crate::sources::{Given, hook, open_menus};
use crate::state::{asked, give, given, live, lock, who};
use fod_plugin::abi::{Align, Color, Corner, Menus, Mod, Scene, Screen, Vec3, WORLD};
use fod_runtime::calls::{self, Frame, Value};
use fod_runtime::guest::{bytes, read, write};
use fod_runtime::hooks::Request;
use fod_runtime::machine;
use std::ffi::c_char;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The functions of the game's renderer, by their places in its table.
mod draw {
    pub const REGISTER_MODEL: u32 = 0x0C;
    pub const REGISTER_PICTURE: u32 = 0x14;
    pub const ADD_MODEL: u32 = 0x40;
    pub const ADD_POLYGON: u32 = 0x44;
    pub const ADD_LIGHT: u32 = 0x4C;
    pub const SET_COLOR: u32 = 0x6C;
    pub const PICTURE: u32 = 0x70;
    pub const CORNERS: u32 = 0x7C;
    pub const TEXT_WIDTH: u32 = 0xCC;
    pub const TEXT: u32 = 0xD4;
}

/// Where the renderer's function is. `None` while there is no renderer.
fn renderer(at: u32) -> Option<u32> {
    if !calls::is_main() {
        return None;
    }
    let descriptor: u32 = read(places::renderer + at);
    (descriptor != 0).then(|| read(descriptor)).filter(|&f| f != 0)
}

/// The game forgets all its pictures and models when a map is loaded. This counts how often it did.
static BEGINNINGS: AtomicU32 = AtomicU32::new(1);

/// Things of the renderer's by name, which are asked for again when it has forgotten them.
struct Names {
    all: Vec<Named>,
    register: u32,
}

struct Named {
    name: String,
    /// The renderer's own number, and which beginning it is of.
    number: u32,
    known: u32,
    /// Of a model: the object the game draws it by, or 0 before it was needed, and which beginning that is of.
    object: u32,
    built: u32,
}

static PICTURES: Mutex<Names> = Mutex::new(Names { all: Vec::new(), register: draw::REGISTER_PICTURE });
static MODELS: Mutex<Names> = Mutex::new(Names { all: Vec::new(), register: draw::REGISTER_MODEL });

impl Names {
    /// The number a plugin gets.
    fn add(&mut self, name: String) -> i32 {
        const MOST: usize = 4096;
        const LONGEST: usize = 63;
        if name.is_empty() || name.len() > LONGEST {
            return 0;
        }
        if let Some(n) = self.all.iter().position(|p| p.name.eq_ignore_ascii_case(&name)) {
            return n as i32 + 1;
        }
        if self.all.len() >= MOST {
            return 0;
        }
        self.all.push(Named { name, number: 0, known: 0, object: 0, built: 0 });
        self.all.len() as i32
    }

    /// The renderer's number for a plugin's, or 0.
    fn number(&mut self, n: i32) -> u32 {
        /// Whose memory it counts as: the match's.
        const MATCH: u32 = 7;
        let register = self.register;
        let Some(p) = usize::try_from(n - 1).ok().and_then(|n| self.all.get_mut(n)) else { return 0 };
        let now = BEGINNINGS.load(Relaxed);
        if p.known != now
            && let Some(function) = renderer(register)
        {
            let number = calls::with(|f| {
                let name = f.text(&p.name);
                f.call(function, &[name.into(), MATCH.into()]) as u32
            });
            (p.number, p.known) = (number.unwrap_or(0), now);
        }
        p.number
    }

    /// The object the game draws a model by. All copies of it share one, as they all stand the same way in themselves.
    /// None for a piece of the map, which has none.
    fn object(&mut self, n: i32) -> Option<u32> {
        /// How the game keeps a model: what kind it is, and for those from a file, where that is.
        const KIND: u32 = 0x40;
        const FILE: u32 = 0x54;
        const FROM_A_FILE: i32 = 2;
        const SIZE: u32 = 0x5C;
        let number = self.number(n);
        let model: u32 = read(places::models + number * 4);
        if number == 0 || model == 0 || read::<i32>(model + KIND) != FROM_A_FILE {
            return None;
        }
        let p = &mut self.all[n as usize - 1];
        if p.object == 0 {
            p.object = machine::small(SIZE);
        }
        if p.built != p.known {
            bytes(p.object, SIZE as usize).fill(0);
            calls::with(|f| {
                // The one model it is made of: where it is, the bone of another it hangs on, its number, and a mark.
                let parts = f.room(16);
                write(parts, read::<u32>(model + FILE));
                write(parts + 8, number as u16);
                write(parts + 12, 1u32);
                f.call(program::DObjCreate, &[parts.into(), 1u32.into(), 0u32.into(), p.object.into(), 0u32.into()])
            })?;
            p.built = p.known;
        }
        Some(p.object)
    }
}

/// Notes when the renderer forgets.
pub fn hooks() -> Vec<Request> {
    let mut out = vec![hook(program::RE_BeginRegistration, 0, |c| {
        BEGINNINGS.fetch_add(1, Relaxed);
        c.next();
    })];
    if live().is_some_and(|l| !l.menus.is_empty()) {
        out.push(hook(menus::UI_LoadMenus, 0, |c| {
            // The game reads two lists, and the first throws away what was there.
            let (first, track) = (c.whole(1) != 0, c.whole(2));
            c.next();
            for file in live().iter().flat_map(|l| &l.menus).filter(|_| !first) {
                calls::with(|f| {
                    let file = f.text(file);
                    f.call(menus::UI_ParseMenu, &[file.into(), track.into()])
                });
            }
        }));
    }
    out
}

pub static SCREEN: Screen = Screen {
    size: size_of::<Screen>() as u32,
    points,
    picture,
    picture_from,
    draw: draw_picture,
    draw_part,
    draw_turned,
    fill,
    text,
    text_width,
    from_world,
};

/// The size of the picture in real points.
fn size() -> Option<(f32, f32)> {
    const WIDTH: u32 = places::glconfig + 0x84;
    const HEIGHT: u32 = places::glconfig + 0x88;
    if !calls::is_main() {
        return None;
    }
    let (w, h): (i32, i32) = (read(WIDTH), read(HEIGHT));
    (w > 0 && h > 0).then_some((w as f32, h as f32))
}

/// How many real points one of the 640 and one of the 480 are.
fn scale() -> Option<(f32, f32)> {
    size().map(|(w, h)| (w / 640.0, h / 480.0))
}

unsafe extern "C" fn points(width: *mut f32, height: *mut f32) -> i32 {
    let Some((w, h)) = size() else { return 0 };
    // SAFETY: null, or places for a number, by the ABI.
    unsafe {
        give(width, Some(w));
        give(height, Some(h));
    }
    1
}

unsafe extern "C" fn picture(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    lock(&PICTURES).add(unsafe { given(name) })
}

/// The folder in the game's own where plugins' pictures go.
const OWN: &str = "fodmods";

unsafe extern "C" fn picture_from(me: *mut Mod, name: *const c_char, width: u32, height: u32, rgba: *const u8) -> i32 {
    let fits = |n: u32| n.is_power_of_two() && n <= 1024;
    let Some(m) = who(me).filter(|_| fits(width) && fits(height) && !rgba.is_null()) else { return 0 };
    let Some(machine) = machine::try_machine() else { return 0 };
    // SAFETY: a text, and four bytes for each point, by the ABI.
    let (name, points) =
        unsafe { (given(name), std::slice::from_raw_parts(rgba, width as usize * height as usize * 4)) };
    // The game knows it by its name for good, so another picture must have another one.
    let mut hash = DefaultHasher::new();
    (&m.id, name, width, height, points).hash(&mut hash);
    let file = format!("{:016x}.tga", hash.finish());
    let folder = machine.user.join("dev_hdd0/game/NPUB30065/USRDIR/main").join(OWN);
    let to = folder.join(&file);
    let write = || {
        std::fs::create_dir_all(&folder)?;
        std::fs::write(&to, tga(width, height, points))
    };
    if !to.is_file()
        && let Err(e) = write()
    {
        fod_runtime::report::log(&format!("{}: {}: {e}", m.id, to.display()));
        return 0;
    }
    lock(&PICTURES).add(format!("{OWN}/{file}"))
}

/// A picture as a file the game can read: a short head, then the rows from the bottom, blue first.
fn tga(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    const PLAIN: u8 = 2;
    let (w, h) = ((width as u16).to_le_bytes(), (height as u16).to_le_bytes());
    let mut out = vec![0, 0, PLAIN, 0, 0, 0, 0, 0, 0, 0, 0, 0, w[0], w[1], h[0], h[1], 32, 8];
    for row in rgba.chunks_exact(width as usize * 4).rev() {
        row.as_chunks::<4>().0.iter().for_each(|&[r, g, b, a]| out.extend([b, g, r, a]));
    }
    out
}

fn color_at(f: &mut Frame, c: Color) -> u32 {
    let at = f.room(16);
    [c.r, c.g, c.b, c.a].iter().zip(0..).for_each(|(v, n)| write(at + n * 4, v.clamp(0.0, 1.0)));
    at
}

/// Has `work` draw with this colour, and sets it back.
fn colored(color: Color, work: impl FnOnce(&mut Frame)) {
    let Some(set) = renderer(draw::SET_COLOR) else { return };
    calls::with(|f| {
        let at = color_at(f, color);
        f.call(set, &[at.into()]);
        work(f);
        f.call(set, &[0u32.into()]);
    });
}

unsafe extern "C" fn draw_picture(picture: i32, x: f32, y: f32, width: f32, height: f32, color: Color) {
    // SAFETY: only numbers.
    unsafe { draw_part(picture, x, y, width, height, 0.0, 0.0, 1.0, 1.0, color) }
}

unsafe extern "C" fn draw_part(
    picture: i32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    color: Color,
) {
    let (Some((sx, sy)), Some(draw)) = (scale(), renderer(draw::PICTURE)) else { return };
    let number = lock(&PICTURES).number(picture);
    if number == 0 {
        return;
    }
    let mut with = [x * sx, y * sy, width * sx, height * sy, left, top, right, bottom].map(Value::from).to_vec();
    with.push(number.into());
    colored(color, |f| {
        f.call(draw, &with);
    });
}

unsafe extern "C" fn draw_turned(picture: i32, x: f32, y: f32, width: f32, height: f32, degrees: f32, color: Color) {
    let (Some((sx, sy)), Some(draw)) = (scale(), renderer(draw::CORNERS)) else { return };
    let number = lock(&PICTURES).number(picture);
    if number == 0 {
        return;
    }
    let corners = turned([x * sx, y * sy, width * sx, height * sy], degrees);
    colored(color, |f| {
        let (at, parts) = (f.room(32), f.room(32));
        for (n, (corner, part)) in corners.iter().zip([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0f32]]).enumerate() {
            for k in 0..2 {
                let to = (n * 2 + k) as u32 * 4;
                write(at + to, corner[k]);
                write(parts + to, part[k]);
            }
        }
        f.call(draw, &[at.into(), parts.into(), number.into()]);
    });
}

/// The corners of a rectangle turned about its middle, from the left top one round.
fn turned([x, y, w, h]: [f32; 4], degrees: f32) -> [[f32; 2]; 4] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (mx, my) = (x + w / 2.0, y + h / 2.0);
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0f32)].map(|(a, b)| {
        let (dx, dy) = (a * w / 2.0, b * h / 2.0);
        [mx + dx * cos - dy * sin, my + dx * sin + dy * cos]
    })
}

unsafe extern "C" fn fill(x: f32, y: f32, width: f32, height: f32, color: Color) {
    let white = lock(&PICTURES).add("white".into());
    // SAFETY: only numbers.
    unsafe { draw_picture(white, x, y, width, height, color) }
}

/// One of the game's fonts, and how much to scale it for lines height high. The font is the one painted nearest to
/// the size they come out in real points, sy of them for each of the 480.
fn font(height: f32, sy: f32) -> Option<(u32, f32)> {
    let points = height * sy;
    const ALL: [u32; 5] =
        [places::ui_font_1, places::ui_font_2, places::ui_font_3, places::ui_font_4, places::ui_font_5];
    /// 48 parts by the size its letters were painted in, and how high a line is without scaling.
    const PAINTED: u32 = 0x5000;
    const LINE: u32 = 0x5004;
    let mut best: Option<(f32, u32)> = None;
    for font in ALL {
        let (painted, line): (f32, f32) = (read(font + PAINTED), read(font + LINE));
        // The game has not read it yet.
        if !(painted > 0.0 && line > 0.0) {
            continue;
        }
        let size = 48.0 / painted;
        // The smallest that need not be made larger, or else the largest.
        let better = best.is_none_or(|(b, _)| if b < points { size > b } else { size >= points && size < b });
        if better {
            best = Some((size, font));
        }
    }
    best.map(|(_, font)| (font, height / read::<f32>(font + LINE)))
}

fn width_of(text: &str, font: u32, scale: f32) -> f32 {
    let width = renderer(draw::TEXT_WIDTH).and_then(|function| {
        calls::with(|f| {
            let text = f.text(text);
            f.call(function, &[text.into(), font.into(), scale.into(), 0.0f32.into(), 0u32.into()]) as i32
        })
    });
    width.unwrap_or(0) as f32
}

unsafe extern "C" fn text(what: *const c_char, x: f32, y: f32, height: f32, align: u32, color: Color) {
    // SAFETY: a text, by the ABI.
    let what = unsafe { given(what) };
    let (Some((sx, sy)), Some(draw)) = (scale(), renderer(draw::TEXT)) else { return };
    let Some((font, scale)) = font(height, sy).filter(|_| height > 0.0 && !what.is_empty()) else { return };
    let left = match align {
        a if a == Align::Middle as u32 => width_of(&what, font, scale) / 2.0,
        a if a == Align::Right as u32 => width_of(&what, font, scale),
        _ => 0.0,
    };
    // Unlike pictures, the game's texts are placed and sized on a screen of 640 by 480. They start on a whole point.
    calls::with(|f| {
        let (color, text) = (color_at(f, color), f.text(&what));
        let with = [
            (((x - left) * sx).round() / sx).into(),
            ((y * sy).round() / sy).into(),
            font.into(),
            scale.into(),
            color.into(),
            text.into(),
            0.0f32.into(),
            0u32.into(),
            0u32.into(),
        ];
        f.call(draw, &with)
    });
}

unsafe extern "C" fn text_width(what: *const c_char, height: f32) -> f32 {
    // SAFETY: a text, by the ABI.
    let what = unsafe { given(what) };
    let Some((_, sy)) = scale().filter(|_| height > 0.0) else { return 0.0 };
    font(height, sy).map_or(0.0, |(font, scale)| width_of(&what, font, scale))
}

unsafe extern "C" fn from_world(place: Vec3, x: *mut f32, y: *mut f32) -> i32 {
    if !watching() {
        return 0;
    }
    let at = places::cg_refdef;
    let fov = (read::<f32>(at + 0x10), read::<f32>(at + 0x14));
    let Some((sx, sy)) = seen(place, vec3(at + 0x18), get_axis(at + 0x24), fov) else { return 0 };
    // SAFETY: null, or places for a number, by the ABI.
    unsafe {
        give(x, Some(sx));
        give(y, Some(sy));
    }
    1
}

/// Where the eye at `from` sees a place, on a screen of 640 by 480.
fn seen(place: Vec3, from: Vec3, [ahead, left, up]: [Vec3; 3], fov: (f32, f32)) -> Option<(f32, f32)> {
    let way = Vec3 { x: place.x - from.x, y: place.y - from.y, z: place.z - from.z };
    let far = dot(way, ahead);
    if far <= 1.0 {
        return None;
    }
    let part = |side: Vec3, fov: f32| dot(way, side) / (far * (fov / 2.0).to_radians().tan());
    Some((320.0 * (1.0 - part(left, fov.0)), 240.0 * (1.0 - part(up, fov.1))))
}

pub static SCENE: Scene =
    Scene { size: size_of::<Scene>() as u32, model, draw_model, light, polygon, effect, sound, shake };

unsafe extern "C" fn model(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    lock(&MODELS).add(unsafe { given(name) })
}

fn byte(part: f32) -> u8 {
    (part.clamp(0.0, 1.0) * 255.0).round() as u8
}

unsafe extern "C" fn draw_model(model: i32, origin: Vec3, angles: Vec3, scale: f32, color: Color) -> i32 {
    /// How the game keeps a thing in the picture.
    const SIZE: u32 = 0x9C;
    const HOW: u32 = 0x4;
    const MODEL: u32 = 0x8;
    const LIT_AT: u32 = 0xC;
    const AXIS: u32 = 0x1C;
    const SCALED: u32 = 0x40;
    const ORIGIN: u32 = 0x44;
    const OLD_ORIGIN: u32 = 0x54;
    const COLOR: u32 = 0x6C;
    const OBJECT: u32 = 0x90;
    const WHOSE: u32 = 0x94;
    /// Its light is that of the place at `LIT_AT`.
    const LIT_THERE: u32 = 0x80;
    /// The game asks a thing how it stands when it draws it. This one is nothing in particular, and has no say.
    static NOBODY: OnceLock<u32> = OnceLock::new();
    const NOBODY_SIZE: u32 = 0x228;
    let Some(add) = renderer(draw::ADD_MODEL).filter(|_| watching()) else { return 0 };
    let (number, object) = {
        let mut all = lock(&MODELS);
        (all.number(model), all.object(model))
    };
    if number == 0 {
        return 0;
    }
    calls::with(|f| {
        let at = f.room(SIZE);
        write(at, u32::from(object.is_some()));
        write(at + OBJECT, object.unwrap_or(0));
        write(at + WHOSE, *NOBODY.get_or_init(|| machine::small(NOBODY_SIZE)));
        write(at + HOW, LIT_THERE);
        write(at + MODEL, number);
        [LIT_AT, ORIGIN, OLD_ORIGIN].iter().for_each(|n| put_vec3(at + n, origin));
        put_axis(at + AXIS, axis(angles).map(|v| Vec3 { x: v.x * scale, y: v.y * scale, z: v.z * scale }));
        write(at + SCALED, u32::from(scale != 1.0));
        write(at + COLOR, u32::from_be_bytes([color.r, color.g, color.b, color.a].map(byte)));
        f.call(add, &[at.into(), 0u32.into()])
    });
    1
}

unsafe extern "C" fn light(origin: Vec3, radius: f32, color: Color) -> i32 {
    let Some(add) = renderer(draw::ADD_LIGHT).filter(|_| watching() && radius > 0.0 && radius.is_finite()) else {
        return 0;
    };
    // The renderer is given how strong it is, and makes the square of that by 32 how far it reaches.
    let strength = (radius * 32.0).sqrt();
    calls::with(|f| {
        let origin = f.vector([origin.x, origin.y, origin.z]);
        f.call(add, &[origin.into(), strength.into(), color.r.into(), color.g.into(), color.b.into()])
    });
    1
}

unsafe extern "C" fn polygon(picture: i32, corners: *const Corner, count: u32) -> i32 {
    const SIZE: u32 = 0x20;
    let number = lock(&PICTURES).number(picture);
    let Some(add) = renderer(draw::ADD_POLYGON).filter(|_| number != 0 && watching()) else { return 0 };
    if !(3..=64).contains(&count) || corners.is_null() {
        return 0;
    }
    // SAFETY: `count` of them, by the ABI.
    let corners = unsafe { std::slice::from_raw_parts(corners, count as usize) };
    calls::with(|f| {
        let at = f.room(SIZE * count);
        for (c, n) in corners.iter().zip(0..) {
            let at = at + n * SIZE;
            put_vec3(at, c.place);
            [c.s, c.t, c.s, c.t].iter().zip(0..).for_each(|(v, k)| write(at + 0xC + k * 4, *v));
            write(at + 0x1C, u32::from_be_bytes([c.color.r, c.color.g, c.color.b, c.color.a].map(byte)));
        }
        f.call(add, &[number.into(), count.into(), at.into()])
    });
    1
}

unsafe extern "C" fn effect(name: *const c_char, origin: Vec3, way: Vec3) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    if !watching() || name.is_empty() {
        return 0;
    }
    let number = ask_name(client::trap_FX_RegisterEffect, &name);
    if number == 0 {
        return 0;
    }
    calls::with(|f| {
        let origin = f.vector([origin.x, origin.y, origin.z]);
        if way == Vec3::default() {
            f.call(client::trap_FX_PlayEffect, &[number.into(), origin.into()])
        } else {
            let way = f.vector([way.x, way.y, way.z]);
            f.call(client::trap_FX_PlayOrientedEffect, &[number.into(), origin.into(), way.into()])
        }
    });
    1
}

unsafe extern "C" fn sound(alias: *const c_char, origin: *const Vec3) -> i32 {
    // SAFETY: a text, and null or a vector, by the ABI.
    let (alias, origin) = unsafe { (given(alias), origin.as_ref()) };
    if !watching() || alias.is_empty() {
        return 0;
    }
    let found = ask_name(client::trap_PickSoundAlias, &alias);
    if found == 0 {
        return 0;
    }
    match origin {
        None => {
            ask_name(client::CG_PlayLocalSoundAlias, &alias);
        }
        Some(o) => {
            calls::with(|f| {
                let origin = f.vector([o.x, o.y, o.z]);
                f.call(client::trap_PlaySoundAlias, &[found.into(), WORLD.into(), origin.into(), 0u32.into()])
            });
        }
    }
    1
}

unsafe extern "C" fn shake(origin: Vec3, radius: f32, strength: f32, milliseconds: i32) -> i32 {
    if !watching() || !(radius > 0.0 && strength > 0.0 && milliseconds > 0) {
        return 0;
    }
    calls::with(|f| {
        let origin = f.vector([origin.x, origin.y, origin.z]);
        f.call(client::CG_StartShakeCamera, &[strength.into(), milliseconds.into(), origin.into(), radius.into()])
    });
    1
}

pub static MENUS: Menus = Menus { size: size_of::<Menus>() as u32, open, close, close_all, any, add_file };

/// The one of those who can have the keys that is the menus.
const HAVE_KEYS: u32 = 2;

unsafe extern "C" fn open(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    if !calls::is_main() || ask_name(menus::Menus_OpenByName, &name) == 0 {
        return 0;
    }
    write(places::key_catchers, read::<u32>(places::key_catchers) | HAVE_KEYS);
    1
}

/// Gives the keys back to the match when the last menu is closed.
fn closed() {
    if watching() && open_menus().is_empty() {
        write(places::key_catchers, read::<u32>(places::key_catchers) & !HAVE_KEYS);
    }
}

unsafe extern "C" fn close(name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    if !calls::is_main() || !open_menus().iter().any(|m| m.eq_ignore_ascii_case(&name)) {
        return 0;
    }
    calls::with(|f| {
        // As a menu's own script gives it: the place where the rest of the script goes on.
        let (text, rest) = (f.text(&format!("\"{name}\"")), f.room(4));
        write(rest, text);
        f.call(menus::Script_Close, &[0u32.into(), rest.into()])
    });
    closed();
    1
}

unsafe extern "C" fn close_all() -> i32 {
    if !calls::is_main() {
        return 0;
    }
    crate::shape::ask(menus::Menus_CloseAll, &[]);
    closed();
    1
}

unsafe extern "C" fn any() -> i32 {
    (calls::is_main() && read::<u32>(places::key_catchers) & HAVE_KEYS != 0).into()
}

unsafe extern "C" fn add_file(_: *mut Mod, path: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let path = unsafe { given(path) };
    if path.is_empty() {
        return 0;
    }
    asked(|a| a.menus.push(path)).is_some().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_as_a_file() {
        let red_above_blue = [255, 0, 0, 255, 0, 0, 255, 128];
        let t = tga(1, 2, &red_above_blue);
        assert_eq!((t.len(), t[2], t[12], t[14], t[16], t[17]), (18 + 8, 2, 1, 2, 32, 8));
        assert_eq!(&t[18..], [255, 0, 0, 128, 0, 0, 255, 255]);
    }

    #[test]
    fn turning() {
        let close = |a: [[f32; 2]; 4], b: [[f32; 2]; 4]| {
            a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-3)
        };
        assert!(close(turned([0.0, 0.0, 4.0, 2.0], 0.0), [[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0]]));
        assert!(close(turned([0.0, 0.0, 4.0, 2.0], 90.0), [[3.0, -1.0], [3.0, 3.0], [1.0, 3.0], [1.0, -1.0]]));
    }

    #[test]
    fn places_on_the_screen() {
        let ahead = axis(Vec3::default());
        let at = |x, y, z| seen(Vec3 { x, y, z }, Vec3::default(), ahead, (90.0, 90.0));
        assert_eq!(at(100.0, 0.0, 0.0), Some((320.0, 240.0)));
        let (x, y) = at(100.0, -100.0, 100.0).unwrap();
        assert!((x - 640.0).abs() < 0.1 && y.abs() < 0.1, "to the right and up: {x} {y}");
        assert_eq!(at(-5.0, 0.0, 0.0), None);
    }

    #[test]
    fn names_are_kept_once() {
        let mut n = Names { all: Vec::new(), register: 0 };
        assert_eq!((n.add("a".into()), n.add("b".into()), n.add("A".into()), n.add(String::new())), (1, 2, 1, 0));
        assert_eq!(n.add("x".repeat(64)), 0);
        assert_eq!((n.number(0), n.number(9), n.number(-3)), (0, 0, 0));
    }
}
