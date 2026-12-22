//! Everything the launcher knows about the recompiler: the names of its two programs, and the reports they write.
//!
//! Nothing of the recompiler is linked in. The launcher starts `fod-exporter` and reads the lines it writes, exactly
//! as another launcher would, so that this stays a window onto the core and never a part of it.

use serde::Deserialize;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

#[cfg(windows)]
const EXE: &str = ".exe";
#[cfg(not(windows))]
const EXE: &str = "";

/// One step of a setup, as the exporter plans it.
#[derive(Clone, Debug, Deserialize)]
pub struct Step {
    pub label: String,
}

/// A line the exporter wrote. Anything we do not know is kept as text, so a newer core can still be watched.
#[derive(Clone, Debug)]
pub enum News {
    Plan(Vec<Step>),
    /// How far along: `overall` runs from 0 to 1.
    Doing {
        step: String,
        index: u32,
        of: u32,
        overall: f32,
        text: String,
    },
    Warning {
        text: String,
    },
    /// It stopped and nothing more will come.
    Failed {
        code: String,
        text: String,
    },
    Done {
        seconds: u64,
        out: PathBuf,
    },
    /// Anything else it said, for the log.
    Said(String),
}

/// Where the two programs are.
#[derive(Clone, Debug)]
pub struct Core {
    pub exporter: PathBuf,
    pub game: PathBuf,
}

impl Core {
    /// Looks beside this program, then in `usr/bin` beside it, as inside an AppImage.
    pub fn beside() -> Result<Self, String> {
        let me = std::env::current_exe().map_err(|e| format!("where this program is: {e}"))?;
        let folder = me.parent().ok_or("this program is in no folder")?.to_path_buf();
        let named = |folder: &Path, name: &str| folder.join(format!("{name}{EXE}"));
        for folder in [folder.clone(), folder.join("usr").join("bin")] {
            let (exporter, game) = (named(&folder, "fod-exporter"), named(&folder, "fod-game"));
            if exporter.is_file() && game.is_file() {
                return Ok(Self { exporter, game });
            }
        }
        Err(format!("fod-exporter and fod-game are not beside this program, in {}", folder.display()))
    }

    /// Starts a setup and reports it. Dropping the `Setup` leaves it running; `stop` ends it.
    pub fn setup(&self, s: &crate::config::Sources, out: &Path) -> Result<Setup, String> {
        let (pkg, keys) = (s.pkg.as_ref().ok_or("no package")?, s.keys.as_ref().ok_or("no keys")?);
        if s.raps.is_empty() {
            return Err("no licence".into());
        }
        let mut c = Command::new(&self.exporter);
        c.arg("build").arg("--pkg").arg(pkg).arg("--keys").arg(keys).arg("--out").arg(out);
        s.raps.iter().for_each(|r| {
            c.arg("--rap").arg(r);
        });
        c.arg("--progress").arg("json").stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
        let mut child = c.spawn().map_err(|e| format!("{}: {e}", self.exporter.display()))?;
        let (to, news) = channel();
        read_lines(child.stdout.take(), to.clone(), true);
        read_lines(child.stderr.take(), to, false);
        Ok(Setup { child, news })
    }

    /// Plays. The game keeps its own options in `user` inside the folder.
    pub fn play(&self, game: &Path, more: &[String]) -> Result<Child, String> {
        let mut c = Command::new(&self.game);
        c.arg("--data").arg(game);
        // The Infinity Launcher plays the game online, with the Infinity mod that comes with it: started from there,
        // this launcher plays it the same way.
        if std::env::var("INFINITY_LAUNCHER").as_deref() == Ok("1")
            && let Some(online) = self.game.parent().map(|f| f.join("mods").join("infinity")).filter(|f| f.is_dir())
        {
            c.arg("--mod").arg(online);
        }
        c.args(more).spawn().map_err(|e| format!("{}: {e}", self.game.display()))
    }
}

/// A setup that is running.
pub struct Setup {
    child: Child,
    news: Receiver<News>,
}

impl Setup {
    /// Everything said since this was last asked. Never waits.
    pub fn news(&mut self) -> Vec<News> {
        self.news.try_iter().collect()
    }

    /// Whether it is still going.
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Ends it. What it had finished stays, and a later setup carries on from there.
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_lines(from: Option<impl std::io::Read + Send + 'static>, to: Sender<News>, reports: bool) {
    let Some(from) = from else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(from).lines().map_while(Result::ok) {
            if to.send(if reports { read_line(&line) } else { News::Said(line) }).is_err() {
                return;
            }
        }
    });
}

/// Makes sense of one line of the exporter's report.
fn read_line(line: &str) -> News {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return News::Said(line.to_string()) };
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    match v["type"].as_str().unwrap_or_default() {
        "plan" => serde_json::from_value(v["steps"].clone()).map_or_else(|_| News::Said(line.into()), News::Plan),
        "progress" => News::Doing {
            step: text("step"),
            index: v["index"].as_u64().unwrap_or(0) as u32,
            of: v["of"].as_u64().unwrap_or(0) as u32,
            overall: v["overall"].as_f64().unwrap_or(0.0) as f32,
            text: text("text"),
        },
        "warning" => News::Warning { text: text("text") },
        "error" => News::Failed { code: text("code"), text: text("text") },
        "done" => News::Done { seconds: v["seconds"].as_u64().unwrap_or(0), out: PathBuf::from(text("out")) },
        _ => News::Said(line.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reports_are_understood() {
        let plan = r#"{"v":1,"type":"plan","steps":[{"id":"verify","label":"Checking your files","weight":20}]}"#;
        let News::Plan(steps) = read_line(plan) else { panic!("a plan") };
        assert_eq!((steps.len(), steps[0].label.as_str()), (1, "Checking your files"));

        let line = r#"{"v":1,"type":"progress","step":"compile","index":5,"of":6,"overall":0.75,"text":"Building"}"#;
        let News::Doing { step, index, of, overall, text } = read_line(line) else { panic!("progress") };
        assert_eq!((step.as_str(), index, of, overall, text.as_str()), ("compile", 5, 6, 0.75, "Building"));

        let News::Done { seconds, out } = read_line(r#"{"v":1,"type":"done","seconds":42,"out":"Game"}"#) else {
            panic!("done")
        };
        assert_eq!((seconds, out), (42, PathBuf::from("Game")));

        let line = r#"{"v":1,"type":"error","step":"verify","code":"nokey","text":"the keys are not right"}"#;
        let News::Failed { code, text } = read_line(line) else { panic!("an error") };
        assert_eq!((code.as_str(), text.as_str()), ("nokey", "the keys are not right"));
    }

    #[test]
    fn a_line_we_do_not_know_is_kept_as_it_is() {
        for line in ["not json at all", r#"{"v":2,"type":"something new"}"#] {
            let News::Said(kept) = read_line(line) else { panic!("{line}") };
            assert_eq!(kept, line);
        }
    }
}
