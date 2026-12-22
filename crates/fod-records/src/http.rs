//! The requests, their tokens and their limits.
//!
//! Adapted from Overbright's `ob-records` (GPL-3.0-or-later).

use crate::matches::{self, Board, Line, Matches, Refusal, Verdict};
use crate::store::{MOST_GAINED, Row, Store};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use fod_infinity::http::{Http, Method, QUICK};
use fod_infinity::token::Keyring;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const KEYS_EVERY: Duration = Duration::from_secs(1800);
/// The least time between two fetches of the keys.
const KEYS_GAP: Duration = Duration::from_secs(30);
/// Records a player may send at once, and how long one takes to come back.
const BURST: f64 = 10.0;
const REFILL: Duration = Duration::from_secs(6);
/// The boards there are: 0 is the game's own.
const BOARDS: u32 = 4;
/// The most rows or names asked at once.
const MOST_ROWS: u32 = 100;
/// How often matches are looked at, to decide those whose time has come.
const DECIDE_EVERY: Duration = Duration::from_secs(1);

pub fn unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub struct App {
    store: Mutex<Store>,
    keys: Keyring,
    /// This server's public address: what the tokens are for.
    url: String,
    buckets: Mutex<HashMap<String, (f64, Instant)>>,
    matches: Mutex<Matches>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct No(StatusCode, &'static str);

impl IntoResponse for No {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": {"code": self.1}}))).into_response()
    }
}

impl From<rusqlite::Error> for No {
    fn from(e: rusqlite::Error) -> No {
        log::error!("store: {e}");
        No(StatusCode::INTERNAL_SERVER_ERROR, "STORE")
    }
}

impl App {
    pub fn new(store: Store, url: &str, identity: &str) -> Arc<App> {
        Arc::new(App {
            store: Mutex::new(store),
            keys: Keyring::new(identity),
            url: url.trim().trim_end_matches('/').into(),
            buckets: Mutex::default(),
            matches: Mutex::default(),
        })
    }

    /// The Identity Provider's keys, as it gives them: for tests.
    pub fn take_keys(&self, answer: &serde_json::Value) -> Result<(), String> {
        self.keys.fill(answer)
    }

    /// Keeps the Identity Provider's keys fresh, on a thread of its own.
    pub fn watch_keys(self: &Arc<App>, identity: &str) {
        let (app, url) = (Arc::downgrade(self), format!("{}/identity/v1/keys", identity.trim_end_matches('/')));
        std::thread::spawn(move || {
            let http = Http::default();
            while let Some(app) = app.upgrade() {
                let r = http.send(Method::Get, &url, &[], None, QUICK);
                let r = r.and_then(|r| if r.ok() { app.keys.fill(&r.body) } else { Err(r.code()) });
                if let Err(e) = &r {
                    log::warn!("the Identity Provider's keys: {e}");
                }
                drop(app);
                std::thread::sleep(if r.is_ok() { KEYS_EVERY } else { KEYS_GAP });
            }
        });
    }

    fn allowed(&self, who: &str) -> bool {
        let mut b = lock(&self.buckets);
        let now = Instant::now();
        let grown = |(left, at): (f64, Instant)| (left + (now - at).as_secs_f64() / REFILL.as_secs_f64()).min(BURST);
        if b.len() > 10_000 {
            b.retain(|_, v| grown(*v) < BURST);
        }
        let left = b.get(who).map_or(BURST, |v| grown(*v));
        b.insert(who.into(), (left - if left >= 1.0 { 1.0 } else { 0.0 }, now));
        left >= 1.0
    }

    /// The player a request's token names.
    fn who(&self, h: &HeaderMap) -> Result<String, No> {
        let token = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
        let token = token.ok_or(No(StatusCode::UNAUTHORIZED, "TOKEN_REQUIRED"))?;
        match self.keys.check(token, &self.url, unix()) {
            Ok(p) => Ok(p.name),
            Err(why) => {
                log::info!("token refused: {why:?}");
                Err(No(StatusCode::UNAUTHORIZED, "TOKEN_INVALID"))
            }
        }
    }

    pub fn router(self: Arc<App>) -> Router {
        Router::new()
            .route("/v1/matches", post(report))
            .route("/v1/matches/{id}", get(verdict))
            .route("/v1/players/{name}", get(player))
            .route("/v1/boards/month", get(month))
            .route("/v1/boards/{board}", get(range))
            .route("/v1/boards/{board}/players", get(players))
            .route("/v1/health", get(|| async { Json(json!({"ok": true, "version": env!("CARGO_PKG_VERSION")})) }))
            .with_state(self)
    }
}

/// Serves `app` on `l` until `stop`. Blocks.
pub fn serve(
    app: Arc<App>,
    l: std::net::TcpListener,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    rt.block_on(async {
        l.set_nonblocking(true)?;
        let deciding = tokio::spawn(decide_every(app.clone()));
        let service = app.router().into_make_service_with_connect_info::<SocketAddr>();
        let served = axum::serve(tokio::net::TcpListener::from_std(l)?, service).with_graceful_shutdown(stop).await;
        deciding.abort();
        served
    })
}

/// Decides the matches whose time has come, and writes down the lines that count.
async fn decide_every(app: Arc<App>) {
    let mut every = tokio::time::interval(DECIDE_EVERY);
    loop {
        every.tick().await;
        let due = lock(&app.matches).due(Instant::now());
        for d in due {
            let (board, counted) = (d.board, d.counted);
            let written = with_store(app.clone(), move |s| {
                let mut verdicts = HashMap::new();
                for (key, l) in &counted {
                    // A line that cannot be written does not count either.
                    let verdict = match s.add(board, &l.name, l.kills, l.deaths, unix()) {
                        Ok(_) => Verdict::Counted { kills: l.kills, deaths: l.deaths, rank: 0 },
                        Err(e) => {
                            log::error!("store: {e}");
                            Verdict::Refused
                        }
                    };
                    verdicts.insert(key.clone(), verdict);
                }
                // The ranks once the whole match is written.
                let names: Vec<String> = counted.keys().cloned().collect();
                for (key, row) in names.iter().zip(s.players(board, &names)?) {
                    if let (Some(Verdict::Counted { rank, .. }), Some(row)) = (verdicts.get_mut(key), row) {
                        *rank = row.rank;
                    }
                }
                Ok(verdicts)
            })
            .await;
            let mut verdicts = written.unwrap_or_default();
            for key in d.refused {
                verdicts.insert(key, Verdict::Refused);
            }
            log::info!("a match decided: {} of its lines count", verdicts.values().filter(|v| counts(v)).count());
            lock(&app.matches).decided(&d.id, verdicts, Instant::now());
        }
    }
}

fn counts(v: &Verdict) -> bool {
    matches!(v, Verdict::Counted { .. })
}

/// The store's work, off the threads that serve connections.
async fn with_store<T: Send + 'static>(
    app: Arc<App>,
    f: impl FnOnce(&mut Store) -> crate::store::Result<T> + Send + 'static,
) -> Result<T, No> {
    let done = tokio::task::spawn_blocking(move || f(&mut lock(&app.store))).await;
    Ok(done.map_err(|_| No(StatusCode::INTERNAL_SERVER_ERROR, "STORE"))??)
}

