//! The game's memory, read and written the console's way round.

use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

static START: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());

pub(crate) fn set_start(at: *mut u8) {
    START.store(at, Ordering::Release);
}

pub fn start() -> *mut u8 {
    START.load(Ordering::Acquire)
}

/// Numbers as they lie in the console's memory: highest byte first.
pub trait Number: Copy {
    fn load(at: *const u8) -> Self;
    fn store(self, at: *mut u8);
}

macro_rules! numbers {
    ($($t:ty)*) => {$(
        impl Number for $t {
            fn load(at: *const u8) -> Self {
                // SAFETY: a place in the game's memory. One that is not open stops the program with a report.
                Self::from_be_bytes(unsafe { at.cast::<[u8; size_of::<$t>()]>().read_unaligned() })
            }
            fn store(self, at: *mut u8) {
                // SAFETY: as above.
                unsafe { at.cast::<[u8; size_of::<$t>()]>().write_unaligned(self.to_be_bytes()) }
            }
        }
    )*};
}
numbers!(u8 u16 u32 u64 i32 i64 f32);

fn place(at: u32) -> *mut u8 {
    start().wrapping_add(at as usize)
}

pub fn read<T: Number>(at: u32) -> T {
    T::load(place(at))
}

pub fn write<T: Number>(at: u32, v: T) {
    v.store(place(at));
}

/// Writes unless the game gave no place for it.
pub fn give<T: Number>(at: u32, v: T) {
    if at != 0 {
        write(at, v);
    }
}

/// The game's bytes themselves. Other threads of the game may change them meanwhile, as on the console.
pub fn bytes(at: u32, len: usize) -> &'static mut [u8] {
    // SAFETY: a place in the game's memory, which stays for as long as the program runs.
    unsafe { std::slice::from_raw_parts_mut(place(at), len) }
}

/// A word several threads take turns with, as it lies in memory: compare with `to_be`.
pub fn atomic(at: u32) -> &'static AtomicU32 {
    debug_assert!(at.is_multiple_of(4));
    // SAFETY: as in `bytes`, and aligned.
    unsafe { AtomicU32::from_ptr(place(at).cast()) }
}

pub fn text(at: u32) -> String {
    if at == 0 {
        return String::new();
    }
    let len = (0..4096).take_while(|&n| read::<u8>(at + n) != 0).count();
    String::from_utf8_lossy(bytes(at, len)).into_owned()
}

/// Writes text with its end mark, cut to `size`.
pub fn write_text(at: u32, size: usize, s: &str) {
    if size == 0 {
        return;
    }
    let n = s.len().min(size - 1);
    bytes(at, n).copy_from_slice(&s.as_bytes()[..n]);
    write(at + n as u32, 0u8);
}
