//! Friends of Duty's launcher: it asks for the player's own files, has the recompiler make the game from them, and
//! then plays it.
//!
//! It is a window onto the recompiler and never a part of it: it starts `fod-exporter` and reads what that reports
//! (`core`), and everything it settles goes in one file any other launcher may read instead (`config`).

#![cfg_attr(windows, windows_subsystem = "windows")]

mod browse;
mod config;
mod core;
mod find;
mod packed;
mod pad;
mod pages;
mod paint;
mod pick;
mod screen;
mod update;

use browse::{Browse, Side};
use clap::Parser;
use config::Config;
use core::{Core, News, Setup};
use pad::{Pad, Push};
use pages::{Offer, Page, Slot, View, What};
use paint::{Painter, Picture};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use update::{Step, Updates};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// The most lines of the setup's own talk that are kept to show.
const KEPT: usize = 200;

#[derive(Parser)]
#[command(version, about = "Sets up Friends of Duty from your own copy, and plays it.")]
struct Options {
    /// Play at once, without showing the launcher
    #[arg(long)]
    play: bool,
    /// The settings file, if not the usual one
    #[arg(long)]
    config: Option<PathBuf>,
    /// Where the game goes, the first time it is set up
    #[arg(long)]
    out: Option<PathBuf>,
    /// Passed to the game
    #[arg(last = true)]
    arguments: Vec<String>,
}

fn main() -> std::process::ExitCode {
    match run(Options::parse()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            told(&e);
            std::process::ExitCode::FAILURE
        }
    }
}

/// Says something where there may be no terminal to say it in. It never waits: a launcher must not hang because
/// nothing on this system can show a message.
fn told(text: &str) {
    if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> =
            std::ffi::OsStr::new(text).encode_wide().chain([0]).chain("Friends of Duty".encode_utf16()).collect();
        let at = text.len() + 1;
        // SAFETY: two strings that end with 0, and a window of none.
        unsafe {
            windows_message(wide.as_ptr(), wide.as_ptr().add(at));
        }
    }
    #[cfg(not(windows))]
    {
        let ways: [&[&str]; 2] = [&["kdialog", "--error"], &["zenity", "--error", "--text"]];
        for say in ways {
            let mut c = std::process::Command::new(say[0]);
            c.args(&say[1..]).arg(text);
            if c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok() {
                return;
            }
        }
    }
}

