//! Puts a compiled program in memory and calls into it.

use crate::hook::{Hook, Stubs};
use crate::program::{ENTRY, Program};
use crate::{Error, GUARD, jumps};
use fod_ppu::cpu::Cpu;
use region::{Allocation, Protection};

/// A program ready to run.
pub struct Loaded {
    /// Keeps the code mapped.
    code: Allocation,
    enter: u32,
    /// For [`crate::Host::functions`].
    table: Vec<*const u8>,
    base: u32,
    /// Place in the native code and guest address of every function, in order of place.
    places: Vec<(u32, u32)>,
    /// The way from a hooked function to its hook.
    stubs: Option<Stubs>,
}

// SAFETY: neither the code nor the table changes once loaded.
unsafe impl Send for Loaded {}
// SAFETY: as above.
unsafe impl Sync for Loaded {}

/// mov rax, ...; jmp rax
const JUMP: [u8; 12] = [0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xE0];

/// A function of ours in the place of one of the game's.
pub type Native = extern "sysv64" fn(*mut Cpu);

impl Loaded {
    pub fn new(p: &Program) -> Result<Self, Error> {
        if !(is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("bmi2")) {
            return Err(Error::Processor);
        }
        let fail = |e: region::Error| Error::Memory(e.to_string());
        let mut code = region::alloc(p.code.len().max(1), Protection::READ_WRITE).map_err(fail)?;
        let start = code.as_mut_ptr::<u8>();
        // SAFETY: the allocation is at least this long and nobody else has it; then it is made read-only.
        unsafe {
            start.copy_from_nonoverlapping(p.code.as_ptr(), p.code.len());
            region::protect(start, p.code.len().max(1), Protection::READ_EXECUTE).map_err(fail)?;
        }
        let native = |at: u32| start.wrapping_add(at as usize).cast_const();
        let mut table = vec![native(p.unknown); p.size as usize / 4 + 1];
        for &(guest, at) in &p.functions {
            table[(guest - p.base) as usize / 4] = native(at);
        }
        let mut places: Vec<_> = p.functions.iter().map(|f| (f.1, f.0)).collect();
        places.sort_unstable();
        Ok(Self { code, enter: p.enter, table, base: p.base, places, stubs: None })
    }

    /// Puts ours in the place of the game's `setjmp` and `longjmp`, given their addresses.
    pub fn replace_jumps(&mut self, set: u32, back: u32) -> Result<(), Error> {
        self.put(set, jumps::set as *const () as u64)?;
        self.put(back, jumps::back as *const () as u64)
    }

    /// Puts `ours` in the place of the game's function at `guest`, for whoever calls it. It gets the registers, and has
    /// to leave them as the game's own would.
    pub fn replace(&mut self, guest: u32, ours: Native) -> Result<(), Error> {
        self.put(guest, ours as *const () as u64)
    }

    /// Hands every call of the game's function at `guest` to `hook`, which can still run the function itself. A function
    /// that was replaced has no other self to run: then the replacement is what `Hook::original` leads to.
    pub fn hook(&mut self, guest: u32, hook: &'static Hook) -> Result<(), Error> {
        let slot = guest.wrapping_sub(self.base) as usize / 4;
        let entry = self.table.get(slot).copied().filter(|&e| e != self.table[0]).ok_or(Error::NoFunction(guest))?;
        if self.stubs.is_none() {
            self.stubs = Some(Stubs::new()?);
        }
        let stub = self.stubs.as_mut().expect("made above").add(hook)?;
        // SAFETY: every function begins with this many bytes of its own code.
        let begins = unsafe { std::slice::from_raw_parts(entry, ENTRY.len()) };
        let original = if begins == ENTRY {
            entry.wrapping_add(ENTRY.len())
        } else if begins[..2] == JUMP[..2] && begins[10..12] == JUMP[10..12] {
            u64::from_le_bytes(begins[2..10].try_into().expect("eight bytes")) as *const u8
        } else {
            return Err(Error::NoFunction(guest));
        };
        hook.set_original(original);
        self.put(guest, stub as u64)
    }

    fn put(&mut self, guest: u32, ours: u64) -> Result<(), Error> {
        let fail = |e: region::Error| Error::Memory(e.to_string());
        let place = self.places.iter().position(|p| p.1 == guest);
        let at = place.map(|n| self.places[n].0 as usize).ok_or(Error::NoFunction(guest))?;
        let next = place.and_then(|n| self.places.get(n + 1)).map_or(self.code.len(), |p| p.0 as usize);
        let mut jump = JUMP;
        jump[2..10].copy_from_slice(&ours.to_le_bytes());
        if next - at < jump.len() {
            return Err(Error::NoFunction(guest));
        }
        // SAFETY: that much of the function's own code is there, and nothing runs yet, as `self` is not shared.
        unsafe {
            let to = self.code.as_mut_ptr::<u8>().add(at);
            region::protect(to, jump.len(), Protection::READ_WRITE).map_err(fail)?;
            to.copy_from_nonoverlapping(jump.as_ptr(), jump.len());
            region::protect(to, jump.len(), Protection::READ_EXECUTE).map_err(fail)
        }
    }

    /// The guest function whose native code an address is in, and how far.
    pub fn guest_of(&self, native: usize) -> Option<(u32, u32)> {
        let at = u32::try_from(native.checked_sub(self.code.as_ptr::<u8>() as usize)?).ok()?;
        if at as usize >= self.code.len() {
            return None;
        }
        let n = self.places.partition_point(|p| p.0 <= at).checked_sub(1)?;
        Some((self.places[n].1, at - self.places[n].0))
    }

