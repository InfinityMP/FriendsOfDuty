//! The mods that are in use and what their plugins asked for. They can ask only while they are loaded; when the game runs
//! none of this changes any more.

use crate::archives::Archives;
use fod_net::provider::Provider;
use fod_plugin::abi::{CommandCallback, EventCallback, EventKind, Head, MessageCallback, Mod, Phase, ScriptCallback};
use fod_runtime::calls;
use fod_runtime::hooks::Request;
use serde_json::Value;
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A mod in use. What a plugin holds as its `Mod` is a pointer to this.
pub struct Loaded {
    pub id: String,
    pub folder: PathBuf,
    /// Where it may write.
    pub data: PathBuf,
    pub options: BTreeMap<String, Value>,
    /// Why it cannot be used, if it said so.
    pub fault: Mutex<Option<String>>,
}

static MODS: Mutex<Vec<&'static Loaded>> = Mutex::new(Vec::new());

/// Keeps it for good.
pub fn keep(m: Loaded) -> &'static Loaded {
    let m = Box::leak(Box::new(m));
    lock(&MODS).push(m);
    m
}

pub fn forget(m: &'static Loaded) {
    lock(&MODS).retain(|o| !std::ptr::eq(*o, m));
}

/// Whose pointer this is.
pub fn who(me: *mut Mod) -> Option<&'static Loaded> {
    lock(&MODS).iter().find(|m| std::ptr::eq(**m, me.cast_const().cast())).copied()
}

pub fn in_use(id: &str) -> bool {
    lock(&MODS).iter().any(|m| m.id == id)
}

/// What a plugin wants back with a callback.
#[derive(Clone, Copy)]
pub struct User(*mut c_void);

// SAFETY: it is only ever handed back, on the game's main thread, as the ABI says.
unsafe impl Send for User {}
// SAFETY: as above.
unsafe impl Sync for User {}

impl User {
    pub fn new(user: *mut c_void) -> Self {
        Self(user)
    }
    pub fn get(self) -> *mut c_void {
        self.0
    }
}

pub struct Listener {
    pub priority: i32,
    pub callback: EventCallback,
    pub user: User,
}

/// A function for the scripts.
pub struct Function {
    pub name: String,
    /// It is called on an entity.
    pub method: bool,
    pub callback: ScriptCallback,
    pub user: User,
    /// How the game sees it, once it asked for it.
    pub seen: OnceLock<u32>,
}

pub struct Command {
    pub name: String,
    pub callback: CommandCallback,
    pub user: User,
}

/// Somebody who listens for words from the other side.
pub struct Ear {
    pub id: String,
    pub callback: MessageCallback,
    pub user: User,
}

#[derive(Default)]
pub struct Asked {
    pub events: Vec<(u32, u32, Listener)>,
    pub hooks: Vec<Request>,
    pub functions: Vec<Function>,
    pub commands: Vec<Command>,
    pub menus: Vec<String>,
    /// By path in small letters. `None` takes back what an earlier one said.
    pub files: BTreeMap<String, Option<Vec<u8>>>,
    pub ears: Vec<Ear>,
    /// Another network for the rooms, and which mod brings it.
    pub provider: Option<(String, Arc<dyn Provider>)>,
    /// The name others see for the player.
    pub name: Option<String>,
}

impl Asked {
    fn add(&mut self, mut o: Self) {
        self.events.append(&mut o.events);
        self.hooks.append(&mut o.hooks);
        self.functions.append(&mut o.functions);
        self.commands.append(&mut o.commands);
        self.menus.append(&mut o.menus);
        self.files.append(&mut o.files);
        self.ears.append(&mut o.ears);
        self.provider = self.provider.take().or(o.provider);
        self.name = o.name.or(self.name.take());
    }
}

/// The plugin that is loaded now brings another network for the rooms. False if one did already.
pub fn provide(id: &str, provider: Arc<dyn Provider>) -> bool {
    let mut l = lock(&LOADING);
    let Some(l) = l.as_mut().filter(|l| l.done.provider.is_none() && l.now.provider.is_none()) else { return false };
    l.now.provider = Some((id.into(), provider));
    true
}

/// While the plugins are loaded, one after the other.
pub struct Loading {
    pub archives: Archives,
    pub done: Asked,
    /// What the one that is loaded now asked for so far. If it fails, nothing of it stays.
    now: Asked,
}

static LOADING: Mutex<Option<Loading>> = Mutex::new(None);

pub fn begin(archives: Archives) {
    *lock(&LOADING) = Some(Loading { archives, done: Asked::default(), now: Asked::default() });
}

/// The plugin that was loaded last is to be used, or not.
pub fn settle(good: bool) {
    if let Some(l) = lock(&LOADING).as_mut() {
        let now = std::mem::take(&mut l.now);
        if good {
            l.done.add(now);
        }
    }
}

pub fn end() -> Option<Loading> {
    lock(&LOADING).take()
}

/// Adds to what the plugin asks for. `None` when no plugin is being loaded.
pub fn asked<T>(work: impl FnOnce(&mut Asked) -> T) -> Option<T> {
    lock(&LOADING).as_mut().map(|l| work(&mut l.now))
}

/// A file as the game will find it. `None` when no plugin is being loaded.
pub fn early_file(path: &str) -> Option<Option<Vec<u8>>> {
    let mut l = lock(&LOADING);
    let l = l.as_mut()?;
    let path = path.to_ascii_lowercase();
    let said = l.now.files.get(&path).or_else(|| l.done.files.get(&path));
    Some(match said {
        Some(Some(data)) => Some(data.clone()),
        _ => l.archives.read(&path),
    })
}

