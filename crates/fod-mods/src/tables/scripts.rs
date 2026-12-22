//! Functions for the game's scripts, and telling them things.
//!
//! A script's error leaves everything that runs at once, without coming back. So nothing here may cause one while a
//! plugin's callback runs: what is wrong is noted, and told to the game when the callback has returned.

use crate::known::{game, places};
use crate::shape::{ENTITIES, ask, hosting, scratch, used, vec3};
use crate::sources::{Given, hook};
use crate::state::{Function, User, asked, give_text, given, live, who};
use fod_plugin::abi::{Entity, Mod, NOBODY, ScriptCall, ScriptCallback, ScriptType, Scripts, Vec3};
use fod_ppu::cpu::Cpu;
use fod_runtime::calls;
use fod_runtime::guest::{self, read, write};
use fod_runtime::hooks::Request;
use fod_runtime::machine::own_function;
use std::ffi::{c_char, c_void};

pub static SCRIPTS: Scripts = Scripts {
    size: size_of::<Scripts>() as u32,
    add_function,
    add_method,
    entity,
    count,
    kind,
    get_int,
    get_float,
    get_text,
    get_vec3,
    get_entity,
    give_int,
    give_float,
    give_text: give_words,
    give_vec3,
    give_entity,
    error,
    notify,
};

/// One call of a plugin's function by a script. What a plugin holds as its `ScriptCall` is a pointer to this.
#[derive(Default)]
struct Asking {
    entity: Entity,
    count: u32,
    result: Option<Answer>,
    error: Option<String>,
}

enum Answer {
    Int(i32),
    Float(f32),
    Text(String),
    Vector(Vec3),
    Entity(Entity),
}

unsafe fn add(me: *mut Mod, name: *const c_char, method: bool, callback: ScriptCallback, user: *mut c_void) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) }.to_ascii_lowercase();
    if who(me).is_none() || name.is_empty() {
        return 0;
    }
    let f = Function { name, method, callback, user: User::new(user), seen: Default::default() };
    asked(|a| a.functions.push(f)).is_some().into()
}
unsafe extern "C" fn add_function(me: *mut Mod, name: *const c_char, call: ScriptCallback, user: *mut c_void) -> i32 {
    // SAFETY: what the plugin gave.
    unsafe { add(me, name, false, call, user) }
}
unsafe extern "C" fn add_method(me: *mut Mod, name: *const c_char, call: ScriptCallback, user: *mut c_void) -> i32 {
    // SAFETY: what the plugin gave.
    unsafe { add(me, name, true, call, user) }
}

/// Where the game asks what a script's word means. The last mod that has it counts.
pub fn hooks() -> Vec<Request> {
    let has = |method| live().is_some_and(|l| l.functions.iter().any(|f| f.method == method));
    [(game::Scr_GetFunction, false), (game::Scr_GetMethod, true)]
        .into_iter()
        .filter(|(_, method)| has(*method))
        .map(|(function, method)| {
            hook(function, 0, move |c| {
                let (name, kind) = (guest::text(read(c.whole(0))).to_ascii_lowercase(), c.whole(1));
                let all = live().map_or(&[][..], |l| &l.functions);
                match all.iter().rev().find(|f| f.method == method && f.name == name) {
                    None => c.next(),
                    Some(f) => {
                        // Not one for developers only.
                        write(kind, 0u32);
                        c.give(seen(f));
                    }
                }
            })
        })
        .collect()
}

/// The function as the game sees it: each has its own address, by which it is known when it is called.
fn seen(f: &Function) -> u32 {
    *f.seen.get_or_init(|| {
        let what = if f.method { "method" } else { "function" };
        own_function(Box::leak(format!("a mod's script {what} {}", f.name).into_boxed_str()), called)
    })
}