#[cfg(windows)]
unsafe extern "system" {
    #[link_name = "MessageBoxW"]
    fn windows_message_raw(window: *mut std::ffi::c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
}

#[cfg(windows)]
unsafe fn windows_message(text: *const u16, title: *const u16) {
    // SAFETY: the caller's two strings, which end with 0.
    unsafe { windows_message_raw(std::ptr::null_mut(), text, title, 0x10) };
}

fn run(o: Options) -> Result<(), String> {
    let path = o.config.clone().or_else(config::usual).ok_or("this system has no settings folder")?;
    let mut config = Config::read(&path)?;
    if config.v > 1 {
        return Err(format!("{} was written by a newer launcher than this one", path.display()));
    }
    let core = Core::beside()?;
    find::forget_what_is_gone(&mut config.sources);
    // A launcher that started us and set the game up has the game that is meant, whatever our settings name.
    if let Some(data) = find::launchers_data().filter(|d| config::is_game(d)) {
        config.game = Some(data);
    } else if !config.ready() {
        config.game = find::a_game();
    }

    if o.play {
        let game = config.game.clone().filter(|g| config::is_game(g)).ok_or("the game is not set up yet")?;
        // Waits for it, so that whoever started us knows how long it was played and how it ended.
        let mut child = core.play(&game, &o.arguments)?;
        let ended = child.wait().map_err(|e| e.to_string())?;
        return if ended.success() { Ok(()) } else { Err(format!("the game stopped: {ended}")) };
    }

    if !config.ready() {
        find::look(&mut config.sources);
    }
    // Whatever the last update left behind is cleared away before anything else happens.
    update::tidy_up();
    let said = update::how_it_went();
    let mut updates = Updates::default();
    updates.ask();
    let page = if config.ready() { Page::Ready } else { Page::Files };
    let mut app = App {
        core,
        config,
        path,
        out: o.out,
        arguments: o.arguments,
        page,
        setup: None,
        doing: String::new(),
        overall: 0.0,
        log: VecDeque::new(),
        trouble: None,
        window: None,
        screen: None,
        behind: None,
        art: Picture::read(packed::BACKGROUND).ok(),
        logo: Picture::read(packed::LOGO).ok(),
        pointer: None,
        chosen: 0,
        spots: Vec::new(),
        again: true,
        playing: None,
        browse: None,
        pad: Pad::new(),
        updates,
        said,
    };
    EventLoop::new().map_err(|e| e.to_string())?.run_app(&mut app).map_err(|e| e.to_string())
}

struct App {
    core: Core,
    config: Config,
    path: PathBuf,
    out: Option<PathBuf>,
    arguments: Vec<String>,
    page: Page,
    setup: Option<Setup>,
    doing: String,
    overall: f32,
    log: VecDeque<String>,
    trouble: Option<String>,
    window: Option<Arc<Window>>,
    screen: Option<screen::Screen>,
    /// The art, the lines over it and the wordmark, for the size the window is now.
    behind: Option<(u32, u32, Vec<u8>)>,
    art: Option<Picture>,
    logo: Option<Picture>,
    pointer: Option<[f32; 2]>,
    chosen: usize,
    /// What could be used when it was last drawn, in the order they were drawn.
    spots: Vec<What>,
    /// Something changed and it must be drawn again.
    again: bool,
    /// The game, while it is being played. We wait for it so that Steam and the launchers know it is running.
    playing: Option<std::process::Child>,
    /// Looking through the disk for one of the player's files, where the system has no picker of its own.
    browse: Option<Browse>,
    pad: Pad,
    updates: Updates,
    /// How the last update went, said once and then forgotten.
    said: Option<String>,
}

impl App {
    /// Where the game goes when it is set up: where it already is, else where the launcher that started us keeps it,
    /// else beside this launcher or its settings.
    fn out(&self) -> PathBuf {
        if let Some(out) = &self.out {
            return out.clone();
        }
        if let Some(game) = &self.config.game {
            return game.clone();
        }
        if let Some(data) = find::launchers_data() {
            return data;
        }
        // Beside the launcher when that can be written to, as a Steam Deck's own folder can; else out of the way.
        if let Some(folder) = find::beside()
            && std::fs::write(folder.join(".fod-can-write"), b"").is_ok()
        {
            let _ = std::fs::remove_file(folder.join(".fod-can-write"));
            return folder.join("Game");
        }
        config::room().unwrap_or_else(|| PathBuf::from(".")).join("Game")
    }

    fn keep(&mut self) {
        if let Err(e) = self.config.write(&self.path) {
            self.trouble = Some(e);
        }
    }

    fn start(&mut self) {
        let out = self.out();
        if let Err(e) = std::fs::create_dir_all(&out) {
            self.trouble = Some(format!("{}: {e}", out.display()));
            return;
        }
        match self.core.setup(&self.config.sources, &out) {
            Ok(setup) => {
                self.setup = Some(setup);
                self.page = Page::Working;
                self.doing = "Starting".into();
                (self.overall, self.trouble, self.chosen) = (0.0, None, 0);
                self.log.clear();
                self.config.game = Some(out);
                self.keep();
            }
            Err(e) => self.trouble = Some(e),
        }
    }

    /// Reads whatever the setup has said. Gives whether anything changed.
    fn listen(&mut self) -> bool {
        let Some(setup) = &mut self.setup else { return false };
        let news = setup.news();
        let running = setup.running();
        let changed = !news.is_empty();
        for n in news {
            match n {
                News::Plan(steps) => {
                    let names: Vec<&str> = steps.iter().map(|s| s.label.as_str()).collect();
                    self.log.push_back(format!("{} steps: {}", steps.len(), names.join(", ")));
                }
                News::Doing { step, index, of, overall, text } => {
                    if self.doing != text {
                        self.log.push_back(format!("{index} of {of}: {text}"));
                    }
                    (self.doing, self.overall) = (text, overall);
                    let _ = step;
                }
                News::Warning { text } => self.log.push_back(format!("warning: {text}")),
                News::Failed { code, text } => {
                    self.trouble = Some(format!("{text} ({code})"));
                    self.log.push_back(format!("stopped: {text}"));
                }
                News::Done { seconds, out } => {
                    self.log.push_back(format!("done in {seconds} s"));
                    self.config.game = Some(out);
                }
                News::Said(line) => self.log.push_back(line),
            }
        }
        while self.log.len() > KEPT {
            self.log.pop_front();
        }
        if !running {
            self.setup = None;
            if self.trouble.is_none() && self.config.ready() {
                self.page = Page::Ready;
                self.overall = 1.0;
                self.chosen = 0;
                self.keep();
            } else if self.trouble.is_none() {
                self.trouble = Some("the setup stopped before the game was whole".into());
            }
            return true;
        }
        changed
    }

    fn use_it(&mut self, what: What) {
        self.trouble = None;
        match what {
            What::SetUp | What::Again => {
                if what == What::Again && self.page == Page::Ready {
                    self.page = Page::Files;
                    self.chosen = 0;
                    find::look(&mut self.config.sources);
                } else if what == What::Again {
                    self.page = Page::Files;
                    self.chosen = 0;
                } else {
                    self.start();
                }
            }
            What::Play => match self.config.game.clone() {
                Some(game) => match self.core.play(&game, &self.arguments) {
                    Ok(child) => {
                        self.playing = Some(child);
                        if let Some(w) = &self.window {
                            w.set_minimized(true);
                        }
                    }
                    Err(e) => self.trouble = Some(e),
                },
                None => self.trouble = Some("the game is not set up yet".into()),
            },
            What::Stop => {
                if let Some(s) = &mut self.setup {
                    s.stop();
                }
                self.setup = None;
                self.page = Page::Files;
                self.chosen = 0;
            }
            What::Forget(slot) => {
                match slot {
                    Slot::Pkg => self.config.sources.pkg = None,
                    Slot::Keys => self.config.sources.keys = None,
                    Slot::Rap => self.config.sources.raps.clear(),
                }
                self.keep();
            }
            What::Find(slot) => self.find(slot),
            What::Row(n) => {
                if let Some(b) = &mut self.browse {
                    (b.chosen, b.side) = (n, Side::List);
                }
                self.browse_choose();
            }
            What::Place(n) => {
                if let Some(b) = &mut self.browse {
                    (b.place, b.side) = (n, Side::Places);
                }
                self.browse_choose();
            }
            What::Up => {
                if let Some(b) = &mut self.browse {
                    b.up();
                }
            }
            What::All => {
                if let Some(b) = &mut self.browse {
                    let all = !b.all;
                    b.show_all(all);
                }
            }
            What::Close => {
                self.browse = None;
                self.page = Page::Files;
                self.chosen = 0;
            }
            What::Update => match &self.updates.step {
                Step::There(_) => self.updates.get(),
                Step::Ready(_) => match self.updates.hand_over(&self.arguments) {
                    // From here the updater has it, so we must let go of our own files at once.
                    Ok(()) => std::process::exit(0),
                    Err(e) => self.updates.step = Step::Trouble(e),
                },
                _ => {}
            },
            What::NotNow => {
                self.updates.hushed = true;
                self.said = None;
                self.chosen = 0;
            }
            What::Quit => {
                if let Some(s) = &mut self.setup {
                    s.stop();
                }
                std::process::exit(0);
            }
        }
        self.again = true;
    }

    fn view(&self) -> View<'_> {
        View {
            page: self.page,
            sources: &self.config.sources,
            game: self.config.game.as_deref(),
            doing: &self.doing,
            overall: self.overall,
            log: self.log.as_slices().0,
            trouble: self.trouble.as_deref(),
            pointer: self.pointer,
            // While looking through the disk the browser says what is lit, not the count of things offered.
            chosen: if self.page == Page::Browse { usize::MAX } else { self.chosen },
            browse: self.browse.as_ref(),
            pad: self.pad.there(),
            offer: None,
        }
    }

    /// What the launcher has to say about itself, in words a page can draw.
    fn offer(&self) -> Option<Offer<'_>> {
        if let Some(said) = &self.said {
            return Some(Offer { title: "UPDATED", detail: said, act: None, bar: None, danger: false });
        }
        if !self.updates.worth_saying() {
            return None;
        }
        Some(match &self.updates.step {
            Step::There(r) => Offer {
                title: "A NEWER ONE IS OUT",
                detail: &r.tag,
                act: Some(("UPDATE", What::Update)),
                bar: None,
                danger: false,
            },
            Step::Getting { release, done, of } => Offer {
                title: "GETTING IT",
                detail: &release.tag,
                act: None,
                bar: Some(*done as f32 / (*of).max(1) as f32),
                danger: false,
            },
            Step::Ready(r) => Offer {
                title: "READY TO UPDATE",
                detail: &r.to,
                act: Some(("RESTART", What::Update)),
                bar: Some(1.0),
                danger: false,
            },
            Step::Trouble(e) => Offer { title: "NO UPDATE", detail: e, act: None, bar: None, danger: true },
            Step::Still | Step::Asking => return None,
        })
    }

    /// The folder to open a picker in: where this file came from, else where any of them did.
    fn last_folder(&self, slot: Slot) -> Option<PathBuf> {
        let s = &self.config.sources;
        let mine = match slot {
            Slot::Pkg => s.pkg.clone(),
            Slot::Keys => s.keys.clone(),
            Slot::Rap => s.raps.first().cloned(),
        };
        mine.or_else(|| s.pkg.clone()).or_else(|| s.keys.clone()).or_else(|| s.raps.first().cloned())
    }

    /// Goes looking for one of the player's files.
    fn find(&mut self, slot: Slot) {
        self.trouble = None;
        let from = self.last_folder(slot);
        // A dialog of the system's cannot be driven with a thumb, and in Game Mode there is none at all.
        if pick::native() && !self.pad.there() {
            match pick::ask(slot, from.as_deref()) {
                Ok(Some(path)) => self.took(&path),
                Ok(None) => {}
                Err(e) => self.trouble = Some(e),
            }
        } else {
            self.browse = Some(Browse::new(slot, from.as_deref()));
            self.page = Page::Browse;
        }
    }

    /// Takes a file the player chose, wherever it came from.
    fn took(&mut self, path: &Path) {
        if find::take(&mut self.config.sources, path) {
            self.keep();
            if self.page == Page::Ready {
                self.page = Page::Files;
                self.chosen = 0;
            }
        } else {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
            self.trouble = Some(format!("{name} is not one of the files we need"));
        }
    }

    /// Moves the thumb down whichever column it is in.
    fn browse_step(&mut self, by: isize) {
        if let Some(b) = &mut self.browse {
            match b.side {
                Side::Places => b.step_place(by),
                Side::List => b.step(by),
            }
        }
        self.again = true;
    }

    fn browse_side(&mut self, side: Side) {
        if let Some(b) = &mut self.browse {
            b.side = side;
        }
        self.again = true;
    }

    /// Opens what the thumb is on, or takes it if it is a file.
    fn browse_choose(&mut self) {
        let mut took = None;
        if let Some(b) = &mut self.browse {
            match b.side {
                Side::Places => {
                    if let Some(to) = b.places.get(b.place).map(|p| p.path.clone()) {
                        b.go(to);
                        b.side = Side::List;
                    }
                }
                Side::List => match b.here().map(|r| (r.path.clone(), r.folder)) {
                    Some((path, true)) => b.go(path),
                    Some((path, false)) => took = Some(path),
                    None => {}
                },
            }
        }
        if let Some(path) = took {
            self.browse = None;
            self.page = Page::Files;
            self.chosen = 0;
            self.took(&path);
        }
        self.again = true;
    }

    /// Back out of a folder, and out of the picker when there is nowhere above.
    fn browse_back(&mut self) {
        if self.browse.as_ref().is_some_and(|b| b.at.parent().is_some()) {
            if let Some(b) = &mut self.browse {
                b.up();
            }
            self.again = true;
        } else {
            self.use_it(What::Close);
        }
    }

    /// What a controller does, which depends on the page it is on.
    fn pushed(&mut self, push: Push) {
        if self.page == Page::Browse {
            match push {
                Push::Up => self.browse_step(-1),
                Push::Down => self.browse_step(1),
                Push::Left => self.browse_side(Side::Places),
                Push::Right => self.browse_side(Side::List),
                Push::Choose => self.browse_choose(),
                Push::Back => self.browse_back(),
                Push::Show => self.use_it(What::All),
            }
            return;
        }
        match push {
            Push::Up | Push::Left => self.step(-1),
            Push::Down | Push::Right => self.step(1),
            Push::Choose => {
                if let Some(what) = self.spots.get(self.chosen).copied() {
                    self.use_it(what);
                }
            }
            Push::Back | Push::Show => {}
        }
    }

    fn redraw(&mut self) {
        let Some([width, height]) = self.screen.as_ref().map(screen::Screen::size) else { return };
        let (width, height) = (width as usize, height as usize);
        if self.behind.as_ref().is_none_or(|(w, h, _)| (*w as usize, *h as usize) != (width, height)) {
            let made = pages::backdrop(self.art.as_ref(), self.logo.as_ref(), width, height);
            self.behind = Some((width as u32, height as u32, made));
        }
        // The log is a ring; make it one piece so a page can read it in order.
        let lines: Vec<String> = self.log.iter().cloned().collect();
        let view = View { log: &lines, offer: self.offer(), ..self.view() };
        let p = pages::draw(&view);
        self.spots = p.spots.iter().map(|(_, w)| *w).collect();
        let behind = self.behind.as_ref().map(|(_, _, b)| b.as_slice());
        let picture = p.picture(width, height, behind);
        if let Some(s) = &mut self.screen {
            s.show(&picture, width as u32, height as u32);
        }
        self.again = false;
    }

    /// Moves what the keyboard has chosen.
    fn step(&mut self, by: isize) {
        let many = self.spots.len();
        if many > 0 {
            self.pointer = None;
            self.chosen = (self.chosen as isize + by).rem_euclid(many as isize) as usize;
            self.again = true;
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let look = fod_icon::with_icon(Window::default_attributes())
            .with_title("Friends of Duty")
            .with_inner_size(LogicalSize::new(1280, 720))
            .with_min_inner_size(LogicalSize::new(640, 360));
        let window = match events.create_window(look) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                told(&format!("no window: {e}"));
                std::process::exit(1);
            }
        };
        match screen::Screen::new(window.clone()) {
            Ok(s) => self.screen = Some(s),
            Err(e) => {
                told(&e);
                std::process::exit(1);
            }
        }
        self.window = Some(window);
        self.again = true;
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                if let Some(s) = &mut self.setup {
                    s.stop();
                }
                events.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(s) = &mut self.screen {
                    s.resize(size.width, size.height);
                }
                self.again = true;
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::CursorMoved { position, .. } => {
                let window = self.screen.as_ref().map_or([1, 1], screen::Screen::size);
                self.pointer = Some(Painter::<What>::place(window, [position.x, position.y]));
                self.again = true;
            }
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                self.again = true;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed
                    && button == winit::event::MouseButton::Left
                    && let Some(p) = self.pointer
                {
                    let lines: Vec<String> = self.log.iter().cloned().collect();
                    let view = View { log: &lines, offer: self.offer(), ..self.view() };
                    if let Some(what) = pages::draw(&view).under(p).copied() {
                        self.use_it(what);
                    }
                }
            }
            WindowEvent::DroppedFile(path) => {
                let known = find::take(&mut self.config.sources, &path);
                self.trouble = (!known).then(|| format!("{} is not one of the files we need", path.display()));
                if known {
                    self.keep();
                    if self.page == Page::Ready {
                        self.page = Page::Files;
                        self.chosen = 0;
                    }
                }
                self.again = true;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                let PhysicalKey::Code(code) = event.physical_key else { return };
                if self.page == Page::Browse {
                    match code {
                        KeyCode::Escape => self.use_it(What::Close),
                        KeyCode::ArrowUp => self.browse_step(-1),
                        KeyCode::ArrowDown => self.browse_step(1),
                        KeyCode::ArrowLeft => self.browse_side(Side::Places),
                        KeyCode::ArrowRight => self.browse_side(Side::List),
                        KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => self.browse_choose(),
                        KeyCode::Backspace => self.browse_back(),
                        KeyCode::Tab => self.use_it(What::All),
                        _ => {}
                    }
                    return;
                }
                match code {
                    KeyCode::Escape => {
                        if let Some(s) = &mut self.setup {
                            s.stop();
                        }
                        events.exit();
                    }
                    KeyCode::Tab | KeyCode::ArrowDown | KeyCode::ArrowRight => self.step(1),
                    KeyCode::ArrowUp | KeyCode::ArrowLeft => self.step(-1),
                    KeyCode::Enter | KeyCode::Space | KeyCode::NumpadEnter => {
                        if let Some(what) = self.spots.get(self.chosen).copied() {
                            self.use_it(what);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        if self.listen() {
            self.again = true;
        }
        if self.updates.listen() {
            self.again = true;
        }
        for push in self.pad.pushes() {
            self.pushed(push);
        }
        // When the game is over the launcher comes back.
        if let Some(child) = &mut self.playing
            && !matches!(child.try_wait(), Ok(None))
        {
            self.playing = None;
            if let Some(w) = &self.window {
                w.set_minimized(false);
                w.focus_window();
            }
            self.again = true;
        }
        if self.again {
            self.redraw();
        }
        // Nothing moves on its own but a setup, and that reports a few times a second.
        let next = if self.setup.is_some() { 60 } else { 250 };
        // A thumb on a stick has to be noticed quickly, or the list feels stuck.
        let next = if self.pad.there() { next.min(16) } else { next };
        let next = if self.playing.is_some() { next.max(200) } else { next };
        events.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(next)));
    }
}