/// Everything, once the game runs.
pub struct Live {
    /// By kind and phase.
    events: Vec<[Vec<Listener>; 2]>,
    pub functions: Vec<Function>,
    pub commands: Vec<Command>,
    pub menus: Vec<String>,
    pub ears: Vec<Ear>,
}

/// One more than the highest number of an `EventKind`.
const KINDS: u32 = EventKind::FileRead as u32 + 1;

static LIVE: OnceLock<Live> = OnceLock::new();

pub fn live() -> Option<&'static Live> {
    LIVE.get()
}

pub fn set_live(asked: Asked) -> &'static Live {
    let mut events: Vec<[Vec<Listener>; 2]> = (0..KINDS).map(|_| [Vec::new(), Vec::new()]).collect();
    for (kind, phase, listener) in asked.events {
        events[kind as usize][phase as usize].push(listener);
    }
    // Those that are equal keep the order they came in.
    events.iter_mut().flatten().for_each(|l| l.sort_by_key(|l| std::cmp::Reverse(l.priority)));
    let (functions, commands, menus, ears) = (asked.functions, asked.commands, asked.menus, asked.ears);
    LIVE.get_or_init(|| Live { events, functions, commands, menus, ears })
}

impl Live {
    fn listeners(&self, kind: EventKind, phase: Phase) -> &[Listener] {
        &self.events[kind as usize][phase as usize]
    }

    pub fn wants(&self, kind: EventKind) -> bool {
        !self.events[kind as usize].iter().all(Vec::is_empty)
    }
}

/// What a plugin is told.
///
/// # Safety
/// It is one of the ABI's structures that begin with a `Head`.
pub unsafe trait Event {}

macro_rules! events {
    ($($name:ident)*) => {$(
        // SAFETY: its first field is `head`.
        unsafe impl Event for fod_plugin::abi::$name {}
        const _: () = assert!(std::mem::offset_of!(fod_plugin::abi::$name, head) == 0);
    )*};
}
events! {
    ServerFrame MapStart MapEnd PlayerNote PlayerSpawn Damage PlayerThink Chat PlayerCommand Move MoveSpeed Jump Animation
    Fire Bullet Melee Launch Explosion Notify Frame View ViewWeapon HudPart EntityEvent Message ServerCommand Sound Menu
    Key FileRead
}

/// Tells everybody who listens. False if one of them keeps it from happening.
pub fn tell<E: Event>(kind: EventKind, phase: Phase, event: &mut E) -> bool {
    let Some(live) = live().filter(|_| calls::is_main()) else { return true };
    let head = std::ptr::from_mut(event).cast::<Head>();
    for l in live.listeners(kind, phase) {
        // SAFETY: an `Event` begins with its head; the plugin's callback gets the structure of the kind it asked for.
        unsafe {
            head.write(Head { size: size_of::<E>() as u32, kind: kind as u32, phase: phase as u32, cancel: 0 });
            (l.callback)(head, l.user.get());
            if phase == Phase::Before && (*head).cancel != 0 {
                return false;
            }
        }
    }
    true
}

/// A text a plugin gave. Empty for none.
///
/// # Safety
/// `at` is null or a text.
pub unsafe fn given(at: *const c_char) -> String {
    if at.is_null() {
        return String::new();
    }
    // SAFETY: the caller's promise.
    unsafe { CStr::from_ptr(at) }.to_string_lossy().into_owned()
}

/// Gives a plugin a text, cut to what fits. The answer is how long all of it is.
///
/// # Safety
/// `out` is null or has room for `size` bytes.
pub unsafe fn give_text(text: &[u8], out: *mut c_char, size: u32) -> u32 {
    if !out.is_null() && size > 0 {
        let n = text.len().min(size as usize - 1);
        // SAFETY: the caller's promise.
        unsafe {
            out.cast::<u8>().copy_from(text.as_ptr(), n);
            out.add(n).write(0);
        }
    }
    text.len() as u32
}

/// # Safety
/// `out` is null or a place for a `T`.
pub unsafe fn give<T>(out: *mut T, value: Option<T>) -> i32 {
    let Some(value) = value.filter(|_| !out.is_null()) else { return 0 };
    // SAFETY: the caller's promise.
    unsafe { out.write(value) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_cut_to_fit() {
        let mut out = [1u8; 4];
        // SAFETY: four bytes.
        let whole = unsafe { give_text(b"abcdef", out.as_mut_ptr().cast(), 4) };
        assert_eq!((whole, &out), (6, b"abc\0"));
        // SAFETY: nowhere to write.
        assert_eq!(unsafe { give_text(b"abc", std::ptr::null_mut(), 0) }, 3);
    }

    #[test]
    fn nothing_stays_of_a_plugin_that_failed() {
        begin(Archives::default());
        asked(|a| a.menus.push("good".into()));
        asked(|a| a.files.insert("a/b.txt".into(), Some(b"1".to_vec())));
        settle(true);
        asked(|a| a.menus.push("bad".into()));
        asked(|a| a.files.insert("a/b.txt".into(), Some(b"2".to_vec())));
        assert_eq!(early_file("A/B.txt"), Some(Some(b"2".to_vec())), "its own word counts while it is loaded");
        settle(false);
        assert_eq!(early_file("a/b.txt"), Some(Some(b"1".to_vec())));
        assert_eq!(early_file("a/c.txt"), Some(None));
        let all = end().unwrap().done;
        assert_eq!(all.menus, ["good"]);
        assert!(asked(|_| ()).is_none() && early_file("a/b.txt").is_none());
    }
}
