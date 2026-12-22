//! The build: from the player's package and licence to a folder the game runs from.
//!
//! It can be killed at any moment. A file is written aside and renamed when whole, and recorded after that; the next run
//! keeps what is recorded.

use crate::report::{Failure, Format, Reporter, State, Step, replace};
use crate::{game, report, uo};
use fod_codegen::file::{self, Stored};
use fod_codegen::program::{self, Part, Program};
use fod_container::image::Image;
use fod_container::keys::{Key16, KeySet};
use fod_container::pkg::Pkg;
use fod_container::{Error, self_file};
use fod_ppu::analyze::{self, Analysis};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

const PIECE: usize = 1 << 20;
/// The multiplayer as native code, with its starting memory. Below `game/`.
pub const IMAGE: &str = "mp.fodimg";
/// Room beyond the files themselves.
const SPARE: u64 = 256 << 20;

/// The package's releases we know, by SHA-256.
const KNOWN: [(&str, &str); 2] = [
    ("a478a73904a9fcf3a5009d00235b72c9bec0108335cb2e0d649c712ffa51e532", "English"),
    ("3721dc01a901e0c6580ce4202990c6569d8f81683c212aeb4218470f4b1e176f", "Spanish"),
];
const KNOWN_ID: &str = "UP0002-NPUB30065_00-CALLOFDUTYCLSCEN";

pub struct Options {
    pub pkg: PathBuf,
    pub unlock: Option<PathBuf>,
    pub raps: Vec<PathBuf>,
    pub keys: PathBuf,
    /// The player's Call of Duty for the PC, to add its United Offensive too.
    pub uo: Option<PathBuf>,
    pub out: PathBuf,
    pub format: Format,
}

/// What a finished or half-finished build has, kept in `manifest.json`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub v: u32,
    /// SHA-256 of the package.
    pub package: String,
    /// The game's files, below `game/`.
    pub files: BTreeMap<String, FileRecord>,
    /// United Offensive, where the player added it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uo: Option<uo::Record>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FileRecord {
    pub size: u64,
    pub sha256: String,
}

pub(crate) struct Folders {
    pub game: PathBuf,
    pub work: PathBuf,
    manifest: PathBuf,
}

fn folders(out: &Path) -> Folders {
    Folders { game: out.join("game"), work: out.join(".fod-build"), manifest: out.join("manifest.json") }
}

pub(crate) fn io(path: &Path) -> impl Fn(std::io::Error) -> Failure + '_ {
    move |e| Failure::io(path, &e)
}

/// Runs the whole build and reports it. Returns the exit code.
pub fn run(options: &Options, stdout: Box<dyn Write + Send>) -> u8 {
    let more: &[Step] = if options.uo.is_some() { &report::UO } else { &[] };
    guarded(&options.out, options.format, &[&report::GAME, more].concat(), stdout, |f, r| {
        // Told at once, not after the long steps.
        let archives = options.uo.as_deref().map(uo::find).transpose()?;
        steps(options, f, r)?;
        archives.map_or(Ok(()), |a| uo::steps(&a, f, r))
    })
}

/// Does `work` with the folder to itself, and reports it. Returns the exit code.
pub(crate) fn guarded(
    out: &Path,
    format: Format,
    plan: &[Step],
    stdout: Box<dyn Write + Send>,
    work: impl FnOnce(&Folders, &Reporter) -> Result<(), Failure>,
) -> u8 {
    let started = Instant::now();
    let f = folders(out);
    let lock = match std::fs::create_dir_all(&f.work).map_err(io(&f.work)).and_then(|()| take_lock(&f.work)) {
        Ok(lock) => lock,
        Err(e) => {
            eprintln!("error: {}", e.text);
            return e.exit;
        }
    };
    let reporter = Reporter::start(format, plan, f.work.join("state.json"), stdout);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&f, &reporter)));
    let result = result.unwrap_or_else(|p| {
        let what = p.downcast_ref::<String>().cloned().or(p.downcast_ref::<&str>().map(|s| s.to_string()));
        Err(Failure::internal("panic", what.unwrap_or_else(|| "unknown".into())))
    });
    let result = result.map_err(|mut e| {
        if e.exit == 20 {
            let path = f.work.join("report.txt");
            let text = format!("fod-exporter {}\n{}\n{}\n", env!("CARGO_PKG_VERSION"), e.code, e.text);
            if replace(&path, text.as_bytes()).is_ok() {
                e.text = format!("{} (report: {})", e.text, path.display());
            }
        }
        e
    });
    let exit = result.as_ref().map_or_else(|e| e.exit, |()| 0);
    reporter.finish(result.as_ref().map(|_| ()), started.elapsed().as_secs(), out);
    drop(lock);
    exit
}

