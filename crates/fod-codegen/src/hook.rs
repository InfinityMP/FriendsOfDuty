//! Hooks: a function of ours that every call of one of the game's functions comes to first.
//!
//! The game's function begins with instructions that do nothing (`program::ENTRY`). A jump to a small piece of code of
//! its own is written over them, and that piece hands the hook's own record to the one who made it, who may run the
//! function itself, or not, or change what it is given and what it gives back.
//!
//! The game leaves many functions at once with `longjmp`. It does not come back through the hooks between then: what a
//! hook does after the original may never run, and it must not hold a lock while the original runs.

use crate::Error;
use fod_ppu::cpu::Cpu;
use region::{Allocation, Protection};
use std::sync::atomic::{AtomicPtr, Ordering};

/// Runs in the place of a hooked function, and gets the registers, guest address 0, and the hook.
pub type Handler = extern "sysv64" fn(*mut Cpu, *mut u8, &'static Hook);

pub struct Hook {
    /// The guest address of the function.
    pub guest: u32,
    pub handler: Handler,
    /// The maker's own.
    pub number: u32,
    original: AtomicPtr<u8>,
}

impl Hook {
    pub fn new(guest: u32, handler: Handler, number: u32) -> Self {
        Self { guest, handler, number, original: AtomicPtr::new(std::ptr::null_mut()) }
    }

    pub(crate) fn set_original(&self, at: *const u8) {
        self.original.store(at.cast_mut(), Ordering::Release);
    }

    pub(crate) fn original(&self) -> *const u8 {
        self.original.load(Ordering::Acquire)
    }
}

/// mov rdx, the hook; mov rax, its handler; jmp rax
const STUB: usize = 32;
const ROOM: usize = 4096;

/// Small pieces of code, each of which knows its hook.
pub(crate) struct Stubs {
    pages: Vec<Allocation>,
    used: usize,
}

impl Stubs {
    pub fn new() -> Result<Self, Error> {
        Ok(Self { pages: Vec::new(), used: ROOM })
    }

    pub fn add(&mut self, hook: &'static Hook) -> Result<*const u8, Error> {
        let fail = |e: region::Error| Error::Memory(e.to_string());
        if self.used + STUB > ROOM {
            self.pages.push(region::alloc(ROOM, Protection::READ_WRITE).map_err(fail)?);
            self.used = 0;
        }
        let mut code = [0xCC; STUB];
        code[..2].copy_from_slice(&[0x48, 0xBA]);
        code[2..10].copy_from_slice(&(std::ptr::from_ref(hook) as u64).to_le_bytes());
        code[10..12].copy_from_slice(&[0x48, 0xB8]);
        code[12..20].copy_from_slice(&(hook.handler as *const () as u64).to_le_bytes());
        code[20..22].copy_from_slice(&[0xFF, 0xE0]);
        let page = self.pages.last_mut().expect("one was just added");
        // SAFETY: inside the page, which nobody runs before the jump to this piece is written.
        unsafe {
            let start = page.as_mut_ptr::<u8>();
            region::protect(start, ROOM, Protection::READ_WRITE).map_err(fail)?;
            let to = start.add(self.used);
            to.copy_from_nonoverlapping(code.as_ptr(), STUB);
            region::protect(start, ROOM, Protection::READ_EXECUTE).map_err(fail)?;
            self.used += STUB;
            Ok(to)
        }
    }
}
