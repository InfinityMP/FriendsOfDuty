//! Calling the game's functions from our side, with whatever they take.
//!
//! The game must be waiting for us: its thread is inside one of our functions, or a hook. Such a thread can be asked
//! for at any depth (`with`), so that whoever is called back need not carry its registers around.

use crate::game::{PARTS, PARTS_RUNNING};
use crate::guest::{bytes, read, write, write_text};
use crate::machine::machine;
use fod_ppu::cpu::Cpu;
use std::cell::Cell;

thread_local! {
    /// The registers of the game's thread that waits for us here.
    static WAITING: Cell<*mut Cpu> = const { Cell::new(std::ptr::null_mut()) };
    static MAIN: Cell<bool> = const { Cell::new(false) };
}

/// Whether this is the game's main thread, which runs the match, the menus and the console.
pub fn is_main() -> bool {
    MAIN.get()
}

pub(crate) fn set_main() {
    MAIN.set(true);
}

/// Runs `work` while `c` is the one that waits.
pub(crate) fn waiting<T>(c: *mut Cpu, work: impl FnOnce() -> T) -> T {
    let before = WAITING.replace(c);
    let result = work();
    WAITING.set(before);
    result
}

pub(crate) fn set_waiting(c: *mut Cpu) {
    WAITING.set(c);
}

/// Gives `work` a frame to call the game from. `None` on a thread that is not the game's.
pub fn with<T>(work: impl FnOnce(&mut Frame) -> T) -> Option<T> {
    let c = WAITING.get();
    // SAFETY: the thread's own registers, which nobody else uses while it waits. They are put back below.
    let c = unsafe { c.as_mut()? };
    Some(Frame::with(c, work))
}

/// What a function of the game is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    /// A whole number or an address.
    Int(u64),
    Float(f64),
}

impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Self::Int(v.into())
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Self {
        // As the console's compiler leaves it in a register.
        Self::Int(i64::from(v) as u64)
    }
}
impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Self::Float(v.into())
    }
}

/// Room for texts and vectors, below what the game's stack holds.
const ROOM: u32 = 0x2000;
/// The start of it: what a function finds above its own frame, with room for sixteen arguments.
const HEAD: u32 = 0x100;
/// Where in it the first argument's place is.
const ARGUMENTS: u32 = 0x30;

pub struct Frame<'a> {
    c: &'a mut Cpu,
    sp: u32,
    used: u32,
}

impl<'a> Frame<'a> {
    pub fn with<T>(c: &'a mut Cpu, work: impl FnOnce(&mut Frame) -> T) -> T {
        let before = c.clone();
        let old = c.gpr[1] as u32;
        let sp = (old - ROOM) & !15;
        write(sp, u64::from(old));
        c.gpr[1] = sp.into();
        let mut f = Frame { c, sp, used: HEAD };
        let result = work(&mut f);
        *f.c = before;
        result
    }

    /// Room for `size` bytes, all 0, until this frame ends.
    pub fn room(&mut self, size: u32) -> u32 {
        let at = self.sp + self.used.next_multiple_of(16);
        assert!(at + size <= self.sp + ROOM, "too much for one call of the game");
        self.used = at + size - self.sp;
        bytes(at, size as usize).fill(0);
        at
    }

    /// Cut to what fits, with its end mark.
    pub fn text(&mut self, text: &str) -> u32 {
        let left = ROOM - self.used.next_multiple_of(16);
        let size = (text.len() as u32 + 1).min(left);
        let at = self.room(size);
        write_text(at, size as usize, text);
        at
    }

    pub fn vector(&mut self, v: [f32; 3]) -> u32 {
        let at = self.room(12);
        v.iter().enumerate().for_each(|(n, v)| write(at + n as u32 * 4, *v));
        at
    }

    /// Calls the function at `function`. Gives what it left in `gpr[3]`.
    pub fn call(&mut self, function: u32, with: &[Value]) -> u64 {
        arguments(with).apply(self.c, self.sp);
        let image = machine().images.iter().find(|i| function >= i.base && function < i.end());
        self.c.gpr[2] = image.map_or(0, |i| i.toc).into();
        // What a part asks of the main program goes to the one that is said to run.
        let part = PARTS.iter().find(|p| is_main() && image.is_some_and(|i| i.base == p.image)).map(|p| read(p.at));
        let part = part.filter(|&p: &u32| p != 0).map(|p| (p, read::<u32>(PARTS_RUNNING)));
        part.iter().for_each(|&(now, _)| write(PARTS_RUNNING, now));
        let c: *mut Cpu = self.c;
        // SAFETY: our own frame, on the thread these registers are of.
        waiting(c, || unsafe { machine().loaded.call(&mut *c, function) });
        part.iter().for_each(|&(_, before)| write(PARTS_RUNNING, before));
        self.c.gpr[1] = self.sp.into();
        self.c.gpr[3]
    }

    /// As `call`, for a function that gives a number with a fraction.
    pub fn call_float(&mut self, function: u32, with: &[Value]) -> f64 {
        self.call(function, with);
        self.c.fpr[1]
    }

    /// What the last function called left where a number with a fraction goes.
    pub fn real_result(&self) -> f64 {
        self.c.fpr[1]
    }
}

/// Where the console's rules put each argument: the first eight places are registers. One with a fraction has its own
/// row of registers, and leaves its place empty.
#[derive(Debug, Default, PartialEq)]
struct Arguments {
    gpr: Vec<(usize, u64)>,
    fpr: Vec<(usize, f64)>,
    stack: Vec<(u32, u64)>,
}

fn arguments(with: &[Value]) -> Arguments {
    assert!(with.len() <= ((HEAD - ARGUMENTS) / 8) as usize, "too many arguments");
    let mut out = Arguments::default();
    for (n, v) in with.iter().enumerate() {
        let place = ARGUMENTS + n as u32 * 8;
        match *v {
            Value::Int(v) if n < 8 => out.gpr.push((3 + n, v)),
            Value::Int(v) => out.stack.push((place, v)),
            Value::Float(v) => {
                if out.fpr.len() < 13 {
                    out.fpr.push((1 + out.fpr.len(), v));
                }
                if n >= 8 {
                    // One of single precision lies in the second half of its place.
                    out.stack.push((place, u64::from((v as f32).to_bits())));
                }
            }
        }
    }
    out
}

impl Arguments {
    fn apply(&self, c: &mut Cpu, sp: u32) {
        self.gpr.iter().for_each(|&(r, v)| c.gpr[r] = v);
        self.fpr.iter().for_each(|&(r, v)| c.fpr[r] = v);
        self.stack.iter().for_each(|&(at, v)| write(sp + at, v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_go_where_the_console_puts_them() {
        let mut with = vec![Value::from(7u32), 1.5f32.into(), (-1i32).into()];
        let a = arguments(&with);
        assert_eq!((a.gpr, a.fpr), (vec![(3, 7), (5, u64::MAX)], vec![(1, 1.5)]));
        with.resize(8, Value::Int(0));
        with.extend([Value::Int(9), Value::Float(0.5)]);
        let a = arguments(&with);
        assert_eq!(a.stack, vec![(0x70, 9), (0x78, u64::from(0.5f32.to_bits()))]);
        assert_eq!(a.fpr, vec![(1, 1.5), (2, 0.5)]);
    }
}