/// Held while a build runs. The system lets go of it when the process ends, however it ends.
fn take_lock(work: &Path) -> Result<File, Failure> {
    let path = work.join("lock");
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path).map_err(io(&path))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(Failure {
            exit: 12,
            code: "busy",
            input: None,
            text: "another setup is already running in this folder".into(),
        }),
        Err(TryLockError::Error(e)) => Err(Failure::io(&path, &e)),
    }
}

fn steps(o: &Options, f: &Folders, r: &Reporter) -> Result<(), Failure> {
    let mut input = verify(o, f, r)?;
    unpack(&mut input, f, r)?;
    r.step("decrypt");
    let images =
        game::load_program(&mut input.pkg, &input.keys, &input.licences).map_err(|e| from_package(&o.pkg, e))?;
    r.step("analyze");
    let analyses = analyze(&images, r)?;
    r.step("compile");
    let program = compile(&images, &analyses, r)?;
    r.step("install");
    install(&input.hash, program, images, &analyses, f)?;
    Ok(())
}

struct Input {
    pkg: Pkg<BufReader<File>>,
    hash: String,
    keys: KeySet,
    licences: Vec<Key16>,
}

fn from_package(path: &Path, e: Error) -> Failure {
    match e {
        Error::Io(e) => Failure::io(path, &e),
        Error::MissingKey(_) => Failure::input("keys", "missing-key", e.to_string()),
        Error::Licence(_) => Failure::input("rap", "wrong-licence", e.to_string()),
        _ => Failure::input("game", "damaged-package", e.to_string()),
    }
}

/// Reads one of the player's small files.
fn small(path: &Path, input: &'static str) -> Result<Vec<u8>, Failure> {
    let wrong = |text: String| Failure::input(input, "unreadable", format!("{}: {text}", path.display()));
    let file = File::open(path).map_err(|e| wrong(e.to_string()))?;
    let mut b = Vec::new();
    file.take(1 << 20).read_to_end(&mut b).map_err(|e| wrong(e.to_string()))?;
    Ok(b)
}

fn verify(o: &Options, f: &Folders, r: &Reporter) -> Result<Input, Failure> {
    r.step("verify");
    let text = String::from_utf8(small(&o.keys, "keys")?)
        .map_err(|_| Failure::input("keys", "wrong-keys", "the key file is not a text file"))?;
    let keys = KeySet::parse(&text).map_err(|e| Failure::input("keys", "wrong-keys", e.to_string()))?;
    if let [first, rest @ ..] = keys.problems().as_slice() {
        let more = if rest.is_empty() { String::new() } else { format!(" (and {} more)", rest.len()) };
        return Err(Failure::input("keys", "missing-key", format!("the key file is not complete: {first}{more}")));
    }
    let mut licences = Vec::new();
    for path in &o.raps {
        let rap = small(path, "rap")?;
        let klicensee = fod_container::rap::klicensee(&keys, &rap)
            .map_err(|e| Failure::input("rap", "wrong-licence", format!("{}: {e}", path.display())))?;
        licences.push(klicensee);
    }

    let unreadable = |e: std::io::Error| Failure::input("game", "unreadable", format!("{}: {e}", o.pkg.display()));
    let file = File::open(&o.pkg).map_err(unreadable)?;
    let mut pkg = Pkg::open(BufReader::new(file), &keys).map_err(|e| from_package(&o.pkg, e))?;
    let (id, title) = game::identify(&mut pkg).map_err(|e| from_package(&o.pkg, e))?;
    if id != game::TITLE_ID {
        let text = format!("this package is {title} ({id}), not {} ({})", game::TITLE, game::TITLE_ID);
        return Err(Failure::input("game", "wrong-game", text));
    }
    if let Some(path) = game::missing(&pkg).first() {
        let text = format!("the package has no {path}: it is not the whole game");
        return Err(Failure::input("game", "incomplete-package", text));
    }
    // The licence before the long steps, so a wrong one is told at once.
    let main = pkg.find(game::MULTIPLAYER.main).cloned();
    if let Some(main) = main {
        let sealed = pkg.read_file(&main).map_err(|e| from_package(&o.pkg, e))?;
        self_file::decrypt(&sealed, &keys, &licences).map_err(|e| from_package(&o.pkg, e))?;
    }
    if let Some(path) = &o.unlock {
        check_unlock(path, &keys, &licences, r)?;
    }

    let mut hasher = Sha256::new();
    let mut whole = File::open(&o.pkg).map_err(unreadable)?;
    let size = whole.metadata().map_err(unreadable)?.len();
    let (mut piece, mut done) = (vec![0; PIECE], 0);
    loop {
        let n = whole.read(&mut piece).map_err(io(&o.pkg))?;
        if n == 0 {
            break;
        }
        hasher.update(&piece[..n]);
        done += n as u64;
        r.progress(done, size, "bytes");
    }
    let hash = hex(&hasher.finalize());
    if !KNOWN.iter().any(|k| k.0 == hash) {
        if pkg.content_id == KNOWN_ID && size == 986_666_880 {
            return Err(Failure::input("game", "damaged-package", "the package is damaged: its contents were changed"));
        }
        r.warning("unknown-package", "this release of the game was never tested; it may not work");
    }

    let old = read_manifest(f);
    let kept = |path: &str| old.as_ref().is_some_and(|m| m.package == hash && m.files.contains_key(path));
    let need: u64 = pkg
        .entries
        .iter()
        .filter(|e| !e.folder && game::is_data(&e.path) && !kept(&e.path))
        .map(|e| e.size)
        .sum::<u64>()
        + SPARE;
    has_room(f, need)?;
    Ok(Input { pkg, hash, keys, licences })
}

