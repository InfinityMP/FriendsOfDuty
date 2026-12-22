//! Friends of Duty: the game, from the folder `fod-exporter` made.

mod input;
mod settings;
mod sound;
mod window;

use clap::Parser;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(version, about = "Friends of Duty")]
struct Options {
    /// The folder fod-exporter made.
    #[arg(long)]
    data: PathBuf,
    /// Where settings and saves go; `user` in the data folder if not given.
    #[arg(long)]
    user: Option<PathBuf>,
    /// For developers: 1 shows what the game writes and asks of the console, 2 everything.
    #[arg(long, default_value_t = 0)]
    trace: u32,
    /// For developers: ends after this many seconds and tells what every thread was doing.
    #[arg(long)]
    seconds: Option<u64>,
    /// Fills the screen from the start.
    #[arg(long)]
    full: bool,
    /// How much finer than the console it draws, instead of what the options say: 1 is 1280 by 720.
    #[arg(long)]
    scale: Option<f32>,
    /// For developers: without a window and sound.
    #[arg(long)]
    hidden: bool,
    /// For developers: writes pictures of the game to this folder.
    #[arg(long)]
    shots: Option<PathBuf>,
    /// For developers: one picture in so many is written.
    #[arg(long, default_value_t = 60)]
    every: u64,
    /// For developers: runs a command of the game's console after so many seconds, as in "3:map mp_harbor".
    #[arg(long)]
    command: Vec<String>,
    /// Starts a match of your own on this map, as in "mp_carentan".
    #[arg(long)]
    map: Option<String>,
    /// For developers: presses a button, as in "3:cross" or, held for two seconds, "3:forward:2".
    #[arg(long)]
    press: Vec<String>,
    /// For developers: writes the sound to this file.
    #[arg(long)]
    record: Option<PathBuf>,
    /// Uses the mod in this folder, whatever the options say. May be given more than once.
    #[arg(long = "mod")]
    mods: Vec<PathBuf>,
    /// Which game to play, instead of what the options say: a mod that is one, or "classic".
    #[arg(long)]
    mode: Option<String>,
    /// Passed to the game.
    #[arg(last = true)]
    arguments: Vec<String>,
}

fn main() {
    if let Err(e) = play(Options::parse()) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn play(o: Options) -> Result<(), Box<dyn std::error::Error>> {
    let path = o.data.join("game").join("mp.fodimg");
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let stored = fod_codegen::file::read(&bytes)?;
    drop(bytes);
    let user = o.user.unwrap_or_else(|| o.data.join("user"));
    fod_runtime::machine::TRACE.store(o.trace, std::sync::atomic::Ordering::Relaxed);
    std::fs::create_dir_all(&user)?;
    fod_runtime::report::keep(std::fs::File::create(user.join("log.txt"))?);
    settings::load(&user, o.scale, o.full);
    let program = std::env::current_exe()?;
    let more = fod_mods::load::load(&fod_mods::load::Wanted {
        data: &o.data,
        user: &user,
        beside: program.parent().ok_or("the program is in no folder")?,
        named: &o.mods,
        mode: o.mode.as_deref(),
    })?;
    fod_runtime::machine::start(stored, o.data.join("game"), user.clone(), more)?;
    if let Some(s) = o.seconds {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(s));
            fod_runtime::report::log("time is up");
            fod_runtime::threads::list().iter().for_each(|t| eprintln!("  {t}"));
            eprintln!("  {}", fod_runtime::gcm::state());
            eprintln!("  {}", fod_runtime::pace::whole());
            eprintln!("  gaps in the sound: {}", sound::GAPS.load(std::sync::atomic::Ordering::Relaxed));
            eprintln!("  writes stopped on watched memory: {}", fod_runtime::watch::stops());
            std::process::exit(0);
        });
    }
    if let Some(map) = &o.map {
        if !map.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(format!("no map is called {map}").into());
        }
        let command = format!("devmap {map}");
        std::thread::spawn(move || {
            // The game reads its menus first.
            std::thread::sleep(std::time::Duration::from_secs(4));
            fod_runtime::game::command(command);
        });
    }
    o.press.iter().try_for_each(|p| input::script(p))?;
    for c in &o.command {
        let (after, text) = c.split_once(':').ok_or("a command is written as seconds:text")?;
        let (after, text) = (Duration::from_secs_f32(after.parse()?), text.to_string());
        std::thread::spawn(move || {
            std::thread::sleep(after);
            fod_runtime::game::command(text);
        });
    }
    let mut arguments = vec!["/dev_hdd0/game/NPUB30065/USRDIR/CoDmp_PS3.self".to_string()];
    arguments.extend(o.arguments);
    // The game's first thread needs a deep stack, which the process's own is not.
    let begin = move || {
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || fod_runtime::machine::run(&arguments.iter().map(String::as_str).collect::<Vec<_>>()))
            .expect("a thread")
    };
    // A part of ours that fails must not leave the rest hanging.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        usual(p);
        std::process::exit(101);
    }));
    if o.hidden {
        let _ = begin().join();
        return Ok(());
    }
    std::thread::Builder::new().name("controls".into()).spawn(input::run)?;
    match sound::open(o.record.as_deref()) {
        Ok(s) => fod_runtime::io::set_speaker(Box::new(s)),
        Err(e) => fod_runtime::report::log(&format!("there will be no sound: {e}")),
    }
    if let Some(s) = &o.shots {
        std::fs::create_dir_all(s)?;
    }
    let shots = o.shots.map(|folder| fod_render::Shots { folder, every: o.every.max(1) });
    window::run(user, shots, move || {
        begin();
    })
}
