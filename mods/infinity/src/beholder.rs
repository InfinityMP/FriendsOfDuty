//! Beholder's library, as Rust: rooms listed for everybody to find, and a path to a room's host through any router
//! (by punching through, or by Beholder's relay). Its functions may be called from any thread; it does its HTTPS on a
//! thread of its own, and sends what it has to on the game's socket, through us.

use beholder_client::{self as bh, BhEvent, SockaddrIn};
use std::ffi::{CStr, CString, c_char};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

/// What Beholder tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// Our room is listed, with this id.
    Hosting(String),
    HostError(String),
    /// A joiner got through, and will say hello from this address.
    Incoming(SocketAddrV4),
    /// The host of the room we join is at this address.
    Ready(SocketAddrV4, bool),
    JoinFailed(String),
    /// The list of rooms, as Beholder gave it.
    Rooms(String),
    RoomsFailed(String),
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

fn text(t: &[c_char]) -> String {
    // SAFETY: Beholder ends every text of an event with a zero, within its place.
    unsafe { CStr::from_ptr(t.as_ptr()) }.to_string_lossy().into_owned()
}

fn address(a: SockaddrIn) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::from(a.addr), u16::from_be(a.port))
}

/// Starts it, keeping its key in `folder`; `url`: Beholder's address. False if it could not start.
pub fn start(folder: &std::path::Path, url: &str) -> bool {
    let (folder, url) = (c(&folder.to_string_lossy()), c(url));
    // SAFETY: two texts that live until it returns.
    unsafe { bh::bh_init(folder.as_ptr(), url.as_ptr()) == 0 }
}

/// Lists our room. `meta`: a JSON object.
pub fn host(game: &str, name: &str, version: &str, capacity: u32, meta: &str, port: u16) -> bool {
    let (game, name, version, meta) = (c(game), c(name), c(version), c(meta));
    let capacity = capacity.min(i32::MAX as u32) as i32;
    // SAFETY: texts that live until it returns.
    unsafe {
        bh::bh_host_start(game.as_ptr(), name.as_ptr(), version.as_ptr(), capacity, meta.as_ptr(), port.into()) == 0
    }
}

/// The room changed: how many are in it, and, if they changed, its texts.
pub fn update(players: u32, meta: Option<&str>) {
    let meta = meta.map(c);
    // SAFETY: as above; a null text keeps the old ones.
    unsafe { bh::bh_host_update(players as i32, meta.as_ref().map_or(std::ptr::null(), |m| m.as_ptr())) }
}

/// Takes our room off the list.
pub fn unhost() {
    bh::bh_host_stop();
}

/// Asks for a path to the host of room `room`.
pub fn join(game: &str, room: &str, version: &str, name: &str, port: u16) -> bool {
    let (game, room, version, name) = (c(game), c(room), c(version), c(name));
    // SAFETY: texts that live until it returns.
    unsafe { bh::bh_join(game.as_ptr(), room.as_ptr(), version.as_ptr(), name.as_ptr(), port.into()) == 0 }
}

pub fn cancel_join() {
    bh::bh_cancel_join();
}

/// Asks for the list of rooms; `News::Rooms` brings it.
pub fn refresh(game: &str) {
    let game = c(game);
    // SAFETY: a text that lives until it returns.
    unsafe { bh::bh_rooms_refresh(game.as_ptr()) }
}

fn rooms() -> String {
    let mut out = vec![0u8; 64 * 1024];
    loop {
        let whole = bh::bh_rooms_get(out.as_mut_ptr().cast(), out.len() as i32).max(0) as usize;
        if whole < out.len() {
            out.truncate(whole);
            return String::from_utf8_lossy(&out).into_owned();
        }
        out.resize(whole + 1, 0);
    }
}

/// Whether a datagram that came to the game's socket is Beholder's: it takes it, and it is not the game's.
pub fn heard(data: &[u8], from: SocketAddr) -> bool {
    let SocketAddr::V4(from) = from else { return false };
    let from = SockaddrIn { family: 2, port: from.port().to_be(), addr: from.ip().octets(), zero: [0; 8] };
    let length = data.len().min(i32::MAX as usize) as i32;
    // SAFETY: the bytes and the address live until it returns.
    unsafe { bh::bh_on_packet(data.as_ptr(), length, &from) == 1 }
}

/// What Beholder has to send from the game's socket now.
pub fn to_send(mut send: impl FnMut(&[u8], SocketAddr)) {
    let mut buffer = [0u8; 2048];
    loop {
        let mut to = SockaddrIn::default();
        // SAFETY: a buffer of that size, and a place for the address.
        let n = unsafe { bh::bh_next_send(buffer.as_mut_ptr(), buffer.len() as i32, &mut to) };
        if n <= 0 {
            return;
        }
        send(&buffer[..n as usize], SocketAddr::V4(address(to)));
    }
}

/// What Beholder told since the last time.
pub fn news() -> Vec<News> {
    let mut out = Vec::new();
    loop {
        // SAFETY: an event is only numbers and arrays of bytes, for which zero is a value.
        let mut e: BhEvent = unsafe { std::mem::zeroed() };
        // SAFETY: a place for one event.
        if unsafe { bh::bh_poll_event(&mut e) } != 1 {
            return out;
        }
        out.push(match e.kind {
            bh::BH_EV_HOSTING => News::Hosting(text(&e.text)),
            bh::BH_EV_HOST_ERROR => News::HostError(text(&e.text)),
            bh::BH_EV_PEER_INCOMING => News::Incoming(address(e.addr)),
            bh::BH_EV_JOIN_READY => News::Ready(address(e.addr), text(&e.text) == "relay"),
            bh::BH_EV_JOIN_FAILED => News::JoinFailed(text(&e.text)),
            bh::BH_EV_ROOMS_UPDATED => News::Rooms(rooms()),
            bh::BH_EV_ROOMS_FAILED => News::RoomsFailed(text(&e.text)),
            _ => continue,
        });
    }
}
