//! Finds the player's mods and puts them into the game before it starts.

use crate::archives::{self, Archives};
use crate::choices::Choices;
use crate::manifest::{Mod, all_in};
use crate::state::{self, Live, Loaded, lock};
use crate::{pack, sources, tables};
use fod_plugin::abi::Load;
use fod_runtime::machine::{More, Pack};
use fod_runtime::report::log;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The folder of mods, beside the game's program and in the folder of its data.
pub const FOLDER: &str = "mods";
/// What the player calls the game without a mode.
pub const CLASSIC: &str = "classic";

pub struct Wanted<'a> {
    /// The folder the exporter made.
    pub data: &'a Path,
    /// Where the player's own things are.
    pub user: &'a Path,
    /// Where the program is.
    pub beside: &'a Path,
    /// Folders of single mods, which are used whatever the player chose.
    pub named: &'a [PathBuf],
    /// The mode, instead of the player's choice.
    pub mode: Option<&'a str>,
}

/// Every mod there is, each name once. Those that cannot be read are told in the log.
pub fn found(w: &Wanted) -> Vec<Mod> {
    let named = w.named.iter().map(|f| Mod::read(f));
    let folders = [w.beside.join(FOLDER), w.data.join(FOLDER)];
    let mut out: Vec<Mod> = Vec::new();
    for m in named.chain(folders.iter().flat_map(|f| all_in(f))) {
        match m {
            Err(e) => log(&format!("a mod cannot be used: {e}")),
            Ok(m) if out.iter().any(|o| o.manifest.id == m.manifest.id) => {}
            Ok(m) => out.push(m),
        }
    }
    out
}

/// Those that are to be used, the mode first.
fn chosen(w: &Wanted, all: Vec<Mod>, choices: &Choices) -> Result<Vec<Mod>, String> {
    let mode = w.mode.or(choices.mode.as_deref()).filter(|m| !m.is_empty() && *m != CLASSIC);
    let is_named = |m: &Mod| w.named.contains(&m.folder);
    let (modes, mods): (Vec<Mod>, Vec<Mod>) = all.into_iter().partition(|m| m.manifest.mode);
    let mut out = Vec::new();
    if let Some(id) = mode {
        let found = modes.into_iter().find(|m| m.manifest.id == id);
        out.push(found.ok_or_else(|| format!("there is no mode {id}"))?);
    } else if let Some(m) = modes.into_iter().find(is_named) {
        out.push(m);
    }
    out.extend(mods.into_iter().filter(|m| is_named(m) || choices.is_on(&m.manifest.id)));
    Ok(out)
}

/// The archives a mod brings, in the order in which they count.
fn packs(m: &Mod, w: &Wanted, first: u32) -> Result<Vec<Pack>, String> {
    let id = &m.manifest.id;
    let mut out = Vec::new();
    for need in &m.manifest.needs {
        // `uo` is the only one a manifest may name.
        let path = w.data.join("game").join(need).join("pakuo.pk3");
        if !path.is_file() {
            return Err("it needs United Offensive, which was not added yet".into());
        }
        out.push(Pack { name: "pakuo.pk3".into(), path });
    }
    // The game puts archives in order by name; those of the console's own come last, and these after them.
    let name = |n: usize| format!("zz{first}_{id}_{n}_ps3.pk3");
    for p in &m.manifest.packs {
        let path = m.folder.join(p);
        if !path.is_file() {
            return Err(format!("{} is missing", path.display()));
        }
        out.push(Pack { name: name(out.len()), path });
    }
    if let Some(files) = &m.manifest.files {
        let to = cache(w).join(format!("{id}.pk3"));
        pack::pack(&m.folder.join(files), &to).map_err(|e| format!("its files: {e}"))?;
        out.push(Pack { name: name(out.len()), path: to });
    }
    Ok(out)
}

fn cache(w: &Wanted) -> PathBuf {
    w.user.join("cache").join(FOLDER)
}

