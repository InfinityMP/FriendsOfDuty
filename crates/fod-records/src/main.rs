//! `fod-records`: Friends of Duty's leaderboards, as a program.

use fod_records::{App, store::Store};
use std::net::SocketAddr;
use std::path::PathBuf;

const USAGE: &str = "usage: fod-records --db FILE --url URL [--bind ADDR:PORT] [--identity URL]
       fod-records export NAME --db FILE     everything kept of a player, as JSON
       fod-records delete NAME --db FILE     forget a player
       fod-records backup TO --db FILE       a copy of the database, also while the server runs

  --db FILE          the one SQLite file (made if missing)
  --url URL          this server's public address, as the games are told it: players' tokens are for it
  --bind ADDR:PORT   where to listen for HTTP, behind your TLS proxy (default 127.0.0.1:7310)
  --identity URL     the Identity Provider whose accounts play here (default: Infinity's)";

fn fail(why: impl std::fmt::Display) -> ! {
    eprintln!("fod-records: {why}");
    std::process::exit(1)
}

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2)
}

#[derive(Default)]
struct Args {
    command: Option<(String, String)>,
    db: Option<PathBuf>,
    url: Option<String>,
    bind: Option<SocketAddr>,
    identity: Option<String>,
}

fn args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        let mut val = || it.next().unwrap_or_else(|| usage());
        match x.as_str() {
            "export" | "delete" | "backup" if a.command.is_none() => a.command = Some((x.clone(), val())),
            "--db" => a.db = Some(val().into()),
            "--url" => a.url = Some(val()),
            "--bind" => a.bind = Some(val().parse().unwrap_or_else(|_| usage())),
            "--identity" => a.identity = Some(val()),
            _ => usage(),
        }
    }
    a
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let a = args();
    let Some(db) = a.db else { usage() };
    if a.command.is_some() && !db.is_file() {
        fail(format!("{} is not there", db.display()));
    }
    let mut store = Store::open(&db).unwrap_or_else(|e| fail(format!("{}: {e}", db.display())));
    if let Some((what, arg)) = a.command {
        match what.as_str() {
            "export" => match store.export(&arg).unwrap_or_else(|e| fail(e)) {
                Some(v) => println!("{v:#}"),
                None => fail("no such player"),
            },
            "delete" if store.delete(&arg).unwrap_or_else(|e| fail(e)) => println!("{arg} is forgotten"),
            "delete" => fail("no such player"),
            _ if std::path::Path::new(&arg).exists() => fail(format!("{arg} is there already")),
            _ => store.backup(std::path::Path::new(&arg)).unwrap_or_else(|e| fail(e)),
        }
        return;
    }
    let Some(url) = a.url else { usage() };
    let identity = a.identity.unwrap_or_else(|| fod_infinity::IDENTITY.into());
    let app = App::new(store, &url, &identity);
    app.watch_keys(&identity);
    let bind = a.bind.unwrap_or(SocketAddr::from(([127, 0, 0, 1], 7310)));
    let l = std::net::TcpListener::bind(bind).unwrap_or_else(|e| fail(format!("{bind}: {e}")));
    log::info!("records of {url} in {}, on http://{bind}", db.display());
    if let Err(e) = fod_records::serve(app, l, stopped()) {
        fail(e);
    }
}

async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}
