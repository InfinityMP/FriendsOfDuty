//! Two programs that meet through Beholder as two games would, on one computer or two: one keeps a room, the other
//! finds it, gets a path to it, says hello with a token, and the two talk on the encrypted line, long datagrams and
//! all. No game and no Infinity account are needed: the host is also a made-up Identity Provider.
//!
//! ```text
//! beholder   (BEHOLDER_GAMES: a games.toml that has friendsofduty; BEHOLDER_BIND: 127.0.0.1:7100)
//! cargo run -p fod-infinity --example meet -- host http://127.0.0.1:7100
//!     ... identity at http://127.0.0.1:NNNN
//! cargo run -p fod-infinity --example meet -- join http://127.0.0.1:7100 http://127.0.0.1:NNNN
//! ```
//!
//! `BEHOLDER_FORCE_RELAY=1` for the joiner sends it through Beholder's relay; `MEET_BIND` is the address the two bind
//! (`0.0.0.0:0` unless said). Beholder's key is kept in `MEET_FOLDER` (else a folder in the system's temporary one).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use ed25519_dalek::{Signer, SigningKey};
use fod_infinity::account::{Account, Lookup, Secret};
use fod_infinity::beholder::{self, News};
use fod_infinity::http::Http;
use fod_infinity::identity::Session;
use fod_infinity::online::{Online, Outside};
use fod_infinity::token::Keyring;
use fod_plugin::rooms::{Address, Inbound, Provider, Room};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, SocketAddrV4, TcpListener, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VERSION: &str = "0.0.0+meet";
const BUILD: [u8; 32] = [0x4D; 32];
const LONG: usize = 3000;

#[derive(Default)]
struct Told {
    found: Vec<(Room, Address)>,
    unreachable: Option<bool>,
}

/// The world outside: a socket of our own in place of the game's, and Beholder's library.
struct Wire {
    socket: UdpSocket,
    folder: std::path::PathBuf,
    url: String,
    told: Mutex<Told>,
}

fn address(a: SocketAddrV4) -> Address {
    Address { ip: a.ip().octets(), port: a.port() }
}

impl Outside for Wire {
    fn start(&self) {
        assert!(beholder::start(&self.folder, &self.url), "Beholder's library did not start");
    }
    fn send(&self, data: &[u8], to: SocketAddrV4) {
        let _ = self.socket.send_to(data, to);
    }
    fn found(&self, _: u32, rooms: &[(Room, Address)]) {
        self.told.lock().unwrap().found = rooms.to_vec();
    }
    fn chosen(&self, _: u32, room: &Room, at: Address) {
        self.told.lock().unwrap().found = vec![(room.clone(), at)];
    }
    fn unreachable(&self, _: Address, refused: bool) {
        self.told.lock().unwrap().unreachable = Some(refused);
    }
    fn host(&self, name: &str, capacity: u32, meta: &str, port: u16) -> bool {
        beholder::host(fod_infinity::GAME, name, VERSION, capacity, meta, port)
    }
    fn update(&self, players: u32, meta: Option<&str>) {
        beholder::update(players, meta);
    }
    fn unhost(&self) {
        beholder::unhost();
    }
    fn join(&self, room: &str, name: &str, port: u16) -> bool {
        beholder::join(fod_infinity::GAME, room, VERSION, name, port)
    }
    fn refresh(&self) {
        beholder::refresh(fod_infinity::GAME);
    }
    fn heard(&self, data: &[u8], from: SocketAddrV4) -> bool {
        beholder::heard(data, from.into())
    }
    fn news(&self) -> Vec<News> {
        beholder::to_send(|data, to| {
            let _ = self.socket.send_to(data, to);
        });
        let news = beholder::news();
        for n in &news {
            match n {
                News::Rooms(json) => println!("rooms: {json}"),
                other => println!("beholder: {other:?}"),
            }
        }
        news
    }
}

fn unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A made-up Identity Provider on this computer: anybody signs in, and gets tokens in their name.
fn identity() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port for the Identity Provider");
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    let (key, iss) = (Arc::new(SigningKey::from_bytes(&seed)), url.clone());
    std::thread::spawn(move || {
        for c in listener.incoming().flatten() {
            let (key, iss) = (key.clone(), iss.clone());
            std::thread::spawn(move || serve(c, &key, &iss));
        }
    });
    url
}