/// Loads a mod's plugin, and asks it what it wants.
fn plugin(m: &Mod, w: &Wanted, choices: &Choices) -> Result<(), String> {
    let id = &m.manifest.id;
    let options: BTreeMap<_, _> =
        m.manifest.options.iter().map(|o| (o.id.clone(), o.kind.fit(choices.option(id, &o.id)))).collect();
    let me = state::keep(Loaded {
        id: id.clone(),
        folder: std::path::absolute(&m.folder).unwrap_or_else(|_| m.folder.clone()),
        data: w.user.join(FOLDER).join(id),
        options,
        fault: Default::default(),
    });
    let result = match m.library(w.beside) {
        None => Ok(()),
        Some(library) => library.and_then(|l| start(&l, me)),
    };
    state::settle(result.is_ok());
    if result.is_err() {
        state::forget(me);
    }
    result
}

fn start(library: &Path, me: &'static Loaded) -> Result<(), String> {
    let wrong = |e: libloading::Error| format!("{}: {e}", library.display());
    // SAFETY: the player put this program there to be run. It stays for good, so nothing of it can be missed later.
    let opened = unsafe { libloading::Library::new(library) }.map_err(wrong)?;
    let opened = Box::leak(Box::new(opened));
    // SAFETY: the ABI says that a function of this name is this kind of function.
    let load = unsafe { opened.get::<Load>(b"fod_plugin_load\0") }.map_err(wrong)?;
    // SAFETY: the tables live for good, and so does `me`.
    let good = unsafe { load(tables::api(), std::ptr::from_ref(me).cast_mut().cast()) };
    if good != 0 {
        return Ok(());
    }
    Err(lock(&me.fault).take().unwrap_or_else(|| "it does not want to be used, and gives no reason".into()))
}

/// Loads everything the player chose. A mod that fails is left out and told of; without its mode the game does not start.
pub fn load(w: &Wanted) -> Result<More, String> {
    // With mods or without: the number keys' command is added then.
    fod_runtime::game::each_turn(Box::new(turn));
    let choices = Choices::read(w.user);
    let chosen = chosen(w, found(w), &choices)?;
    if chosen.is_empty() {
        return Ok(More::default());
    }
    let mut all = More::default();
    let mut good = Vec::new();
    for m in chosen {
        let first = if m.manifest.mode { 10 } else { 20 + good.len() as u32 };
        match packs(&m, w, first.min(89)) {
            Ok(p) => {
                all.packs.extend(p);
                good.push(m);
            }
            Err(e) if m.manifest.mode => return Err(format!("{}: {e}", m.manifest.name)),
            Err(e) => log(&format!("{} is left out: {e}", m.manifest.id)),
        }
    }
    state::begin(Archives::new(&main_folder(w.data), &all.packs));
    for m in &good {
        match plugin(m, w, &choices) {
            Ok(()) => log(&format!("{} {} is used", m.manifest.id, m.manifest.version)),
            Err(e) if m.manifest.mode => return Err(format!("{}: {e}", m.manifest.name)),
            Err(e) => log(&format!("{} is left out: {e}", m.manifest.id)),
        }
    }
    let mut asked = state::end().map(|l| l.done).unwrap_or_default();
    let files: Vec<_> = asked.files.iter().filter_map(|(p, d)| Some((p.as_str(), d.as_deref()?))).collect();
    if !files.is_empty() {
        let to = cache(w).join("replaced.pk3");
        archives::write(files.into_iter(), &to).map_err(|e| format!("{}: {e}", to.display()))?;
        all.packs.push(Pack { name: "zz99_fod_ps3.pk3".into(), path: to });
    }
    all.hooks = std::mem::take(&mut asked.hooks);
    if let Some((id, provider)) = asked.provider.take()
        && fod_runtime::rooms::provide(provider)
    {
        log(&format!("{id} carries the rooms"));
    }
    if let Some(name) = asked.name.take()
        && !fod_runtime::rooms::rename(&name)
    {
        log(&format!("\"{name}\" cannot be the player's name"));
    }
    let live = state::set_live(asked);
    all.hooks.extend(hooks(live));
    Ok(all)
}

