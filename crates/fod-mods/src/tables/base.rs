//! The plugin itself, the game's memory and functions, hooks and events, the console and files.

use crate::known::{self, main as program};
use crate::shape::ask;
use crate::state::{Command, Listener, User, asked, early_file, give, give_text, given, in_use, live, lock, who};
use fod_plugin::abi::{
    Call as Token, CommandCallback, Console, Core, EventCallback, EventKind, Events, Files, HookCallback, Hooks,
    Memory, Mod, Value,
};
use fod_runtime::calls::{self, Value as Given};
use fod_runtime::guest::{self, Number, bytes, read, write};
use fod_runtime::hooks::Call;
use fod_runtime::machine;
use fod_runtime::report::log;
use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use std::time::Instant;

pub static CORE: Core = Core {
    size: size_of::<Core>() as u32,
    log: say,
    fail,
    folder,
    data_folder,
    option_number,
    option_text,
    clock,
    has_mod,
    offer,
    find,
    later,
};

unsafe extern "C" fn say(me: *mut Mod, level: u32, text: *const c_char) {
    let who = who(me).map_or("a plugin", |m| &m.id);
    let level = ["", "warning: ", "error: "].get(level as usize).copied().unwrap_or("");
    // SAFETY: a text, by the ABI.
    log(&format!("{who}: {level}{}", unsafe { given(text) }));
}

unsafe extern "C" fn fail(me: *mut Mod, text: *const c_char) {
    if let Some(m) = who(me) {
        // SAFETY: a text, by the ABI.
        *lock(&m.fault) = Some(unsafe { given(text) });
    }
}

unsafe extern "C" fn folder(me: *mut Mod, out: *mut c_char, size: u32) -> u32 {
    let path = who(me).map(|m| m.folder.to_string_lossy().into_owned()).unwrap_or_default();
    // SAFETY: room for `size` bytes, by the ABI.
    unsafe { give_text(path.as_bytes(), out, size) }
}

unsafe extern "C" fn data_folder(me: *mut Mod, out: *mut c_char, size: u32) -> u32 {
    let Some(m) = who(me) else { return 0 };
    if let Err(e) = std::fs::create_dir_all(&m.data) {
        log(&format!("{}: {}: {e}", m.id, m.data.display()));
    }
    // SAFETY: as above.
    unsafe { give_text(m.data.to_string_lossy().as_bytes(), out, size) }
}

unsafe extern "C" fn option_number(me: *mut Mod, id: *const c_char, out: *mut f64) -> i32 {
    // SAFETY: a text, and a place for a number, by the ABI.
    unsafe {
        let value = who(me).and_then(|m| m.options.get(&given(id)));
        give(out, value.and_then(|v| v.as_f64().or(v.as_bool().map(f64::from))))
    }
}

unsafe extern "C" fn option_text(me: *mut Mod, id: *const c_char, out: *mut c_char, size: u32) -> u32 {
    // SAFETY: a text, and room for `size` bytes, by the ABI.
    unsafe {
        let value = who(me).and_then(|m| m.options.get(&given(id)));
        give_text(value.and_then(|v| v.as_str()).unwrap_or_default().as_bytes(), out, size)
    }
}

unsafe extern "C" fn clock() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

unsafe extern "C" fn has_mod(id: *const c_char) -> i32 {
    // SAFETY: a text, by the ABI.
    in_use(&unsafe { given(id) }).into()
}

struct Offer {
    name: String,
    version: u32,
    table: User,
}
static OFFERS: Mutex<Vec<Offer>> = Mutex::new(Vec::new());

unsafe extern "C" fn offer(_: *mut Mod, name: *const c_char, version: u32, table: *const c_void) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let mut all = lock(&OFFERS);
    if name.is_empty() || table.is_null() || all.iter().any(|o| o.name == name && o.version == version) {
        return 0;
    }
    all.push(Offer { name, version, table: User::new(table.cast_mut()) });
    1
}

unsafe extern "C" fn find(name: *const c_char, version: u32) -> *const c_void {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let all = lock(&OFFERS);
    let found = all.iter().find(|o| o.name == name && o.version == version);
    found.map_or(std::ptr::null(), |o| o.table.get().cast_const())
}

type Work = unsafe extern "C" fn(*mut c_void);
static LATER: Mutex<Vec<(Work, User)>> = Mutex::new(Vec::new());

unsafe extern "C" fn later(_: *mut Mod, work: Work, user: *mut c_void) {
    lock(&LATER).push((work, User::new(user)));
}

