// SPDX-License-Identifier: MIT
//! `netplay.h`, version 1, field by field: what each means is written in that header. It is neutral: any network can have
//! a plugin for it, and any game can take one.

// Not everything in it is used here.
#![allow(dead_code)]

use std::ffi::{c_char, c_int, c_void};

pub const VERSION: u32 = 1;
pub const ROOMS: u32 = 1;
pub const SERVER: u32 = 2;

pub const UNREACHABLE: u32 = 1;
pub const REFUSED: u32 = 2;
pub const FULL: u32 = 3;
pub const OTHER_VERSION: u32 = 4;
pub const GONE: u32 = 5;

pub const PASS: c_int = 0;
pub const TAKEN: c_int = 1;
pub const REPLACED: c_int = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetplayAddress {
    pub ip: [u8; 4],
    pub port: u16,
    pub zero: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetplayRoom {
    pub size: u32,
    pub players: u32,
    pub max_players: u32,
    pub hidden: u32,
    pub name: *const c_char,
    pub data: *const u8,
    pub data_size: u32,
    pub host: NetplayAddress,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetplayPlayer {
    pub size: u32,
    pub proven: u32,
    pub name: [u8; 48],
    pub id: [u8; 64],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetplayServer {
    pub size: u32,
    pub ready: u32,
    pub address: [u8; 256],
    pub pass: [u8; 1024],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetplayScore {
    pub size: u32,
    pub place: u32,
    pub score: i64,
    pub also: [i64; 4],
    pub when: i64,
    pub name: [u8; 48],
    pub id: [u8; 64],
    pub info: [u8; 64],
    pub info_size: u32,
    pub me: u32,
}

impl NetplayScore {
    pub fn new(score: i64, also: i64) -> NetplayScore {
        NetplayScore {
            size: size_of::<NetplayScore>() as u32,
            place: 0,
            score,
            also: [also, 0, 0, 0],
            when: 0,
            name: [0; 48],
            id: [0; 64],
            info: [0; 64],
            info_size: 0,
            me: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NetplayGame {
    pub size: u32,
    pub version: u32,
    pub ctx: *mut c_void,
    pub id: *const c_char,
    pub build: *const c_char,
    pub shape: u32,
    pub max_players: u32,
    pub data_folder: *const c_char,
    pub log: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub player_changed: Option<unsafe extern "C" fn(*mut c_void)>,
    pub rooms_found: Option<unsafe extern "C" fn(*mut c_void, u32, *const NetplayRoom, u32)>,
    pub join_room: Option<unsafe extern "C" fn(*mut c_void, *const NetplayRoom)>,
    pub join_failed: Option<unsafe extern "C" fn(*mut c_void, NetplayAddress, u32)>,
    pub send: Option<unsafe extern "C" fn(*mut c_void, *const u8, u32, NetplayAddress) -> c_int>,
    pub join_server: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub scores_found: Option<unsafe extern "C" fn(*mut c_void, u32, *const NetplayScore, u32, u32)>,
    pub counted: Option<unsafe extern "C" fn(*mut c_void, *const c_char, c_int)>,
}

pub type Inbound =
    unsafe extern "C" fn(*mut c_void, *const u8, u32, *mut NetplayAddress, *mut u8, u32, *mut u32) -> c_int;

#[repr(C)]
pub struct NetplayProvider {
    pub size: u32,
    pub version: u32,
    pub user: *mut c_void,
    pub name: *const c_char,
    pub start: Option<unsafe extern "C" fn(*mut c_void, u16)>,
    pub stop: Option<unsafe extern "C" fn(*mut c_void)>,
    pub tick: Option<unsafe extern "C" fn(*mut c_void)>,
    pub player: Option<unsafe extern "C" fn(*mut c_void, *mut NetplayPlayer) -> c_int>,
    pub open_page: Option<unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int>,
    pub search: Option<unsafe extern "C" fn(*mut c_void, u32) -> c_int>,
    pub hosting: Option<unsafe extern "C" fn(*mut c_void, *const NetplayRoom)>,
    pub admit: Option<unsafe extern "C" fn(*mut c_void, NetplayAddress, *mut NetplayPlayer) -> c_int>,
    pub left: Option<unsafe extern "C" fn(*mut c_void, NetplayAddress, c_int)>,
    pub inbound: Option<Inbound>,
    pub outbound: Option<unsafe extern "C" fn(*mut c_void, *const u8, u32, NetplayAddress) -> c_int>,
    pub server: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut NetplayServer)>,
    pub playing_on: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
    pub report: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const NetplayScore, u32)>,
    pub scores: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_char, u32, u32, u32) -> c_int>,
}

// As a C compiler lays them out.
const _: () = {
    assert!(size_of::<NetplayRoom>() == 48 && size_of::<NetplayPlayer>() == 120);
    assert!(size_of::<NetplayGame>() == 120 && size_of::<NetplayProvider>() == 144);
    assert!(size_of::<NetplayScore>() == 240);
};
