//! Where the events come from: hooks before the functions of the game that do what an event tells of. Only what some
//! mod wants to know is hooked.

mod client;
mod server;

use crate::state::Live;
use fod_plugin::abi::EventKind;
use fod_runtime::calls;
use fod_runtime::guest::{read, write};
use fod_runtime::hooks::{Call, Request};

pub use client::{WORD, held, open_menus, turn};
pub use server::{command, muzzle, name_weapon, named_weapon, set_speed};

/// The hooks for everything that `live` wants.
pub fn all(live: &Live) -> Vec<Request> {
    let mut put = Put { live, out: Vec::new() };
    server::hooks(&mut put);
    client::hooks(&mut put);
    put.out
}

struct Put<'a> {
    live: &'a Live,
    out: Vec<Request>,
}

impl Put<'_> {
    fn on(&mut self, kinds: &[EventKind], function: u32, work: impl Fn(&mut Call) + Send + Sync + 'static) {
        if kinds.iter().any(|&k| self.live.wants(k)) {
            self.out.push(hook(function, 0, work));
        }
    }
}

/// A hook that works on the game's main thread only, as everything of the ABI does.
pub fn hook(function: u32, priority: i32, work: impl Fn(&mut Call) + Send + Sync + 'static) -> Request {
    let handler = move |c: &mut Call| if calls::is_main() { work(c) } else { c.next() };
    Request { function, priority, handler: Box::new(handler) }
}

/// What a function of the game was given, by the console's rules: each argument has a place, and the first eight places
/// are registers.
pub trait Given {
    /// An address or a number without a sign.
    fn whole(&mut self, n: u32) -> u32;
    fn set_whole(&mut self, n: u32, value: u32);
    fn int(&mut self, n: u32) -> i32;
    fn set_int(&mut self, n: u32, value: i32);
    /// Those with a fraction are counted for themselves.
    fn real(&mut self, n: u32) -> f32;
    fn set_real(&mut self, n: u32, value: f32);
    /// What the function gives.
    fn result(&mut self) -> u32;
    fn give(&mut self, value: u32);
}

/// Where the ninth argument is, above the stack pointer the function was called with.
const NINTH: u32 = 0x70;

impl Given for Call {
    fn whole(&mut self, n: u32) -> u32 {
        let c = self.cpu();
        if n < 8 { c.gpr[3 + n as usize] as u32 } else { read(c.gpr[1] as u32 + NINTH + (n - 8) * 8 + 4) }
    }
    fn set_whole(&mut self, n: u32, value: u32) {
        let c = self.cpu();
        if n < 8 {
            c.gpr[3 + n as usize] = value.into();
        } else {
            write(c.gpr[1] as u32 + NINTH + (n - 8) * 8, u64::from(value));
        }
    }
    fn int(&mut self, n: u32) -> i32 {
        self.whole(n) as i32
    }
    fn set_int(&mut self, n: u32, value: i32) {
        self.set_whole(n, value as u32);
        if n < 8 {
            // As the console's compiler leaves it in a register.
            self.cpu().gpr[3 + n as usize] = i64::from(value) as u64;
        }
    }
    fn real(&mut self, n: u32) -> f32 {
        self.cpu().fpr[1 + n as usize] as f32
    }
    fn set_real(&mut self, n: u32, value: f32) {
        self.cpu().fpr[1 + n as usize] = value.into();
    }
    fn result(&mut self) -> u32 {
        self.cpu().gpr[3] as u32
    }
    fn give(&mut self, value: u32) {
        self.cpu().gpr[3] = value.into();
    }
}