pub(crate) fn has_room(f: &Folders, need: u64) -> Result<(), Failure> {
    let free = fs4::available_space(&f.work).map_err(io(&f.work))?;
    if free < need {
        let text = format!("not enough space on the disk: {} MB more is needed", (need - free).div_ceil(1 << 20));
        return Err(Failure { exit: 11, code: "disk-full", input: None, text });
    }
    Ok(())
}

/// The package that unlocks the full game: optional, and only checked.
fn check_unlock(path: &Path, keys: &KeySet, licences: &[Key16], r: &Reporter) -> Result<(), Failure> {
    let wrong = |e: String| Failure::input("unlock", "wrong-unlock", format!("{}: {e}", path.display()));
    let file = File::open(path).map_err(|e| wrong(e.to_string()))?;
    let edat = Pkg::open(BufReader::new(file), keys)
        .and_then(|mut p| game::unlock(&mut p))
        .map_err(|e| wrong(e.to_string()))?;
    if !edat.content_id.contains(game::TITLE_ID) {
        return Err(wrong(format!("this unlocks another title ({})", edat.content_id)));
    }
    if !licences.iter().any(|k| edat.opens(k)) {
        r.warning("unlock-licence", &format!("no licence file given is the one for {}", edat.content_id));
    }
    Ok(())
}

pub(crate) fn read_manifest(f: &Folders) -> Option<Manifest> {
    serde_json::from_slice(&std::fs::read(&f.manifest).ok()?).ok().filter(|m: &Manifest| m.v == 1)
}

fn unpack(input: &mut Input, f: &Folders, r: &Reporter) -> Result<(), Failure> {
    r.step("unpack");
    let old = read_manifest(f).filter(|m| m.package == input.hash).unwrap_or_default();
    let mut manifest = Manifest { v: 1, package: input.hash.clone(), files: BTreeMap::new(), uo: old.uo };
    let entries: Vec<_> = input.pkg.entries.iter().filter(|e| !e.folder && game::is_data(&e.path)).cloned().collect();
    // Keep what is recorded and still has its size; `verify` is there to read the files again in full.
    for e in &entries {
        let there = std::fs::metadata(f.game.join(&e.path)).is_ok_and(|m| m.is_file() && m.len() == e.size);
        if let Some(record) = old.files.get(&e.path).filter(|_| there) {
            manifest.files.insert(e.path.clone(), record.clone());
        }
    }
    let total: u64 = entries.iter().map(|e| e.size).sum();
    let mut done: u64 = manifest.files.values().map(|r| r.size).sum();
    r.progress(done, total, "bytes");
    for e in &entries {
        if manifest.files.contains_key(&e.path) {
            continue;
        }
        let target = f.game.join(&e.path);
        if let Some(folder) = target.parent() {
            std::fs::create_dir_all(folder).map_err(io(folder))?;
        }
        let part = f.work.join("unpack.part");
        let mut out = File::create(&part).map_err(io(&part))?;
        let mut hasher = Sha256::new();
        input
            .pkg
            .stream_file(e, PIECE, |b| {
                hasher.update(b);
                out.write_all(b).map_err(Stop::Write)?;
                done += b.len() as u64;
                r.progress(done, total, "bytes");
                Ok(())
            })
            .map_err(|s| match s {
                Stop::Write(e) => Failure::io(&part, &e),
                Stop::Read(e) => from_package(Path::new("the package"), e),
            })?;
        // On the disk before it counts: a power cut must not leave a recorded file empty.
        out.sync_all().map_err(io(&part))?;
        drop(out);
        std::fs::rename(&part, &target).map_err(io(&target))?;
        manifest.files.insert(e.path.clone(), FileRecord { size: e.size, sha256: hex(&hasher.finalize()) });
        save_manifest(f, &manifest)?;
    }
    save_manifest(f, &manifest)
}