/// Does what the plugins put off until this turn. What that puts off again waits for the next one.
pub fn run_later() {
    let all = std::mem::take(&mut *lock(&LATER));
    for (work, user) in all {
        // SAFETY: what the plugin asked for, once, on the game's main thread.
        unsafe { work(user.get()) }
    }
}

pub static MEMORY: Memory = Memory {
    size: size_of::<Memory>() as u32,
    start,
    get_u8: get::<u8>,
    get_u16: get::<u16>,
    get_u32: get::<u32>,
    get_f32: get::<f32>,
    get_text,
    set_u8: set::<u8>,
    set_u16: set::<u16>,
    set_u32: set::<u32>,
    set_f32: set::<f32>,
    room,
    address,
    call,
};

/// Whether there is a game yet.
fn there() -> bool {
    machine::try_machine().is_some()
}

unsafe extern "C" fn start() -> *mut u8 {
    guest::start()
}
unsafe extern "C" fn get<T: Number + Default>(at: u32) -> T {
    if there() { read(at) } else { T::default() }
}
unsafe extern "C" fn set<T: Number>(at: u32, value: T) {
    if there() {
        write(at, value);
    }
}
unsafe extern "C" fn get_text(at: u32, out: *mut c_char, size: u32) -> u32 {
    let text = if there() && at != 0 { guest::text(at) } else { String::new() };
    // SAFETY: room for `size` bytes, by the ABI.
    unsafe { give_text(text.as_bytes(), out, size) }
}
unsafe extern "C" fn room(size: u32) -> u32 {
    if there() && (1..0x100_0000).contains(&size) { machine::small(size) } else { 0 }
}
unsafe extern "C" fn address(name: *const c_char) -> u32 {
    // SAFETY: a text, by the ABI.
    known::address(&unsafe { given(name) }).unwrap_or(0)
}

/// What a function of the game can be given here.
const MOST: u32 = 26;

unsafe extern "C" fn call(function: u32, with: *const Value, count: u32, result: *mut Value) -> i32 {
    if count > MOST || (count > 0 && with.is_null()) || !calls::is_main() || !starts(function) {
        return 0;
    }
    // SAFETY: `count` of them, by the ABI.
    let with = if count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(with, count as usize) } };
    let with: Vec<Given> =
        with.iter().map(|v| if v.kind == 0 { Given::Int(v.whole as u64) } else { Given::Float(v.real) }).collect();
    let given = calls::with(|f| {
        let whole = f.call(function, &with);
        Value { kind: 0, whole: whole as i64, real: f.real_result() }
    });
    if result.is_null() {
        return given.is_some().into();
    }
    // SAFETY: a place for one, by the ABI.
    unsafe { give(result, given) }
}

/// Whether a function of the game begins here.
fn starts(function: u32) -> bool {
    function != 0 && machine::machine().loaded.function_of(function) == function
}

pub static HOOKS: Hooks = Hooks {
    size: size_of::<Hooks>() as u32,
    add: add_hook,
    next,
    get_int,
    set_int,
    get_float,
    set_float,
    get_result,
    set_result,
    get_float_result,
    set_float_result,
    caller,
};

unsafe extern "C" fn add_hook(
    me: *mut Mod,
    function: u32,
    priority: i32,
    callback: HookCallback,
    user: *mut c_void,
) -> i32 {
    let user = User::new(user);
    // SAFETY: the plugin's callback, on the game's main thread, with a call that waits for it.
    let handler = move |c: &mut Call| unsafe { callback(std::ptr::from_mut(c).cast(), user.get()) };
    let Some(m) = who(me) else { return 0 };
    if function == 0 {
        log(&format!("{}: it wants to hook a function that is not known", m.id));
        return 0;
    }
    asked(|a| a.hooks.push(crate::sources::hook(function, priority, handler))).is_some().into()
}

/// # Safety
/// `call` is what a hook's callback got, and it did not return yet.
unsafe fn of<'a>(call: *mut Token) -> &'a mut Call {
    // SAFETY: the caller's promise.
    unsafe { &mut *call.cast::<Call>() }
}

// SAFETY, for all of these: the ABI lets them be used inside the callback only.
#[allow(clippy::undocumented_unsafe_blocks)]
mod in_a_call {
    use super::*;

