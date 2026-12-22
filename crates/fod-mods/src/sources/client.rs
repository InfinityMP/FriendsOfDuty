//! What this computer shows: the picture, what lies over it, sounds, menus, keys and files.

use super::{Given, Put};
use crate::known::{client, main as program, menus, places};
use crate::shape::{
    HEAD, angles, ask, axis, ent, get_axis, or_nobody, put_axis, put_changed, put_vec3, scratch, state, text, vec3,
    vec3_if,
};
use crate::state::{given, live, tell};
use fod_plugin::abi::{
    EntityEvent, EventKind as K, FileRead, Frame, HudPart, Key, Menu, Message, MessagePlace, NOBODY, Part, Phase,
    ServerCommand, Sound, View, ViewWeapon,
};
use fod_runtime::guest::{self, bytes, give, read, write};
use fod_runtime::hooks::Call;
use std::cell::{Cell, RefCell};
use std::ffi::CString;

const BEFORE: Phase = Phase::Before;
const AFTER: Phase = Phase::After;

pub fn hooks(put: &mut Put) {
    picture(put);
    panel(put);
    happenings(put);
    menu(put);
    files(put);
}

/// The picture that is made now.
fn frame() -> Frame {
    Frame { head: HEAD, time: read(places::cg_time), step: read(places::cg_frametime) }
}

/// `next`, with everybody told before and after it.
fn around(c: &mut Call, kind: K, mut e: Frame) {
    if tell(kind, BEFORE, &mut e) {
        c.next();
        tell(kind, AFTER, &mut e);
    }
}

/// How the game's description of a view lies in memory.
mod view {
    pub const FOV_X: u32 = 0x10;
    pub const FOV_Y: u32 = 0x14;
    pub const ORIGIN: u32 = 0x18;
    pub const AXIS: u32 = 0x24;
    pub const FLAGS: u32 = 0x4C;
    /// It is the sky, which is drawn first, as a small world of its own.
    pub const SKY: u32 = 0x10;
}

thread_local! {
    /// How wide and high a mod made this picture's view.
    static WIDER: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
}

fn picture(put: &mut Put) {
    put.on(&[K::Frame], client::CG_DrawActiveFrame, |c| {
        let mut e = Frame { time: c.int(0), ..frame() };
        if tell(K::Frame, BEFORE, &mut e) {
            c.next();
            tell(K::Frame, AFTER, &mut frame());
        }
    });
    // The view is as it will be, and nothing was drawn with it yet.
    put.on(&[K::View], client::CG_DrawSkyBoxPortal, |c| {
        let at = places::cg_refdef;
        let mut e = View {
            head: HEAD,
            origin: vec3(at + view::ORIGIN),
            angles: vec3(places::cg_refdef_angles),
            fov_x: read(at + view::FOV_X),
            fov_y: read(at + view::FOV_Y),
            player: read(places::cg_predicted_state + state::PLAYER),
        };
        let was = e;
        tell(K::View, AFTER, &mut e);
        if was.origin != e.origin {
            put_vec3(at + view::ORIGIN, e.origin);
        }
        if was.angles != e.angles {
            put_vec3(places::cg_refdef_angles, e.angles);
            put_axis(at + view::AXIS, axis(e.angles));
        }
        put_changed(at + view::FOV_X, was.fov_x, e.fov_x);
        put_changed(at + view::FOV_Y, was.fov_y, e.fov_y);
        WIDER.set(((was.fov_x, was.fov_y) != (e.fov_x, e.fov_y)).then_some((e.fov_x, e.fov_y)));
        c.next();
    });
    put.on(&[K::View], client::trap_R_RenderScene, |c| {
        let at = c.whole(0);
        // The game works out the sky's view for itself.
        if let Some((x, y)) = WIDER.get().filter(|_| read::<u32>(at + view::FLAGS) & view::SKY != 0) {
            write(at + view::FOV_X, x);
            write(at + view::FOV_Y, y);
        }
        c.next();
    });
    put.on(&[K::ViewWeapon], client::CG_AddPlayerWeapon, |c| {
        const AXIS: u32 = 0x1C;
        const ORIGIN: u32 = 0x44;
        let (hand, player) = (c.whole(0), c.whole(1));
        if player == 0 {
            // Somebody else's, in their hands.
            return c.next();
        }
        let mut e = ViewWeapon {
            head: HEAD,
            player: read(player + state::PLAYER),
            weapon: read(player + state::WEAPON),
            origin: vec3(hand + ORIGIN),
            angles: angles(get_axis(hand + AXIS)),
            aim: read(player + state::AIM),
        };
        let was = e;
        if !tell(K::ViewWeapon, BEFORE, &mut e) {
            c.set_whole(3, 0);
        }
        if was.origin != e.origin {
            put_vec3(hand + ORIGIN, e.origin);
        }
        if was.angles != e.angles {
            put_axis(hand + AXIS, axis(e.angles));
        }
        c.next();
        tell(K::ViewWeapon, AFTER, &mut e);
    });
    put.on(&[K::SceneDraw], client::trap_FX_AddAllToScene, |c| {
        // There is nothing to keep from happening: this is only the moment.
        tell(K::SceneDraw, BEFORE, &mut frame());
        c.next();
        tell(K::SceneDraw, AFTER, &mut frame());
    });
}

