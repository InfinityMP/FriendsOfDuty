//! Telling whoever started us how far we are (docs/CONFIG.md): lines on stdout as they come, and a state
//! file another process can ask about at any time.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    /// For a person at a terminal, on stderr.
    Text,
    /// `progress <0..1> <text>`, as Infinity Launcher and Recomp Launcher read it.
    Recomplauncher,
    /// One JSON object per line.
    Json,
}

impl Format {
    /// What was asked for, or what fits whoever started us.
    pub fn choose(asked: Option<Self>, launcher: Option<&str>) -> Self {
        asked.unwrap_or(if launcher == Some("1") { Self::Recomplauncher } else { Self::Text })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Step {
    pub id: &'static str,
    /// How long it takes beside the others.
    pub weight: u32,
    pub label: &'static str,
}

/// The steps of a build, in order.
pub const GAME: [Step; 6] = [
    Step { id: "verify", weight: 20, label: "Checking your files" },
    Step { id: "unpack", weight: 40, label: "Unpacking the game's files" },
    Step { id: "decrypt", weight: 3, label: "Opening the game's programs" },
    Step { id: "analyze", weight: 2, label: "Reading the game's code" },
    Step { id: "compile", weight: 30, label: "Building the game for this computer" },
    Step { id: "install", weight: 5, label: "Putting everything in place" },
];

/// The steps that add United Offensive, by themselves or after the others.
pub const UO: [Step; 2] = [
    Step { id: "uo-verify", weight: 10, label: "Checking your United Offensive files" },
    Step { id: "uo-pack", weight: 15, label: "Adding United Offensive" },
];

pub fn plan(steps: &[Step]) -> Value {
    let steps: Vec<_> = steps.iter().map(|s| json!({"id": s.id, "weight": s.weight, "label": s.label})).collect();
    json!({"v": 1, "type": "plan", "steps": steps})
}

/// Why a build stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub exit: u8,
    /// A fixed word for the reason, for translation.
    pub code: &'static str,
    /// Which of the player's files is to blame.
    pub input: Option<&'static str>,
    pub text: String,
}

impl Failure {
    pub fn input(input: &'static str, code: &'static str, text: impl Into<String>) -> Self {
        Self { exit: 10, code, input: Some(input), text: text.into() }
    }
    pub fn internal(code: &'static str, text: impl Into<String>) -> Self {
        Self { exit: 20, code, input: None, text: text.into() }
    }
    /// A read or write on `path` that failed.
    pub fn io(path: &Path, e: &std::io::Error) -> Self {
        let full = matches!(e.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded);
        let (exit, code) = if full { (11, "disk-full") } else { (12, "io") };
        Self { exit, code, input: None, text: format!("{}: {e}", path.display()) }
    }
}

/// What `status` answers with.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct State {
    pub v: u32,
    /// `running`, `done` or `failed`; `status` adds `stopped` for a build that was ended from outside, and `none`.
    pub state: String,
    pub step: String,
    pub index: usize,
    pub of: usize,
    pub done: u64,
    pub total: u64,
    pub unit: String,
    pub overall: f64,
    pub text: String,
    /// The reason, when it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

struct Inner {
    now: State,
    changed: bool,
    last_line: Instant,
    last_file: Option<Instant>,
    finished: bool,
}

struct Shared {
    format: Format,
    steps: Vec<Step>,
    file: PathBuf,
    out: Mutex<Box<dyn Write + Send>>,
    inner: Mutex<Inner>,
    wake: Condvar,
}

pub struct Reporter {
    shared: Arc<Shared>,
    ticker: Option<JoinHandle<()>>,
}

const LINE_EVERY: Duration = Duration::from_millis(200);
/// A quiet step still says something this often.
const SILENCE: Duration = Duration::from_millis(900);
const FILE_EVERY: Duration = Duration::from_millis(400);

fn locked<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Reporter {
    /// Starts reporting to `out` and to the state file `file`, and says the plan.
    pub fn start(format: Format, steps: &[Step], file: PathBuf, out: Box<dyn Write + Send>) -> Self {
        let now = State {
            v: 1,
            state: "running".into(),
            step: steps[0].id.into(),
            index: 1,
            of: steps.len(),
            done: 0,
            total: 0,
            unit: String::new(),
            overall: 0.0,
            text: steps[0].label.into(),
            code: None,
        };
        let inner = Inner { now, changed: true, last_line: Instant::now(), last_file: None, finished: false };
        let shared = Arc::new(Shared {
            format,
            steps: steps.to_vec(),
            file,
            out: Mutex::new(out),
            inner: Mutex::new(inner),
            wake: Condvar::new(),
        });
        if format == Format::Json {
            shared.line(&plan(steps).to_string());
        }
        shared.publish(&mut locked(&shared.inner));
        let for_ticker = Arc::clone(&shared);
        let ticker = std::thread::spawn(move || for_ticker.tick());
        Self { shared, ticker: Some(ticker) }
    }

    /// Begins the step `id`.
    pub fn step(&self, id: &str) {
        let Some(index) = self.shared.steps.iter().position(|s| s.id == id) else {
            return;
        };
        let mut i = locked(&self.shared.inner);
        i.now.step = id.into();
        i.now.index = index + 1;
        (i.now.done, i.now.total, i.now.unit) = (0, 0, String::new());
        self.shared.update(&mut i);
        self.shared.publish(&mut i);
    }

    /// How far the step is.
    pub fn progress(&self, done: u64, total: u64, unit: &str) {
        let mut i = locked(&self.shared.inner);
        (i.now.done, i.now.total) = (done.min(total), total);
        if i.now.unit != unit {
            i.now.unit = unit.into();
        }
        self.shared.update(&mut i);
        i.changed = true;
        if i.last_line.elapsed() >= LINE_EVERY {
            self.shared.publish(&mut i);
        }
    }

    pub fn warning(&self, code: &str, text: &str) {
        let step = locked(&self.shared.inner).now.step.clone();
        if self.shared.format == Format::Json {
            self.shared.line(&json!({"v": 1, "type": "warning", "step": step, "code": code, "text": text}).to_string());
        }
        eprintln!("warning: {text}");
    }

    /// Ends the report, one way or the other.
    pub fn finish(mut self, result: Result<(), &Failure>, seconds: u64, out: &Path) {
        {
            let mut i = locked(&self.shared.inner);
            i.finished = true;
            match result {
                Ok(()) => {
                    i.now.state = "done".into();
                    i.now.overall = 1.0;
                    i.now.text = "Finished".into();
                }
                Err(f) => {
                    i.now.state = "failed".into();
                    i.now.text = f.text.clone();
                    i.now.code = Some(f.code.into());
                }
            }
            if result.is_ok() && self.shared.format != Format::Json {
                self.shared.say(&i.now);
            }
            self.shared.save(&i.now);
        }
        self.shared.wake.notify_all();
        if let Some(t) = self.ticker.take() {
            let _ = t.join();
        }
        let step = locked(&self.shared.inner).now.step.clone();
        match (self.shared.format, result) {
            (Format::Json, Ok(())) => {
                self.shared.line(&json!({"v": 1, "type": "done", "seconds": seconds, "out": out}).to_string());
            }
            (Format::Json, Err(f)) => self.shared.line(
                &json!({"v": 1, "type": "error", "step": step, "code": f.code, "input": f.input, "text": f.text})
                    .to_string(),
            ),
            (Format::Recomplauncher, Err(Failure { input: Some(input), text, .. })) => {
                self.shared.line(&format!("wrong-input {input} {}", one_line(text)));
            }
            _ => {}
        }
        if let Err(f) = result {
            eprintln!("error: {}", f.text);
        }
    }
}

impl Shared {
    fn update(&self, i: &mut Inner) {
        let n = &mut i.now;
        let all: u32 = self.steps.iter().map(|s| s.weight).sum();
        let before: u32 = self.steps[..n.index - 1].iter().map(|s| s.weight).sum();
        let step = self.steps[n.index - 1];
        let part = if n.total == 0 { 0.0 } else { n.done as f64 / n.total as f64 };
        let overall = (f64::from(before) + f64::from(step.weight) * part) / f64::from(all);
        // Three digits are enough to show, and the number never goes back.
        n.overall = n.overall.max((overall * 1000.0).floor() / 1000.0);
        n.text = match (n.total, n.unit.as_str()) {
            (0, _) => step.label.into(),
            (_, "bytes") => format!("{} ({} of {} MB)", step.label, n.done >> 20, n.total >> 20),
            (_, unit) => format!("{} ({} of {} {unit})", step.label, thousands(n.done), thousands(n.total)),
        };
    }