/// Where the game's own archives are.
fn main_folder(data: &Path) -> PathBuf {
    data.join("game").join("USRDIR").join("main")
}

fn hooks(live: &Live) -> Vec<fod_runtime::hooks::Request> {
    let mut out = tables::hooks();
    out.extend(crate::gamestate::hooks());
    out.extend(sources::all(live));
    out
}

/// Once in every turn of the game's main thread.
fn turn() {
    static FIRST: std::sync::Once = std::sync::Once::new();
    FIRST.call_once(|| {
        tables::add_commands();
        crate::slots::add();
    });
    tables::run_later();
    sources::turn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn make(folder: &Path, id: &str, more: serde_json::Value) {
        let folder = folder.join(id);
        std::fs::create_dir_all(&folder).unwrap();
        let mut m = json!({"v": 1, "id": id, "name": id});
        m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        std::fs::write(folder.join("mod.json"), m.to_string()).unwrap();
    }

    fn names(m: &[Mod]) -> Vec<&str> {
        m.iter().map(|m| m.manifest.id.as_str()).collect()
    }

    #[test]
    fn who_is_used() {
        let folder = tempfile::tempdir().unwrap();
        let (data, beside, user) =
            (folder.path().join("data"), folder.path().join("beside"), folder.path().join("user"));
        make(&beside.join(FOLDER), "uo", json!({"mode": true}));
        make(&beside.join(FOLDER), "sprint", json!({}));
        make(&data.join(FOLDER), "extra", json!({}));
        make(&data.join(FOLDER), "sprint", json!({"version": "older"}));
        make(folder.path(), "mine", json!({}));
        let named = [folder.path().join("mine")];
        let use_with = |named: &[PathBuf], mode: Option<&str>, choices: serde_json::Value| {
            let w = Wanted { data: &data, user: &user, beside: &beside, named, mode };
            let choices: Choices = serde_json::from_value(choices).unwrap();
            chosen(&w, found(&w), &choices).map(|m| names(&m).join(" "))
        };
        assert_eq!(use_with(&[], None, json!({})).unwrap(), "", "nothing is used that nobody chose");
        let on = json!({"mode": "uo", "mods": {"extra": {"on": true}, "sprint": {"on": true}, "gone": {"on": true}}});
        assert_eq!(use_with(&[], None, on.clone()).unwrap(), "uo sprint extra");
        assert_eq!(use_with(&[], Some("classic"), on.clone()).unwrap(), "sprint extra");
        assert_eq!(use_with(&named, None, json!({})).unwrap(), "mine");
        assert_eq!(use_with(&[beside.join("mods/uo")], None, json!({})).unwrap(), "uo");
        assert_eq!(use_with(&[], Some("cod2"), on).unwrap_err(), "there is no mode cod2");
    }

    #[test]
    fn files_of_a_mod() {
        let folder = tempfile::tempdir().unwrap();
        let (data, user) = (folder.path().join("data"), folder.path().join("user"));
        make(&data.join(FOLDER), "skins", json!({"files": "files", "packs": ["a.pk3"]}));
        let own = data.join(FOLDER).join("skins");
        std::fs::create_dir_all(own.join("files/gfx")).unwrap();
        std::fs::write(own.join("files/gfx/x.tga"), "x").unwrap();
        let w = Wanted { data: &data, user: &user, beside: folder.path(), named: &[], mode: None };
        let m = found(&w).remove(0);
        assert!(packs(&m, &w, 20).unwrap_err().contains("a.pk3 is missing"));
        std::fs::write(own.join("a.pk3"), "").unwrap();
        let p = packs(&m, &w, 20).unwrap();
        assert_eq!(
            p.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["zz20_skins_0_ps3.pk3", "zz20_skins_1_ps3.pk3"]
        );
        assert!(p[1].path.is_file());
        make(&data.join(FOLDER), "uo", json!({"mode": true, "needs": ["uo"]}));
        let uo = found(&w).into_iter().find(|m| m.manifest.mode).unwrap();
        assert!(packs(&uo, &w, 10).unwrap_err().contains("United Offensive"));
    }
}
