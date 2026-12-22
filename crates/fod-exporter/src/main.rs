//! `fod-exporter`: turns the player's own copy into a folder Friends of Duty runs from.

use clap::{Parser, Subcommand};
use fod_exporter::build::{self, Options};
use fod_exporter::report::{self, Format};
use fod_exporter::uo;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Sets up Friends of Duty from your own copy of Call of Duty Classic (NPUB30065).")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Do the whole setup, or continue one that was stopped
    Build {
        /// The game's package
        #[arg(long)]
        pkg: PathBuf,
        /// The small package that unlocks the full game
        #[arg(long)]
        unlock: Option<PathBuf>,
        /// A licence file; give it more than once for several
        #[arg(long = "rap", required = true)]
        raps: Vec<PathBuf>,
        /// The console keys (docs/KEYS.md)
        #[arg(long)]
        keys: PathBuf,
        /// The folder of your Call of Duty for the PC, to add its United Offensive too
        #[arg(long)]
        uo: Option<PathBuf>,
        /// Where the result goes
        #[arg(long)]
        out: PathBuf,
        /// How to report progress on stdout [default: what the launcher that started this reads, else text]
        #[arg(long)]
        progress: Option<Format>,
    },
    /// Add United Offensive to a finished setup, from your Call of Duty for the PC
    Uo {
        /// The folder of your Call of Duty for the PC
        #[arg(long)]
        from: PathBuf,
        /// The setup to add it to
        #[arg(long)]
        out: PathBuf,
        /// As for `build`
        #[arg(long)]
        progress: Option<Format>,
    },
    /// Show the steps of a setup and their weights
    Plan {
        /// With the steps that add United Offensive
        #[arg(long)]
        uo: bool,
        #[arg(long)]
        json: bool,
    },
    /// Show how far the setup in a folder is, while it runs or after
    Status {
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Read every file of a finished setup again and check it
    Verify {
        #[arg(long)]
        out: PathBuf,
    },
    /// Remove the work files a finished setup does not need
    Clean {
        #[arg(long)]
        out: PathBuf,
    },
}

fn main() -> ExitCode {
    let format = |asked| Format::choose(asked, std::env::var("RECOMPLAUNCHER").ok().as_deref());
    let exit = match Cli::parse().command {
        Command::Build { pkg, unlock, raps, keys, uo, out, progress } => {
            let format = format(progress);
            build::run(&Options { pkg, unlock, raps, keys, uo, out, format }, Box::new(std::io::stdout()))
        }
        Command::Uo { from, out, progress } => uo::run(&from, &out, format(progress), Box::new(std::io::stdout())),
        Command::Plan { json, uo } => {
            let more: &[report::Step] = if uo { &report::UO } else { &[] };
            let steps = [&report::GAME, more].concat();
            if json {
                println!("{}", report::plan(&steps));
            } else {
                steps.iter().for_each(|s| println!("{:<9} {:>3}  {}", s.id, s.weight, s.label));
            }
            0
        }
        Command::Status { out, json } => {
            let s = build::status(&out);
            if json {
                println!("{}", serde_json::to_string(&s).unwrap_or_default());
            } else {
                println!("{} {:.0}% {}", s.state, s.overall * 100.0, s.text);
            }
            0
        }
        Command::Verify { out } => match build::check(&out) {
            Ok(wrong) if wrong.is_empty() => {
                println!("every file is right");
                0
            }
            Ok(wrong) => {
                wrong.iter().for_each(|w| println!("missing or changed: {w}"));
                12
            }
            Err(e) => {
                eprintln!("error: {}", e.text);
                e.exit
            }
        },
        Command::Clean { out } => match build::clean(&out) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("error: {}", e.text);
                e.exit
            }
        },
    };
    ExitCode::from(exit)
}
