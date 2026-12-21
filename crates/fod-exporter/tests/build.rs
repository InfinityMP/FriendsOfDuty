//! The exporter as a launcher sees it: the real program, started, watched and killed. The game here is made up and
//! sealed with made-up keys. The tests at the end use the player's own copy and run only when asked:
//! `cargo test -p fod-exporter -- --ignored`, with FOD_PKG, FOD_KEYS and FOD_RAP set.

use fod_container::testkit;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const BLR: u32 = 0x4E80_0020;

struct Game {
    folder: tempfile::TempDir,
}

impl Game {
    fn new() -> Self {
        Self::with(&[BLR], "NPUB30065", 300_000)
    }

    fn with(code: &[u32], id: &str, big: usize) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let keys = testkit::keys();
        let sfo = testkit::sfo(&[("TITLE", "Test Game"), ("TITLE_ID", id)]);
        let main = testkit::seal(&testkit::program(code), &keys, &[1; 16]);
        let modules =
            ["ui_mp", "cgame_mp", "game_mp"].map(|n| testkit::seal(&testkit::module(n, &[BLR]), &keys, &[1; 16]));
        let big: Vec<u8> = (0..big).map(|i| ((i * 31) >> 3) as u8).collect();
        let pkg = testkit::debug_pkg(&[
            ("PARAM.SFO", &sfo),
            ("USRDIR/", b""),
            ("USRDIR/EBOOT.BIN", b"not for us"),
            ("USRDIR/CoDmp_PS3.ppu.self", &main),
            ("USRDIR/ui_mp_ps3.sprx", &modules[0]),
            ("USRDIR/cgame_mp_ps3.sprx", &modules[1]),
            ("USRDIR/game_mp_ps3.sprx", &modules[2]),
            ("USRDIR/main/pak.pk3", &big),
            ("USRDIR/shaders.bin", b"shaders"),
        ]);
        let g = Self { folder };
        std::fs::write(g.path("game.pkg"), pkg).unwrap();
        std::fs::write(g.path("ps3.keys"), testkit::KEY_FILE).unwrap();
        std::fs::write(g.path("right.rap"), [1; 16]).unwrap();
        std::fs::write(g.path("wrong.rap"), [2; 16]).unwrap();
        g
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn build(&self, progress: &str, raps: &[&str]) -> Output {
        let mut c = exporter();
        c.arg("build").arg("--pkg").arg(self.path("game.pkg")).arg("--keys").arg(self.path("ps3.keys"));
        c.arg("--out").arg(self.path("out")).args(["--progress", progress]);
        for r in raps {
            c.arg("--rap").arg(self.path(r));
        }
        c.output().unwrap()
    }
}

fn exporter() -> Command {
    // FOD_EXPORTER: another copy of the program, for tests built on one system and run on another.
    let program = std::env::var("FOD_EXPORTER").unwrap_or(env!("CARGO_BIN_EXE_fod-exporter").into());
    let mut c = Command::new(program);
    c.env_remove("RECOMPLAUNCHER");
    c
}

fn json(o: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&o.stdout).lines().map(|l| serde_json::from_str(l).expect(l)).collect()
}

fn status(out: &Path) -> Value {
    let o = exporter().args(["status", "--json", "--out"]).arg(out).output().unwrap();
    serde_json::from_slice(&o.stdout).unwrap()
}

fn verifies(out: &Path) -> bool {
    exporter().arg("verify").arg("--out").arg(out).output().unwrap().status.success()
}