fn part(part: u32) -> HudPart {
    HudPart { head: HEAD, part, x: 0.0, y: 0.0, width: 0.0, height: 0.0 }
}

fn panel(put: &mut Put) {
    put.on(&[K::HudDraw], client::CG_Draw2D, |c| around(c, K::HudDraw, frame()));
    let parts = [
        (Part::Crosshair, client::CG_DrawCrosshair),
        (Part::Names, client::CG_DrawCrosshairNames),
        (Part::Panel, client::Menu_PaintAll),
        (Part::ScriptElements, client::CG_DrawHudElems),
        (Part::DamageMarks, client::CG_DrawDamageMark),
        (Part::Chat, client::CG_DrawTeamInfo),
    ];
    for (which, function) in parts {
        put.on(&[K::HudPart], function, move |c| {
            let mut e = part(which as u32);
            if tell(K::HudPart, BEFORE, &mut e) {
                c.next();
                tell(K::HudPart, AFTER, &mut e);
            }
        });
    }
    put.on(&[K::HudPart], client::CG_DrawScopeOverlay, |c| {
        let mut e = part(Part::Scope as u32);
        if tell(K::HudPart, BEFORE, &mut e) {
            c.next();
            let clear = c.cpu().fpr[1];
            tell(K::HudPart, AFTER, &mut e);
            c.cpu().fpr[1] = clear;
        } else {
            // How much of the rest is seen beside the scope: all of it.
            c.cpu().fpr[1] = 1.0;
        }
    });
    put.on(&[K::HudPart], client::CG_DrawScoreboard, |c| {
        let mut e = part(Part::Scores as u32);
        if ask(client::CG_ScoreboardShown, &[]) == 0 {
            return c.next();
        }
        if tell(K::HudPart, BEFORE, &mut e) {
            c.next();
            let shown = c.result();
            tell(K::HudPart, AFTER, &mut e);
            c.give(shown);
        } else {
            c.give(0);
        }
    });
    put.on(&[K::HudPart], client::CG_OwnerDraw, |c| {
        // Six numbers with a fraction come first, and take six places.
        let piece = c.whole(6);
        let mut e = HudPart {
            head: HEAD,
            part: Part::Piece as u32 + piece,
            x: c.real(0),
            y: c.real(1),
            width: c.real(2),
            height: c.real(3),
        };
        if tell(K::HudPart, BEFORE, &mut e) {
            [e.x, e.y, e.width, e.height].iter().zip(0..).for_each(|(v, n)| c.set_real(n, *v));
            c.next();
            tell(K::HudPart, AFTER, &mut e);
        }
    });
}

/// Those the game shows as soon as it hears of them, before their time comes; all others wait for it. For the player at
/// this computer it knows them itself, and shows them all in one way.
fn early(event: i32) -> bool {
    matches!(event, 0x9F..=0xA3 | 0xA8..=0xAA | 0xAD..=0xB0 | 0xC3)
}

/// The word that begins what the host's plugins send.
pub const WORD: &str = "Zfod";