    pub unsafe extern "C" fn next(call: *mut Token) {
        unsafe { of(call) }.next();
    }
    pub unsafe extern "C" fn get_int(call: *mut Token, n: u32) -> i64 {
        if n < 8 { unsafe { of(call) }.cpu().gpr[3 + n as usize] as i64 } else { 0 }
    }
    pub unsafe extern "C" fn set_int(call: *mut Token, n: u32, value: i64) {
        if n < 8 {
            unsafe { of(call) }.cpu().gpr[3 + n as usize] = value as u64;
        }
    }
    pub unsafe extern "C" fn get_float(call: *mut Token, n: u32) -> f64 {
        if n < 13 { unsafe { of(call) }.cpu().fpr[1 + n as usize] } else { 0.0 }
    }
    pub unsafe extern "C" fn set_float(call: *mut Token, n: u32, value: f64) {
        if n < 13 {
            unsafe { of(call) }.cpu().fpr[1 + n as usize] = value;
        }
    }
    pub unsafe extern "C" fn get_result(call: *mut Token) -> i64 {
        unsafe { get_int(call, 0) }
    }
    pub unsafe extern "C" fn set_result(call: *mut Token, value: i64) {
        unsafe { set_int(call, 0, value) }
    }
    pub unsafe extern "C" fn get_float_result(call: *mut Token) -> f64 {
        unsafe { get_float(call, 0) }
    }
    pub unsafe extern "C" fn set_float_result(call: *mut Token, value: f64) {
        unsafe { set_float(call, 0, value) }
    }
    pub unsafe extern "C" fn caller(call: *mut Token) -> u32 {
        unsafe { of(call) }.caller()
    }
}
use in_a_call::*;

pub static EVENTS: Events = Events { size: size_of::<Events>() as u32, on };

unsafe extern "C" fn on(
    _: *mut Mod,
    kind: u32,
    phase: u32,
    priority: i32,
    callback: EventCallback,
    user: *mut c_void,
) -> i32 {
    let known = fod_plugin::events::ALL.iter().any(|(k, _): &(EventKind, usize)| *k as u32 == kind);
    if !known || phase > 1 {
        return 0;
    }
    let listener = Listener { priority, callback, user: User::new(user) };
    asked(|a| a.events.push((kind, phase, listener))).is_some().into()
}

pub static CONSOLE: Console = Console {
    size: size_of::<Console>() as u32,
    run,
    add: add_command,
    print,
    get_number: variable_number,
    get_text: variable_text,
    set: set_variable,
    hold,
};

unsafe extern "C" fn run(text: *const c_char) {
    // SAFETY: a text, by the ABI.
    fod_runtime::game::command(unsafe { given(text) });
}

unsafe extern "C" fn add_command(
    _: *mut Mod,
    name: *const c_char,
    callback: CommandCallback,
    user: *mut c_void,
) -> i32 {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    if name.is_empty() || name.contains([' ', ';', '"']) {
        return 0;
    }
    asked(|a| a.commands.push(Command { name, callback, user: User::new(user) })).is_some().into()
}

/// Tells the game's console of the mods' commands. Once, when it runs.
pub fn add_commands() {
    for c in live().iter().flat_map(|l| &l.commands) {
        calls::with(|f| {
            let name = f.text(&c.name);
            let does = machine::own_function("a mod's command", |_| {
                commanded();
                0
            });
            f.call(program::Cmd_AddCommand, &[name.into(), does.into()]);
        });
    }
}

/// Does what the console was told, if it is a mod's.
fn commanded() {
    let (name, line) = crate::sources::command();
    let line = std::ffi::CString::new(line).unwrap_or_default();
    for c in live().iter().flat_map(|l| &l.commands).filter(|c| c.name.eq_ignore_ascii_case(&name)) {
        // SAFETY: the plugin's callback, on the game's main thread.
        unsafe { (c.callback)(line.as_ptr(), c.user.get()) };
    }
}

unsafe extern "C" fn print(text: *const c_char) {
    // SAFETY: a text, by the ABI.
    let text = unsafe { given(text) };
    calls::with(|f| {
        let (how, text) = (f.text("%s"), f.text(&text));
        f.call(program::Com_Printf, &[how.into(), text.into()])
    });
}

/// Where the console keeps a variable.
fn variable(name: *const c_char) -> Option<u32> {
    // SAFETY: a text, by the ABI.
    let name = unsafe { given(name) };
    let at = calls::with(|f| {
        let name = f.text(&name);
        f.call(program::Cvar_FindVar, &[name.into()]) as u32
    });
    at.filter(|&at| at != 0)
}

unsafe extern "C" fn variable_number(name: *const c_char, out: *mut f64) -> i32 {
    const VALUE: u32 = 0x1C;
    // SAFETY: a place for a number, by the ABI.
    unsafe { give(out, variable(name).map(|v| read::<f32>(v + VALUE).into())) }
}

unsafe extern "C" fn variable_text(name: *const c_char, out: *mut c_char, size: u32) -> u32 {
    const TEXT: u32 = 0x4;
    let text = variable(name).map(|v| guest::text(read(v + TEXT))).unwrap_or_default();
    // SAFETY: room for `size` bytes, by the ABI.
    unsafe { give_text(text.as_bytes(), out, size) }
}