    /// The start of the guest function a guest address is in, if it is in any.
    pub fn function_of(&self, at: u32) -> u32 {
        let slot = (at.wrapping_sub(self.base) / 4) as usize;
        let slots = self.table.get(..=slot).unwrap_or(&[]);
        slots.iter().rposition(|&p| p != self.table[0]).map_or(0, |n| self.base + n as u32 * 4)
    }

    pub fn table(&self) -> *const *const u8 {
        self.table.as_ptr()
    }

    /// Runs the guest function at `at` until it returns.
    ///
    /// # Safety
    /// `cpu.memory` must be guest address 0 of a [`Memory`] and `cpu.host` a [`crate::Host`] whose table is [`Self::table`];
    /// the guest code may then do anything to that memory and call any of the host's functions.
    pub unsafe fn call(&self, cpu: &mut Cpu, at: u32) {
        let slot = (at.wrapping_sub(self.base) / 4) as usize;
        let function = self.table.get(slot).copied().unwrap_or(self.table[0]);
        cpu.ctr = at.into();
        // SAFETY: the caller's promise.
        unsafe { self.run(cpu, function) };
    }

    /// Runs what a hook stands before.
    ///
    /// # Safety
    /// As for [`Self::call`], from inside that hook.
    pub unsafe fn call_original(&self, cpu: &mut Cpu, hook: &Hook) {
        // SAFETY: the caller's promise.
        unsafe { self.run(cpu, hook.original()) };
    }

    /// # Safety
    /// As for [`Self::call`], and `function` is native code of a function of the game's, or of ours in its place.
    unsafe fn run(&self, cpu: &mut Cpu, function: *const u8) {
        // SAFETY: `enter` is the place of a function of this type (`program::enter_piece`).
        unsafe {
            let enter = self.code.as_ptr::<u8>().add(self.enter as usize);
            let enter: unsafe extern "C" fn(*mut Cpu, *mut u8, *const u8) = std::mem::transmute(enter);
            enter(cpu, cpu.memory, function);
        }
    }
}

/// The guest's 4 GB of addresses, with room on both sides. Nothing in it can be touched until it is opened.
pub struct Memory {
    space: *mut u8,
}

// SAFETY: it only stands for a range of addresses; who touches what is the guest program's business.
unsafe impl Send for Memory {}
// SAFETY: as above.
unsafe impl Sync for Memory {}

const SPACE: usize = (1 << 32) + 2 * GUARD;

impl Memory {
    pub fn new() -> Result<Self, Error> {
        let space = system::reserve(SPACE).ok_or_else(failed)?;
        Ok(Self { space })
    }

    /// Guest address 0.
    pub fn start(&self) -> *mut u8 {
        self.space.wrapping_add(GUARD)
    }

    /// Makes a range usable, filled with zeros. Both numbers are multiples of 64 KiB, or are widened to whole pages.
    pub fn open(&self, at: u32, size: u32) -> Result<(), Error> {
        let first = at as usize & !0xFFF;
        let end = (at as usize + size as usize).next_multiple_of(0x1000);
        // SAFETY: inside the range reserved in `new`.
        if unsafe { system::open(self.start().add(first), end - first) } { Ok(()) } else { Err(failed()) }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: reserved in `new` and not used after this.
        unsafe { system::release(self.space, SPACE) };
    }
}

fn failed() -> Error {
    Error::Memory(std::io::Error::last_os_error().to_string())
}

#[cfg(windows)]
mod system {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Memory::*;

    pub fn reserve(size: usize) -> Option<*mut u8> {
        // SAFETY: asks for new addresses anywhere.
        let p = unsafe { VirtualAlloc(null_mut(), size, MEM_RESERVE, PAGE_NOACCESS) };
        (!p.is_null()).then_some(p.cast())
    }

    /// # Safety
    /// The range must come from `reserve`.
    pub unsafe fn open(at: *mut u8, size: usize) -> bool {
        // SAFETY: the caller's promise.
        !unsafe { VirtualAlloc(at.cast(), size, MEM_COMMIT, PAGE_READWRITE) }.is_null()
    }

    /// # Safety
    /// `at` must come from `reserve` and not be used again.
    pub unsafe fn release(at: *mut u8, _: usize) {
        // SAFETY: the caller's promise.
        unsafe { VirtualFree(at.cast(), 0, MEM_RELEASE) };
    }
}

#[cfg(unix)]
mod system {
    use libc::{MAP_ANONYMOUS, MAP_FAILED, MAP_NORESERVE, MAP_PRIVATE, PROT_NONE, PROT_READ, PROT_WRITE};

    pub fn reserve(size: usize) -> Option<*mut u8> {
        // SAFETY: asks for new addresses anywhere.
        let p = unsafe {
            libc::mmap(std::ptr::null_mut(), size, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0)
        };
        (p != MAP_FAILED).then_some(p.cast())
    }

    /// # Safety
    /// The range must come from `reserve`.
    pub unsafe fn open(at: *mut u8, size: usize) -> bool {
        // SAFETY: the caller's promise.
        unsafe { libc::mprotect(at.cast(), size, PROT_READ | PROT_WRITE) == 0 }
    }

    /// # Safety
    /// `at` must come from `reserve` and not be used again.
    pub unsafe fn release(at: *mut u8, size: usize) {
        // SAFETY: the caller's promise.
        unsafe { libc::munmap(at.cast(), size) };
    }
}