fn happenings(put: &mut Put) {
    /// Of a thing on this computer: what is known of its next step.
    const NEXT: u32 = 0xF0;
    put.on(&[K::EntityEvent], client::CG_EntityEvent, |c| {
        let (at, event, own) = (c.whole(0), c.int(1), c.whole(2) != 0);
        if early(event) && !own { c.next() } else { happens(c, at, event) }
    });
    put.on(&[K::EntityEvent], client::CG_EntityPreEvent, |c| {
        let (at, event) = (c.whole(0) + NEXT, c.int(1));
        if early(event) { happens(c, at, event) } else { c.next() }
    });
    for (place, function) in
        [(MessagePlace::Lines, client::trap_GameMessage), (MessagePlace::Bold, client::trap_GameMessageBold)]
    {
        put.on(&[K::Message], function, move |c| {
            let was = text(c.whole(0));
            let mut e = Message { head: HEAD, place: place as u32, text: was };
            if !tell(K::Message, BEFORE, &mut e) {
                return;
            }
            if !std::ptr::eq(e.text, was) {
                // SAFETY: a text the plugin keeps until the event is over.
                c.set_whole(0, scratch::text(&unsafe { given(e.text) }));
            }
            e.text = text(c.whole(0));
            c.next();
            tell(K::Message, AFTER, &mut e);
        });
    }
    put.on(&[K::Message], client::trap_KillMessage, |c| {
        // Each name, and the colour it is written in.
        let both = format!("{}\n{}", guest::text(c.whole(0)), guest::text(c.whole(2)));
        let both = CString::new(both).unwrap_or_default();
        let mut e = Message { head: HEAD, place: MessagePlace::Kills as u32, text: both.as_ptr() };
        if tell(K::Message, BEFORE, &mut e) {
            c.next();
            e.text = both.as_ptr();
            tell(K::Message, AFTER, &mut e);
        }
    });
    if put.live.wants(K::ServerCommand) || !put.live.ears.is_empty() {
        put.out.push(super::hook(client::trap_GetServerCommand, 0, |c| {
            c.next();
            if c.result() == 0 {
                return;
            }
            let (first, line) = super::server::command();
            // Without an answer the game goes on to the next one.
            if first == WORD {
                crate::tables::net::arrived(NOBODY, &line);
                return c.give(0);
            }
            let line = CString::new(line).unwrap_or_default();
            let mut e = ServerCommand { head: HEAD, text: line.as_ptr() };
            if !tell(K::ServerCommand, BEFORE, &mut e) {
                c.give(0);
            }
        }));
    }
    put.on(&[K::Sound], client::trap_PlaySoundAlias, |c| {
        let (sound, origin) = (c.whole(0), vec3_if(c.whole(2)));
        if sound == 0 {
            return c.next();
        }
        let was = text(read(sound));
        let mut e = Sound {
            head: HEAD,
            alias: was,
            entity: or_nobody(c.whole(1)),
            origin: origin.unwrap_or_default(),
            has_origin: origin.is_some().into(),
        };
        if !tell(K::Sound, BEFORE, &mut e) {
            return c.give(0);
        }
        if !std::ptr::eq(e.alias, was) {
            // SAFETY: a text the plugin keeps until the event is over.
            let name = scratch::text(&unsafe { given(e.alias) });
            let other = ask(client::trap_PickSoundAlias, &[name.into()]) as u32;
            if other != 0 {
                c.set_whole(0, other);
            }
            e.alias = text(name);
        }
        if origin.is_some_and(|was| was != e.origin) {
            c.set_whole(2, scratch::vector(e.origin));
        }
        c.next();
        let length = c.result();
        tell(K::Sound, AFTER, &mut e);
        c.give(length);
    });
}

fn happens(c: &mut Call, at: u32, event: i32) {
    let mut e = EntityEvent { head: HEAD, entity: read(at), event, about: read(at + ent::EVENT_ABOUT) };
    if tell(K::EntityEvent, BEFORE, &mut e) {
        c.next();
        tell(K::EntityEvent, AFTER, &mut e);
    }
}

/// How the game's menus lie in memory.
pub mod window {
    pub const SIZE: u32 = 0x710;
    pub const NAME: u32 = 0x20;
    pub const FLAGS: u32 = 0x48;
    pub const VISIBLE: u32 = 4;
}