/// A script calls one of them.
fn called(c: &mut Cpu) -> u64 {
    let at = c.ctr as u32;
    let is = |f: &&Function| f.seen.get().is_some_and(|&d| read::<u32>(d) == at);
    let Some(f) = live().and_then(|l| l.functions.iter().find(is)) else { return 0 };
    let mut asking = Asking {
        entity: if f.method { c.gpr[3] as i32 } else { NOBODY },
        count: ask(game::Scr_GetNumParam, &[]) as u32,
        ..Default::default()
    };
    // SAFETY: the plugin's callback, on the game's main thread, with a call that waits for it.
    unsafe { (f.callback)(std::ptr::from_mut(&mut asking).cast(), f.user.get()) };
    let (function, with) = if let Some(e) = asking.error.take() {
        (game::Scr_Error, scratch::text(&format!("{}: {e}", f.name)).into())
    } else {
        match asking.result.take() {
            None => return 0,
            Some(Answer::Int(v)) => (game::Scr_AddInt, v.into()),
            Some(Answer::Float(v)) => (game::Scr_AddFloat, v.into()),
            Some(Answer::Text(v)) => (game::Scr_AddString, scratch::text(&v).into()),
            Some(Answer::Vector(v)) => (game::Scr_AddVector, scratch::vector(v).into()),
            Some(Answer::Entity(n)) if used(n).is_some() => {
                calls::with(|f| f.call(game::Scr_AddEntityNum, &[n.into(), 0u32.into()]));
                return 0;
            }
            Some(Answer::Entity(_)) => return 0,
        }
    };
    // Nothing of ours is left to clean up here: an error does not come back.
    drop(asking);
    ask(function, &[with]);
    0
}

/// # Safety
/// `call` is what a script function's callback got, and it did not return yet.
unsafe fn of<'a>(call: *mut ScriptCall) -> &'a mut Asking {
    // SAFETY: the caller's promise.
    unsafe { &mut *call.cast::<Asking>() }
}

/// The game's own numbers for kinds of values.
mod is {
    pub const UNDEFINED: u32 = 0;
    pub const TEXT: u32 = 1;
    /// The name of a text in the language files.
    pub const NAME: u32 = 2;
    pub const VECTOR: u32 = 3;
    pub const FLOAT: u32 = 4;
    pub const INT: u32 = 5;
    pub const OBJECT: u32 = 7;
    /// Of an object.
    pub const ENTITY: u32 = 13;
}

impl Asking {
    fn kind(&self, n: u32) -> u32 {
        if n < self.count { ask(game::Scr_GetType, &[n.into()]) as u32 } else { is::UNDEFINED }
    }

    fn wrong(&mut self, n: u32, wanted: &str) {
        let e = format!("argument {} is not {wanted}", n + 1);
        self.error.get_or_insert(e);
    }

    fn number(&mut self, n: u32) -> f64 {
        match self.kind(n) {
            is::INT => f64::from(ask(game::Scr_GetInt, &[n.into()]) as i32),
            is::FLOAT => calls::with(|f| f.call_float(game::Scr_GetFloat, &[n.into()])).unwrap_or(0.0),
            _ => {
                self.wrong(n, "a number");
                0.0
            }
        }
    }
}

unsafe extern "C" fn entity(call: *mut ScriptCall) -> Entity {
    // SAFETY: the ABI lets this be used inside the callback only, as all of these.
    unsafe { of(call) }.entity
}

unsafe extern "C" fn count(call: *mut ScriptCall) -> u32 {
    // SAFETY: as above.
    unsafe { of(call) }.count
}

unsafe extern "C" fn kind(call: *mut ScriptCall, n: u32) -> u32 {
    // SAFETY: as above.
    let kind = match unsafe { of(call) }.kind(n) {
        is::UNDEFINED => ScriptType::Undefined,
        is::TEXT | is::NAME => ScriptType::Text,
        is::VECTOR => ScriptType::Vector,
        is::FLOAT => ScriptType::Float,
        is::INT => ScriptType::Int,
        is::OBJECT if ask(game::Scr_GetPointerType, &[n.into()]) as u32 == is::ENTITY => ScriptType::Entity,
        _ => ScriptType::Other,
    };
    kind as u32
}