/// Every file below a folder, with its bytes.
fn contents(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let (mut out, mut todo) = (Vec::new(), vec![folder.to_path_buf()]);
    while let Some(f) = todo.pop() {
        for e in std::fs::read_dir(f).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push((p.strip_prefix(folder).unwrap().to_path_buf(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_whole_setup() {
    let g = Game::new();
    assert_eq!(status(&g.path("out"))["state"], "none");
    let o = g.build("json", &["wrong.rap", "right.rap"]);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    let lines = json(&o);
    assert_eq!(lines[0]["type"], "plan");
    assert_eq!(lines.last().unwrap()["type"], "done");
    let overall: Vec<f64> = lines.iter().filter_map(|l| l["overall"].as_f64()).collect();
    assert!(overall.is_sorted());

    let files: Vec<_> = contents(&g.path("out/game")).into_iter().map(|f| f.0).collect();
    let want = ["PARAM.SFO", "USRDIR/main/pak.pk3", "USRDIR/shaders.bin", "mp.fodimg"].map(PathBuf::from);
    assert_eq!(files, want);
    // No program of the console, sealed or not, is ever left in the result: only what was made from it.
    let image = fod_codegen::file::read(&std::fs::read(g.path("out/game/mp.fodimg")).unwrap()).unwrap();
    assert_eq!((image.images.len(), image.program.functions.len()), (4, 4));
    for i in &image.images {
        for &(at, _) in image.program.functions.iter().filter(|f| i.is_code(f.0)) {
            assert_eq!(i.u32(at).unwrap(), 0, "the console's code at {at:#x} in {}", i.name);
        }
    }
    assert_eq!(status(&g.path("out"))["state"], "done");
    assert!(verifies(&g.path("out")));

    // The same again gives the same, byte for byte.
    let first = (contents(&g.path("out/game")), std::fs::read(g.path("out/manifest.json")).unwrap());
    assert_eq!(g.build("json", &["right.rap"]).status.code(), Some(0));
    assert_eq!(first, (contents(&g.path("out/game")), std::fs::read(g.path("out/manifest.json")).unwrap()));

    // A changed file is noticed; a missing one is made again.
    std::fs::write(g.path("out/game/USRDIR/shaders.bin"), b"shaderz").unwrap();
    assert!(!verifies(&g.path("out")));
    std::fs::remove_file(g.path("out/game/USRDIR/shaders.bin")).unwrap();
    assert_eq!(g.build("json", &["right.rap"]).status.code(), Some(0));
    assert!(verifies(&g.path("out")));

    assert!(exporter().arg("clean").arg("--out").arg(g.path("out")).status().unwrap().success());
    assert!(!g.path("out/.fod-build").exists() && verifies(&g.path("out")));
}

#[test]
fn each_wrong_file_is_named() {
    let error = |o: &Output| {
        let last = json(o).last().unwrap().clone();
        assert_eq!(last["type"], "error");
        let field = |n: &str| last[n].as_str().unwrap_or("").to_string();
        (o.status.code().unwrap(), field("input"), field("code"))
    };
    let is = |input: &str, code: &str| (10, input.to_string(), code.to_string());

    let g = Game::new();
    assert_eq!(error(&g.build("json", &["wrong.rap"])), is("rap", "wrong-licence"));
    assert_eq!(error(&g.build("json", &["ps3.keys"])), is("rap", "wrong-licence"));
    assert_eq!(error(&g.build("json", &["none.rap"])), is("rap", "unreadable"));
    assert_eq!(status(&g.path("out"))["code"], "unreadable");

    let o = g.build("recomplauncher", &["wrong.rap"]);
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(text.lines().last().unwrap().starts_with("wrong-input rap "), "{text}");

    std::fs::write(g.path("ps3.keys"), testkit::KEY_FILE.replace("erk =", "irk =")).unwrap();
    assert_eq!(error(&g.build("json", &["right.rap"])), is("keys", "missing-key"));

    let g = Game::new();
    let b = std::fs::read(g.path("game.pkg")).unwrap();
    std::fs::write(g.path("game.pkg"), &b[..b.len() / 2]).unwrap();
    assert_eq!(error(&g.build("json", &["right.rap"])), is("pkg", "damaged-package"));
    std::fs::write(g.path("game.pkg"), b"hello").unwrap();
    assert_eq!(error(&g.build("json", &["right.rap"])), is("pkg", "damaged-package"));

    let g = Game::with(&[BLR], "NPUB00000", 10);
    assert_eq!(error(&g.build("json", &["right.rap"])), is("pkg", "wrong-game"));

    // Code nobody understands is our fault, and leaves a report.
    let g = Game::with(&[0x0000_0001, BLR], "NPUB30065", 10);
    assert_eq!(error(&g.build("json", &["right.rap"])), (20, String::new(), "unknown-code".into()));
    assert!(g.path("out/.fod-build/report.txt").is_file());

    assert_eq!(exporter().arg("build").output().unwrap().status.code(), Some(2));
}

/// Starts a build, ends it after `after`, and says whether it was still running.
fn killed(mut c: Command, after: Duration) -> bool {
    let mut child = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    std::thread::sleep(after);
    let running = child.try_wait().unwrap().is_none();
    let _ = child.kill();
    child.wait().unwrap();
    running
}

fn command(pkg: &Path, keys: &Path, rap: &Path, out: &Path) -> Command {
    let mut c = exporter();
    c.arg("build").arg("--pkg").arg(pkg).arg("--keys").arg(keys).arg("--rap").arg(rap).arg("--out").arg(out);
    c
}

#[test]
fn killed_anywhere_it_goes_on() {
    let g = Game::with(&[BLR], "NPUB30065", 60_000_000);
    let run = |out: &str| command(&g.path("game.pkg"), &g.path("ps3.keys"), &g.path("right.rap"), &g.path(out));
    assert!(run("whole").output().unwrap().status.success());
    let mut stopped = 0;
    for i in 0..20u64 {
        if killed(run("out"), Duration::from_millis(15 + i * 23)) {
            stopped += 1;
            assert_ne!(status(&g.path("out"))["state"], "running");
        }
    }
    assert!(stopped >= 3, "only {stopped} of 20 were stopped in time");
    assert!(run("out").output().unwrap().status.success());
    assert!(verifies(&g.path("out")));
    assert_eq!(contents(&g.path("whole/game")), contents(&g.path("out/game")));
}

#[test]
#[ignore = "needs the player's copy: FOD_PKG, FOD_KEYS, FOD_RAP"]
fn the_real_game_killed_twenty_times() {
    let var = |n: &str| PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set")));
    let folder = tempfile::tempdir().unwrap();
    let out = folder.path().join("out");
    let run = || command(&var("FOD_PKG"), &var("FOD_KEYS"), &var("FOD_RAP"), &out);
    let mut stopped = 0;
    for i in 0..20u64 {
        stopped += u32::from(killed(run(), Duration::from_millis(100 + i * 137 % 1900)));
    }
    let o = run().args(["--progress", "json"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    println!("stopped {stopped} of 20; the last run: {}", json(&o).last().unwrap());
    assert!(verifies(&out) && stopped >= 15);
}