fn menu(put: &mut Put) {
    put.on(&[K::MenuOpen], menus::Menus_Activate, |c| {
        let name = CString::new(guest::text(read(c.whole(0) + window::NAME))).unwrap_or_default();
        let mut e = Menu { head: HEAD, name: name.as_ptr() };
        if tell(K::MenuOpen, BEFORE, &mut e) {
            c.next();
            tell(K::MenuOpen, AFTER, &mut e);
        }
    });
    put.on(&[K::MenuDraw], menus::UI_Refresh, |c| {
        let e = Frame { head: HEAD, time: c.int(0), step: read(places::cg_frametime) };
        around(c, K::MenuDraw, e);
    });
    put.on(&[K::Key], program::CL_KeyEvent, |c| {
        let mut e = Key { head: HEAD, key: c.int(0), down: i32::from(c.whole(1) != 0) };
        if tell(K::Key, BEFORE, &mut e) {
            c.next();
            tell(K::Key, AFTER, &mut e);
        }
    });
}

/// The menus that are open, by name.
pub fn open_menus() -> Vec<String> {
    const MOST: u32 = 64;
    let count = read::<u32>(places::ui_menu_count).min(MOST);
    let all = (0..count).map(|n| places::ui_menus + n * window::SIZE);
    let open = all.filter(|m| read::<u32>(m + window::FLAGS) & window::VISIBLE != 0);
    open.map(|m| guest::text(read(m + window::NAME))).collect()
}

/// Once in every turn of the game's main thread.
pub fn turn() {
    super::server::forget_weapon();
    if live().is_none_or(|l| !l.wants(K::MenuClose)) {
        return;
    }
    // The game closes menus in many places. They are all noticed here, a moment later.
    thread_local! {
        static OPEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    let now = open_menus();
    let before = OPEN.replace(now.clone());
    for name in before.into_iter().filter(|n| !now.contains(n)) {
        let name = CString::new(name).unwrap_or_default();
        tell(K::MenuClose, AFTER, &mut Menu { head: HEAD, name: name.as_ptr() });
    }
}

fn files(put: &mut Put) {
    put.on(&[K::FileRead], program::FS_ReadFile, |c| {
        let (path, to) = (c.whole(0), c.whole(1));
        if path == 0 {
            return c.next();
        }
        let path = CString::new(guest::text(path)).unwrap_or_default();
        let mut e = FileRead { head: HEAD, path: path.as_ptr(), data: std::ptr::null(), length: 0 };
        if !tell(K::FileRead, BEFORE, &mut e) {
            give(to, 0u32);
            return c.give(u32::MAX);
        }
        // Who only wants to know how long it is must hear the same length as who reads it.
        let place = if to == 0 { scratch::some(&[0; 4]) } else { to };
        c.set_whole(1, place);
        c.next();
        let (mut at, mut length) = (read::<u32>(place), c.int(0));
        let there = at != 0 && length >= 0;
        let was = if there { text(at).cast::<u8>() } else { std::ptr::null() };
        (e.data, e.length) = (was, if there { length as u32 } else { 0 });
        let old = e.length;
        tell(K::FileRead, AFTER, &mut e);
        if !e.data.is_null() && !(std::ptr::eq(e.data, was) && e.length == old) {
            // SAFETY: bytes the plugin keeps until the event is over.
            let new = unsafe { std::slice::from_raw_parts(e.data, e.length as usize) };
            // The old one goes after the new one is copied: it may be a part of it.
            let copy = new.to_vec();
            if there {
                ask(program::Hunk_FreeTempMemory, &[at.into()]);
            } else {
                write(places::files_held, read::<u32>(places::files_held) + 1);
            }
            at = ask(program::Hunk_AllocateTempMemory, &[(e.length + 1).into()]) as u32;
            length = e.length as i32;
            bytes(at, copy.len()).copy_from_slice(&copy);
            write(at + e.length, 0u8);
        }
        if to == 0 && at != 0 {
            ask(program::FS_FreeFile, &[at.into()]);
        } else {
            write(place, at);
        }
        c.set_int(0, length);
    });
}

/// Buttons a mod holds down for the player at this computer.
pub mod held {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    static HELD: AtomicU32 = AtomicU32::new(0);

    pub fn hold(buttons: u32, down: bool) {
        if down {
            HELD.fetch_or(buttons, Relaxed)
        } else {
            HELD.fetch_and(!buttons, Relaxed)
        };
    }

    /// Adds them to what the player's own hands do.
    pub fn hook() -> fod_runtime::hooks::Request {
        crate::sources::hook(program::CL_CreateCmd, 0, |c| {
            let out = c.whole(0);
            c.next();
            let held = HELD.load(Relaxed);
            if held != 0 {
                crate::shape::press(out, held, held);
            }
        })
    }
}