unsafe extern "C" fn get_int(call: *mut ScriptCall, n: u32) -> i32 {
    // SAFETY: as above.
    unsafe { of(call) }.number(n) as i32
}

unsafe extern "C" fn get_float(call: *mut ScriptCall, n: u32) -> f32 {
    // SAFETY: as above.
    unsafe { of(call) }.number(n) as f32
}

unsafe extern "C" fn get_text(call: *mut ScriptCall, n: u32, out: *mut c_char, size: u32) -> u32 {
    // SAFETY: as above.
    let call = unsafe { of(call) };
    let function = match call.kind(n) {
        is::TEXT => game::Scr_GetString,
        is::NAME => game::Scr_GetIString,
        _ => {
            call.wrong(n, "a text");
            // SAFETY: room for `size` bytes, by the ABI.
            return unsafe { give_text(b"", out, size) };
        }
    };
    let text = guest::text(ask(function, &[n.into()]) as u32);
    // SAFETY: as above.
    unsafe { give_text(text.as_bytes(), out, size) }
}

unsafe extern "C" fn get_vec3(call: *mut ScriptCall, n: u32) -> Vec3 {
    // SAFETY: as above.
    let call = unsafe { of(call) };
    if call.kind(n) != is::VECTOR {
        call.wrong(n, "a vector");
        return Vec3::default();
    }
    let value = calls::with(|f| {
        let room = f.room(12);
        f.call(game::Scr_GetVector, &[n.into(), room.into()]);
        vec3(room)
    });
    value.unwrap_or_default()
}

unsafe extern "C" fn get_entity(call: *mut ScriptCall, n: u32) -> Entity {
    // SAFETY: as above.
    let of_call = unsafe { of(call) };
    let is_one = of_call.kind(n) == is::OBJECT && ask(game::Scr_GetPointerType, &[n.into()]) as u32 == is::ENTITY;
    // The game must not be asked for one that is none: it would leave everything at once.
    let ask_game = || {
        calls::with(|f| {
            let class = f.room(4);
            let found = f.call(game::Scr_GetEntityRef, &[n.into(), class.into()]) as i32 & 0xFFFF;
            (read::<u32>(class) == 0 && found < ENTITIES).then_some(found)
        })
    };
    match is_one.then(ask_game).flatten().flatten() {
        Some(n) => n,
        None => {
            of_call.wrong(n, "an entity");
            NOBODY
        }
    }
}

unsafe extern "C" fn give_int(call: *mut ScriptCall, value: i32) {
    // SAFETY: as above.
    unsafe { of(call) }.result = Some(Answer::Int(value));
}
unsafe extern "C" fn give_float(call: *mut ScriptCall, value: f32) {
    // SAFETY: as above.
    unsafe { of(call) }.result = Some(Answer::Float(value));
}
unsafe extern "C" fn give_words(call: *mut ScriptCall, value: *const c_char) {
    // SAFETY: as above, and a text.
    unsafe { of(call).result = Some(Answer::Text(given(value))) };
}
unsafe extern "C" fn give_vec3(call: *mut ScriptCall, value: Vec3) {
    // SAFETY: as above.
    unsafe { of(call) }.result = Some(Answer::Vector(value));
}
unsafe extern "C" fn give_entity(call: *mut ScriptCall, value: Entity) {
    // SAFETY: as above.
    unsafe { of(call) }.result = Some(Answer::Entity(value));
}

unsafe extern "C" fn error(call: *mut ScriptCall, text: *const c_char) {
    // SAFETY: as above, and a text.
    unsafe { of(call).error = Some(given(text)) };
}

unsafe extern "C" fn notify(n: Entity, name: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let Some(e) = used(n).filter(|_| hosting() && !name.is_empty()) else { return 0 };
    debug_assert!(e >= places::g_entities);
    calls::with(|f| {
        let text = f.text(&name);
        let id = f.call(game::SL_GetString, &[text.into(), 0u32.into()]) as u32 & 0xFFFF;
        f.call(game::Scr_Notify, &[e.into(), id.into(), 0u32.into()])
    });
    1
}