fn board(n: u32) -> Result<u32, No> {
    if n < BOARDS { Ok(n) } else { Err(No(StatusCode::NOT_FOUND, "NO_BOARD")) }
}

#[derive(Deserialize)]
struct ScoreLine {
    name: String,
    kills: u64,
    deaths: u64,
}

/// A player's report of a match: its id, made by the host's game, and its whole final scoreboard.
#[derive(Deserialize)]
struct Report {
    #[serde(rename = "match")]
    id: String,
    #[serde(default)]
    board: u32,
    lines: Vec<ScoreLine>,
}

/// 32 hexadecimal digits in lower case.
fn match_id(id: &str) -> Result<&str, No> {
    let good = id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if good { Ok(id) } else { Err(No(StatusCode::BAD_REQUEST, "MATCH")) }
}

fn answer(v: &Verdict) -> Response {
    Json(match v {
        Verdict::Waiting => json!({"state": "waiting"}),
        Verdict::Counted { kills, deaths, rank } => {
            json!({"state": "counted", "kills": kills, "deaths": deaths, "rank": rank})
        }
        Verdict::Refused => json!({"state": "refused"}),
    })
    .into_response()
}

/// `{"match": "<32 hex digits>", "board": 0, "lines": [{"name": "Ann", "kills": 3, "deaths": 2}, ...]}`: the
/// sender's own line must be on it.
async fn report(State(app): State<Arc<App>>, head: HeaderMap, body: axum::body::Bytes) -> Result<Response, No> {
    let who = app.who(&head)?;
    if !app.allowed(&who.to_lowercase()) {
        let wait = [(header::RETRY_AFTER, "10")];
        return Ok((wait, No(StatusCode::TOO_MANY_REQUESTS, "RATE_LIMITED")).into_response());
    }
    let r: Report = serde_json::from_slice(&body).map_err(|_| No(StatusCode::BAD_REQUEST, "BODY"))?;
    let (id, b) = (match_id(&r.id)?, board(r.board)?);
    if r.lines.is_empty() || r.lines.len() > matches::MOST_LINES {
        return Err(No(StatusCode::BAD_REQUEST, "LINES"));
    }
    let mut lines = Board::new();
    for l in r.lines {
        if !fod_infinity::account::name_ok(&l.name) {
            return Err(No(StatusCode::BAD_REQUEST, "LINES"));
        }
        if l.kills > MOST_GAINED || l.deaths > MOST_GAINED {
            return Err(No(StatusCode::BAD_REQUEST, "TOO_MUCH"));
        }
        let line = Line { name: l.name.clone(), kills: l.kills, deaths: l.deaths };
        if lines.insert(l.name.to_lowercase(), line).is_some() {
            return Err(No(StatusCode::BAD_REQUEST, "LINES"));
        }
    }
    if !lines.contains_key(&who.to_lowercase()) {
        return Err(No(StatusCode::BAD_REQUEST, "NOT_IN_MATCH"));
    }
    match lock(&app.matches).report(id, b, &who, lines, Instant::now()) {
        Ok(v) => Ok(answer(&v)),
        Err(Refusal::OtherBoard) => Err(No(StatusCode::BAD_REQUEST, "OTHER_BOARD")),
        Err(Refusal::Busy) => {
            let wait = [(header::RETRY_AFTER, "30")];
            Ok((wait, No(StatusCode::SERVICE_UNAVAILABLE, "BUSY")).into_response())
        }
    }
}

