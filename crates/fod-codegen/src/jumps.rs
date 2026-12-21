//! `setjmp` and `longjmp`: a way out of many functions at once, which the game takes when a match ends or a script fails.
//!
//! The game's own ones put the console's registers in a buffer and load them from it, which would leave the native stack
//! as it is. Ours take their place in the loaded code. A function that calls `setjmp` keeps what it needs in its stack
//! frame and in the registers a call must not change, so both are kept as they were then; the jump brings them back and
//! goes on after the call, which now seems to return a second time.

use fod_ppu::cpu::Cpu;
use std::arch::naked_asm;
use std::cell::RefCell;
use std::collections::HashMap;

/// As `set` puts them on the stack: RBP, RBX, R12 to R15, where the call returns to; and the stack's place after that.
type Registers = [u64; 8];

struct Point {
    guest: Cpu,
    native: Registers,
    frame: Vec<u8>,
}

thread_local! {
    /// By address of the game's buffer. A jump can only go back within its own thread.
    static POINTS: RefCell<HashMap<u32, Box<Point>>> = RefCell::default();
}

/// Takes the place of `setjmp`. Called by generated code only: RDI is the register block.
#[unsafe(naked)]
pub(crate) unsafe extern "sysv64" fn set() {
    naked_asm!(
        "push r15",
        "push r14",
        "push r13",
        "push r12",
        "push rbx",
        "push rbp",
        "mov rsi, rsp",
        "sub rsp, 8",
        "call {remember}",
        "add rsp, 8",
        "pop rbp",
        "pop rbx",
        "pop r12",
        "pop r13",
        "pop r14",
        "pop r15",
        "ret",
        remember = sym remember,
    )
}

/// Takes the place of `longjmp`. Called by generated code only: RDI is the register block.
#[unsafe(naked)]
pub(crate) unsafe extern "sysv64" fn back() {
    naked_asm!(
        "sub rsp, 8",
        "call {recall}",
        "mov rbp, [rax]",
        "mov rbx, [rax + 8]",
        "mov r12, [rax + 16]",
        "mov r13, [rax + 24]",
        "mov r14, [rax + 32]",
        "mov r15, [rax + 40]",
        "mov rsp, [rax + 56]",
        "jmp [rax + 48]",
        recall = sym recall,
    )
}

unsafe extern "sysv64" fn remember(cpu: *mut Cpu, pushed: *const u64) {
    // SAFETY: `set` was called by generated code with its register block, and pushed seven words with the return address.
    // The caller's frame is what lies between them and its frame pointer, which generated code always has.
    unsafe {
        let native: Registers = std::array::from_fn(|n| if n < 7 { *pushed.add(n) } else { pushed.add(7) as u64 });
        let size = native[0] - native[7];
        let frame = std::slice::from_raw_parts(native[7] as *const u8, size as usize).to_vec();
        let buffer = (*cpu).gpr[3] as u32;
        POINTS.with_borrow_mut(|p| p.insert(buffer, Box::new(Point { guest: (*cpu).clone(), native, frame })));
        (*cpu).gpr[3] = 0;
    }
}

unsafe extern "sysv64" fn recall(cpu: *mut Cpu) -> *const Registers {
    // SAFETY: `back` was called with the register block. The function that called `setjmp` has not returned, or the jump
    // would be an error of the game's; so its frame is still there, further up than all that runs now.
    unsafe {
        let (buffer, value) = ((*cpu).gpr[3] as u32, (*cpu).gpr[4] as i32);
        POINTS.with_borrow(|p| {
            let p = p.get(&buffer).unwrap_or_else(|| panic!("a jump to {buffer:#x}, where no place was kept"));
            *cpu = p.guest.clone();
            (*cpu).gpr[3] = if value == 0 { 1 } else { i64::from(value) as u64 };
            (p.native[7] as *mut u8).copy_from_nonoverlapping(p.frame.as_ptr(), p.frame.len());
            &raw const p.native
        })
    }
}
