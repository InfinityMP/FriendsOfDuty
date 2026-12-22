//! Turns the console's functions into native code for this computer, with Cranelift.
//!
//! - [`translate`] turns one function into Cranelift's form.
//! - [`program`] compiles all of them, side by side, into one block of code that can be stored and mapped anywhere.
//! - [`file`] is how it is stored.
//! - [`run`] loads such a block and calls into it; `jumps` replaces two of its functions there.
//! - [`hook`] lets somebody else see every call of a function, and change what it does.
//!
//! The interpreter in `fod-ppu` is a separate reading of the same manuals; `tests/` runs both and compares.

pub mod file;
pub mod hook;
mod jumps;
pub mod program;
pub mod run;
pub mod translate;

use fod_ppu::cpu::Cpu;

/// What generated code calls outside itself. Reached through [`Cpu::host`]; its layout is part of the image format.
#[repr(C)]
pub struct Host {
    /// The native code of each guest address, one pointer for every 4 bytes from the program's `base`. Addresses that
    /// are no function's start have [`Host::unknown`]'s entry.
    pub functions: *const *const u8,
    /// Runs one instruction (`raw`, found at `at`) that the generator leaves to the interpreter.
    pub interpret: unsafe extern "C" fn(cpu: *mut Cpu, raw: u32, at: u32),
    pub system_call: unsafe extern "C" fn(cpu: *mut Cpu),
    /// Runs the console function an import stands for (numbered over the whole program).
    pub import: unsafe extern "C" fn(cpu: *mut Cpu, index: u32),
    /// A call or jump to `CTR`, where no translated function begins: runs what is there until it returns.
    pub unknown: unsafe extern "C" fn(cpu: *mut Cpu),
}

/// Free room the guest's memory needs on both sides: small offsets are added without wrapping around at 4 GB.
pub const GUARD: usize = 1 << 16;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The code generator failed on the function at this address.
    Compile(u32, String),
    /// This computer's processor lacks something every one since 2013 (Intel) or 2015 (AMD) has.
    Processor,
    Memory(String),
    /// No function that could be replaced begins there.
    NoFunction(u32),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Compile(at, e) => write!(f, "the function at {at:#x} could not be compiled: {e}"),
            Self::Processor => write!(f, "this processor is too old: it needs AVX2, FMA and BMI2"),
            Self::NoFunction(at) => write!(f, "the function at {at:#x} is not as expected"),
            Self::Memory(e) => write!(f, "no memory for the game's code: {e}"),
        }
    }
}

impl std::error::Error for Error {}