/// What became of the asker's line in a match: waiting, counted (with what it gave, and the rank now) or refused.
async fn verdict(State(app): State<Arc<App>>, Path(id): Path<String>, head: HeaderMap) -> Result<Response, No> {
    let who = app.who(&head)?;
    let v = lock(&app.matches).verdict(match_id(&id)?, &who);
    v.map(|v| answer(&v)).ok_or(No(StatusCode::NOT_FOUND, "NO_MATCH"))
}

fn number(q: &HashMap<String, String>, k: &str, otherwise: u32) -> u32 {
    q.get(k).and_then(|v| v.parse().ok()).unwrap_or(otherwise)
}

fn rows(rows: Vec<Option<Row>>, total: u32) -> Response {
    Json(json!({"rows": rows, "total": total})).into_response()
}

/// `?first=1&count=10`.
async fn range(
    State(app): State<Arc<App>>,
    Path(n): Path<u32>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Response, No> {
    let b = board(n)?;
    let (first, count) = (number(&q, "first", 1).max(1), number(&q, "count", 10).clamp(1, MOST_ROWS));
    let (list, total) = with_store(app, move |s| Ok((s.range(b, first, count)?, s.total(b)?))).await?;
    Ok(rows(list.into_iter().map(Some).collect(), total))
}

/// `?names=a,b,c`: a row for each, in that order, null for one with none.
async fn players(
    State(app): State<Arc<App>>,
    Path(n): Path<u32>,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Response, No> {
    let b = board(n)?;
    let names: Vec<String> =
        q.get("names").map_or("", String::as_str).split(',').map(str::trim).map(String::from).collect();
    if names.len() > MOST_ROWS as usize || names.iter().any(|n| n.is_empty() || n.len() > 32) {
        return Err(No(StatusCode::BAD_REQUEST, "NAMES"));
    }
    let (list, total) = with_store(app, move |s| Ok((s.players(b, &names)?, s.total(b)?))).await?;
    Ok(rows(list, total))
}

/// `?last=1`: last month's; `?limit=25`.
async fn month(State(app): State<Arc<App>>, Query(q): Query<HashMap<String, String>>) -> Result<Response, No> {
    let (back, limit) = (u32::from(q.get("last").is_some_and(|v| v == "1")), number(&q, "limit", 25).clamp(1, 100));
    let lines = with_store(app, move |s| s.months(0, back, unix(), limit)).await?;
    Ok(Json(json!({"lines": lines})).into_response())
}

async fn player(State(app): State<Arc<App>>, Path(name): Path<String>) -> Result<Response, No> {
    if name.is_empty() || name.len() > 32 {
        return Err(No(StatusCode::NOT_FOUND, "NO_PLAYER"));
    }
    let p = with_store(app, move |s| s.player(0, &name, unix())).await?;
    p.map(|p| Json(p).into_response()).ok_or(No(StatusCode::NOT_FOUND, "NO_PLAYER"))
}