unsafe extern "C" fn set_variable(name: *const c_char, value: *const c_char) -> i32 {
    // SAFETY: texts, by the ABI.
    let (name, value) = unsafe { (given(name), given(value)) };
    let done = calls::with(|f| {
        let (name, value) = (f.text(&name), f.text(&value));
        f.call(program::Cvar_Set, &[name.into(), value.into()])
    });
    done.is_some().into()
}

unsafe extern "C" fn hold(button: u32, down: i32) {
    crate::sources::held::hold(button, down != 0);
}

pub static FILES: Files = Files { size: size_of::<Files>() as u32, read: read_file, replace };

/// A path as the game and its archives know it.
fn plain(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches('/').to_ascii_lowercase()
}

unsafe extern "C" fn read_file(path: *const c_char, out: *mut u8, size: u32) -> i64 {
    // SAFETY: a text, by the ABI.
    let path = plain(&unsafe { given(path) });
    let size = if out.is_null() { 0 } else { size as usize };
    match file(&path, size) {
        None => -1,
        Some((data, length)) => {
            if size > 0 {
                // SAFETY: room for `size` bytes, by the ABI.
                unsafe { out.copy_from(data.as_ptr(), data.len().min(size)) };
            }
            length
        }
    }
}

/// The first `size` bytes of a file as the game finds it, and how long it is.
pub fn file(path: &str, size: usize) -> Option<(Vec<u8>, i64)> {
    if let Some(early) = early_file(path) {
        return early.map(|data| {
            let length = data.len() as i64;
            (data, length)
        });
    }
    // The game reads it in pieces, through room on its stack.
    const PIECE: u32 = 0x1000;
    calls::with(|f| {
        let (name, handle) = (f.text(path), f.room(4));
        let length = f.call(program::FS_FOpenFileByMode, &[name.into(), handle.into(), 0u32.into()]) as i32;
        let handle: u32 = read(handle);
        if handle == 0 {
            return None;
        }
        let (piece, mut data) = (f.room(PIECE), Vec::new());
        let whole = (length.max(0) as usize).min(size);
        while data.len() < whole {
            let want = (whole - data.len()).min(PIECE as usize) as u32;
            let got = f.call(program::FS_Read, &[piece.into(), want.into(), handle.into()]) as i32;
            if got <= 0 {
                break;
            }
            data.extend_from_slice(bytes(piece, (got as usize).min(PIECE as usize)));
        }
        f.call(program::FS_FCloseFile, &[handle.into()]);
        Some((data, length.max(0).into()))
    })
    .flatten()
}

unsafe extern "C" fn replace(_: *mut Mod, path: *const c_char, data: *const u8, length: u32) -> i32 {
    // SAFETY: a text and `length` bytes, by the ABI.
    let (path, data) = unsafe {
        let data = (!data.is_null()).then(|| std::slice::from_raw_parts(data, length as usize).to_vec());
        (plain(&given(path)), data)
    };
    if path.is_empty() || path.split('/').any(|p| p == "..") {
        return 0;
    }
    asked(|a| a.files.insert(path, data)).is_some().into()
}

/// Puts a text into the game's memory for one call. Gives what the function does.
pub fn ask_name(function: u32, name: &str) -> u32 {
    ask(function, &[crate::shape::scratch::text(name).into()]) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(plain("\\Maps\\MP/x.GSC"), "maps/mp/x.gsc");
    }

    #[test]
    fn without_a_game_nothing_is_there() {
        let mut out = 5.0;
        // SAFETY: as the ABI has it.
        unsafe {
            assert_eq!(get::<u32>(0x1234), 0);
            assert_eq!(room(16), 0);
            assert_eq!(variable_number(c"g_speed".as_ptr(), &mut out), 0);
            assert_eq!(call(0x2A3_85E0, std::ptr::null(), 0, std::ptr::null_mut()), 0);
            assert_eq!(read_file(c"a.txt".as_ptr(), std::ptr::null_mut(), 0), -1);
        }
        assert_eq!(out, 5.0);
    }

    #[test]
    fn offers() {
        let table = [1u8];
        // SAFETY: as the ABI has it.
        unsafe {
            let me = std::ptr::null_mut();
            assert_eq!(offer(me, c"x".as_ptr(), 1, table.as_ptr().cast()), 1);
            assert_eq!(offer(me, c"x".as_ptr(), 1, table.as_ptr().cast()), 0, "once");
            assert_eq!(find(c"x".as_ptr(), 1), table.as_ptr().cast());
            assert!(find(c"x".as_ptr(), 2).is_null());
        }
    }
}