pub(crate) fn save_manifest(f: &Folders, m: &Manifest) -> Result<(), Failure> {
    let text = serde_json::to_vec_pretty(m).map_err(|e| Failure::internal("manifest", e.to_string()))?;
    replace(&f.manifest, &text).map_err(io(&f.manifest))
}

enum Stop {
    Read(Error),
    Write(std::io::Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Self {
        Self::Read(e)
    }
}

fn analyze(images: &[Image], r: &Reporter) -> Result<Vec<Analysis>, Failure> {
    let mut out = Vec::new();
    for (i, image) in images.iter().enumerate() {
        let a = analyze::analyze(image);
        if let Some(p) = a.problems.first() {
            let text = format!("{} has code we do not understand: {} at {:#x}", image.name, p.what, p.at);
            return Err(Failure::internal("unknown-code", text));
        }
        r.progress(i as u64 + 1, images.len() as u64, "programs");
        out.push(a);
    }
    Ok(out)
}

fn compile(images: &[Image], analyses: &[Analysis], r: &Reporter) -> Result<Program, Failure> {
    let parts: Vec<_> = images.iter().zip(analyses).map(|(image, analysis)| Part { image, analysis }).collect();
    let progress = |done, total| r.progress(done, total, "functions");
    program::compile(&parts, &program::Options::default(), &progress)
        .map_err(|e| Failure::internal("compile", e.to_string()))
}

/// Writes the game's image. It is recorded last, so a manifest that has it belongs to a build that is whole.
fn install(
    source: &str,
    program: Program,
    mut images: Vec<Image>,
    analyses: &[Analysis],
    f: &Folders,
) -> Result<(), Failure> {
    let mut manifest = read_manifest(f).ok_or_else(|| Failure::internal("manifest", "the list of files is gone"))?;
    images.iter_mut().zip(analyses).for_each(|(i, a)| file::without_code(i, a));
    let mut bytes = Vec::new();
    file::write(&mut bytes, &Stored { program, images, source: source.into() })
        .map_err(|e| Failure::internal("image", e.to_string()))?;
    let (part, target) = (f.work.join("image.part"), f.game.join(IMAGE));
    let mut out = File::create(&part).map_err(io(&part))?;
    out.write_all(&bytes).and_then(|()| out.sync_all()).map_err(io(&part))?;
    drop(out);
    std::fs::rename(&part, &target).map_err(io(&target))?;
    let record = FileRecord { size: bytes.len() as u64, sha256: hex(&Sha256::digest(&bytes)) };
    manifest.files.insert(IMAGE.into(), record);
    save_manifest(f, &manifest)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What a build in `out` is doing, asked from outside.
pub fn status(out: &Path) -> State {
    let f = folders(out);
    let none = State {
        v: 1,
        state: "none".into(),
        step: String::new(),
        index: 0,
        of: 0,
        done: 0,
        total: 0,
        unit: String::new(),
        overall: 0.0,
        text: "No setup was started here".into(),
        code: None,
    };
    let Some(mut s) =
        std::fs::read(f.work.join("state.json")).ok().and_then(|b| serde_json::from_slice::<State>(&b).ok())
    else {
        return none;
    };
    if s.state == "running" {
        // A lock we can take means nobody holds it: the build was ended from outside.
        let held = OpenOptions::new()
            .write(true)
            .open(f.work.join("lock"))
            .is_ok_and(|l| matches!(l.try_lock_shared(), Err(TryLockError::WouldBlock)));
        if !held {
            s.state = "stopped".into();
        }
    }
    s
}

/// Reads every file of a build again. Gives the ones that are missing or changed.
pub fn check(out: &Path) -> Result<Vec<String>, Failure> {
    let f = folders(out);
    let Some(manifest) = read_manifest(&f) else {
        return Err(Failure {
            exit: 12,
            code: "no-build",
            input: None,
            text: "there is no build in this folder".into(),
        });
    };
    let mut wrong = Vec::new();
    let uo = manifest.uo.iter().map(|u| (uo::ARCHIVE.to_string(), &u.file));
    for (path, record) in manifest.files.iter().map(|(p, r)| (p.clone(), r)).chain(uo) {
        let hash = File::open(f.game.join(&path)).and_then(|mut file| {
            let mut h = Sha256::new();
            std::io::copy(&mut file, &mut h)?;
            Ok(hex(&h.finalize()))
        });
        if hash.ok().as_ref() != Some(&record.sha256) {
            wrong.push(path);
        }
    }
    Ok(wrong)
}

/// Removes the work folder, which a finished build does not need.
pub fn clean(out: &Path) -> Result<(), Failure> {
    let f = folders(out);
    if !f.work.is_dir() {
        return Ok(());
    }
    drop(take_lock(&f.work)?);
    std::fs::remove_dir_all(&f.work).map_err(io(&f.work))
}