    fn publish(&self, i: &mut Inner) {
        self.say(&i.now);
        i.changed = false;
        i.last_line = Instant::now();
        if i.last_file.is_none_or(|t| t.elapsed() >= FILE_EVERY) {
            self.save(&i.now);
            i.last_file = Some(Instant::now());
        }
    }

    fn say(&self, n: &State) {
        match self.format {
            Format::Text => eprintln!("[{:>3.0}%] {}", (n.overall * 100.0).floor(), n.text),
            Format::Recomplauncher => self.line(&format!("progress {:.3} {}", n.overall, one_line(&n.text))),
            Format::Json => self.line(
                &json!({"v": 1, "type": "progress", "step": n.step, "index": n.index, "of": n.of, "done": n.done,
                    "total": n.total, "unit": n.unit, "overall": n.overall, "text": n.text})
                .to_string(),
            ),
        }
    }

    /// Whoever listens may be gone; the build goes on.
    fn line(&self, line: &str) {
        let mut out = locked(&self.out);
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }

    /// Replaces the state file whole, so a reader never sees half of one. A failure here is no reason to stop.
    fn save(&self, n: &State) {
        let _ = serde_json::to_vec(n).map_err(Into::into).and_then(|b| replace(&self.file, &b));
    }

    fn tick(&self) {
        let mut i = locked(&self.inner);
        while !i.finished {
            let wait = SILENCE.saturating_sub(i.last_line.elapsed()).max(Duration::from_millis(20));
            i = self.wake.wait_timeout(i, wait).unwrap_or_else(PoisonError::into_inner).0;
            if !i.finished && i.last_line.elapsed() >= SILENCE {
                self.publish(&mut i);
            }
        }
    }
}

/// Writes a file aside, then puts it in place.
pub fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, path)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            locked(&self.0).extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Sink {
        fn lines(&self) -> Vec<String> {
            String::from_utf8(locked(&self.0).clone()).unwrap().lines().map(String::from).collect()
        }
    }

    fn run(format: Format, end: Result<(), &Failure>) -> (Vec<String>, State) {
        let folder = tempfile::tempdir().unwrap();
        let (sink, file) = (Sink::default(), folder.path().join("state.json"));
        let r = Reporter::start(format, &GAME, file.clone(), Box::new(sink.clone()));
        r.progress(5 << 20, 10 << 20, "bytes");
        r.step("unpack");
        r.progress(1234, 7400, "functions");
        r.step("verify"); // going back must not lower the number
        r.warning("odd", "something odd");
        r.finish(end, 3, Path::new("out"));
        (sink.lines(), serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap())
    }

    #[test]
    fn json_lines() {
        let (lines, state) = run(Format::Json, Ok(()));
        let v: Vec<Value> = lines.iter().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(v[0], plan(&GAME));
        let overall: Vec<f64> = v.iter().filter_map(|v| v["overall"].as_f64()).collect();
        assert!(overall.len() >= 3 && overall.is_sorted(), "{overall:?}");
        assert!(v.iter().any(|v| v["type"] == "warning" && v["code"] == "odd"));
        assert_eq!(v.last().unwrap(), &json!({"v": 1, "type": "done", "seconds": 3, "out": "out"}));
        assert_eq!((state.state.as_str(), state.overall), ("done", 1.0));
    }

    #[test]
    fn launcher_lines() {
        let bad = Failure::input("game", "wrong-game", "This is\nnot it");
        let (lines, state) = run(Format::Recomplauncher, Err(&bad));
        assert_eq!(lines[0], "progress 0.000 Checking your files");
        assert_eq!(lines.last().unwrap(), "wrong-input game This is not it");
        assert_eq!((state.state.as_str(), state.code.as_deref()), ("failed", Some("wrong-game")));
        let (lines, _) = run(Format::Recomplauncher, Ok(()));
        assert_eq!(lines.last().unwrap(), "progress 1.000 Finished");
        // A failure that is no file's fault gives no `wrong-input`.
        let (lines, _) = run(Format::Recomplauncher, Err(&Failure::internal("x", "y")));
        assert!(lines.iter().all(|l| l.starts_with("progress ")));
    }

    #[test]
    fn a_quiet_step_still_speaks() {
        let folder = tempfile::tempdir().unwrap();
        let sink = Sink::default();
        let r = Reporter::start(Format::Recomplauncher, &GAME, folder.path().join("s"), Box::new(sink.clone()));
        let before = sink.lines().len();
        std::thread::sleep(Duration::from_millis(2100));
        assert!(sink.lines().len() >= before + 2, "{:?}", sink.lines());
        r.finish(Ok(()), 0, Path::new("x"));
    }

    #[test]
    fn who_started_us_decides_the_format() {
        assert_eq!(Format::choose(None, Some("1")), Format::Recomplauncher);
        assert_eq!(Format::choose(None, None), Format::Text);
        assert_eq!(Format::choose(Some(Format::Json), Some("1")), Format::Json);
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(thousands(120), "120");
    }
}