fn serve(c: std::net::TcpStream, key: &SigningKey, iss: &str) {
    let mut r = BufReader::new(c.try_clone().unwrap());
    let mut c = c;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let (mut head, mut length) = (String::new(), 0);
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                length = v.trim().parse().unwrap_or(0);
            }
            head.push_str(&h);
        }
        let mut body = vec![0; length];
        if r.read_exact(&mut body).is_err() {
            return;
        }
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        let path = line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
        let (status, answer) = match path.as_str() {
            "POST /identity/v1/presence" => {
                let name = body["name"].as_str().unwrap_or_default();
                (200, json!({"token": format!("t-{name}"), "name": name}))
            }
            "POST /identity/v1/tokens" => {
                let name = head.lines().find_map(|h| h.split_once("Bearer t-")).map_or("", |(_, n)| n.trim());
                let now = unix();
                let claims = json!({"v": 1, "iss": iss, "kid": "k1", "sub": name.to_lowercase(), "uid": name,
                    "name": name, "aud": body["aud"], "iat": now, "exp": now + 600});
                let input = format!("nplnid1.{}", B64.encode(claims.to_string()));
                let token = format!("{input}.{}", B64.encode(key.sign(input.as_bytes()).to_bytes()));
                (200, json!({"token": token, "name": name}))
            }
            "GET /identity/v1/keys" => {
                (200, json!({"keys": [{"kid": "k1", "publicKey": B64.encode(key.verifying_key().as_bytes())}]}))
            }
            _ => (204, Value::Null),
        };
        println!("identity: {path} -> {status}");
        let text = if status == 204 { String::new() } else { answer.to_string() };
        let _ = write!(c, "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{text}", text.len());
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (role, url) = (args.first().map(String::as_str), args.get(1).cloned().unwrap_or_default());
    let identity = match role {
        Some("host") => identity(),
        Some("join") if args.len() == 3 => args[2].clone(),
        _ => {
            eprintln!("meet host <beholder> | meet join <beholder> <identity>");
            std::process::exit(2);
        }
    };
    let role = role.unwrap_or_default();
    println!("identity at {identity}");
    let name = if role == "host" { "Host" } else { "Ann" };
    let folder = std::env::var_os("MEET_FOLDER")
        .map_or_else(|| std::env::temp_dir().join("fod-infinity-meet"), std::path::PathBuf::from)
        .join(role);
    std::fs::create_dir_all(&folder).unwrap();
    // `MEET_BIND=127.0.0.1:0` keeps it on this computer: with a relay on this computer too, the joiner goes through it.
    let bind = std::env::var("MEET_BIND").unwrap_or_else(|_| "0.0.0.0:0".into());
    let socket = UdpSocket::bind(bind.as_str()).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
    let port = socket.local_addr().unwrap().port();
    let wire = Arc::new(Wire { socket: socket.try_clone().unwrap(), folder, url, told: Mutex::default() });
    let who = move || Lookup::SignedIn(Account { name: name.into(), secret: Secret::new("123456") });
    let session = Arc::new(Session::with_reader(Http::default(), &identity, Box::new(who)));
    let ring = Keyring::new(&identity);
    let online = Online::new(name, BUILD, fod_infinity::listing::CLASSIC, wire.clone(), session, ring, None);
    online.start(port);
    println!("{role} on port {port}");

    let long: Vec<u8> = (0..LONG).map(|n| (n * 7) as u8).collect();
    let (end, mut asked, mut door) = (Instant::now() + Duration::from_secs(90), Instant::now(), None);
    if role == "host" {
        let room = Room { id: 0x1234_5678, owner: name.into(), players: 1, max: 8, flags: 0, rest: vec![0; 300] };
        online.keeping(Some(room));
    }
    let mut buffer = vec![0u8; 65536];
    loop {
        assert!(Instant::now() < end, "they did not meet in time");
        let mut given = Vec::new();
        if let Ok((n, SocketAddr::V4(from))) = socket.recv_from(&mut buffer)
            && let Inbound::Give(d, at) = online.inbound(&buffer[..n], address(from))
        {
            given.push((d, at));
        }
        online.tick();
        for (d, at) in given {
            println!("the game was given {} bytes from {:?}", d.len(), at.ip);
            match (role, d.as_slice()) {
                ("host", b"JOIN Ann") => {
                    assert!(online.admit(at, "Ann"), "Ann's name is hers");
                    online.outbound(b"WELCOME", at);
                    online.outbound(&long, at);
                }
                ("host", b"THANKS") => {
                    online.keeping(None);
                    for _ in 0..50 {
                        online.tick();
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    println!("MET: the host heard all it should");
                    return;
                }
                ("join", b"WELCOME") => println!("welcomed"),
                ("join", got) if got == long.as_slice() => {
                    online.outbound(b"THANKS", at);
                    println!("MET: the joiner heard all it should");
                    std::thread::sleep(Duration::from_millis(200));
                    return;
                }
                _ => println!("unexpected: {:?}", String::from_utf8_lossy(&d)),
            }
        }
        if role != "join" {
            continue;
        }
        if let Some(refused) = wire.told.lock().unwrap().unreachable.take() {
            panic!("the room could not be reached (refused: {refused})");
        }
        if door.is_none() {
            let found = std::mem::take(&mut wire.told.lock().unwrap().found);
            if let Some((room, at)) = found.into_iter().next() {
                println!("found {room:?}");
                door = Some(at);
                online.outbound(b"JOIN Ann", at);
            } else if asked.elapsed() > Duration::from_secs(2) || asked == end - Duration::from_secs(90) {
                asked = Instant::now();
                online.search(1);
            }
        }
    }
}
