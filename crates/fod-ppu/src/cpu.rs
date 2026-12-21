//! A thread's registers, as the interpreter and the generated code share them.

/// Register state. The generated code reads and writes it by offset, so its layout is part of the image format: change
/// [`LAYOUT`] with it.
#[repr(C, align(16))]
#[derive(Clone)]
pub struct Cpu {
    pub gpr: [u64; 32],
    pub fpr: [f64; 32],
    /// Each as one number: the first element is in the highest bits.
    pub vr: [u128; 32],
    /// The condition register, one byte (0 or 1) for each bit, in the manual's order: LT, GT, EQ, SO of field 0 first.
    pub cr: [u8; 32],
    pub lr: u64,
    pub ctr: u64,
    /// Carry, overflow and summary overflow, 0 or 1.
    pub ca: u8,
    pub ov: u8,
    pub so: u8,
    pub fpscr: u32,
    pub vscr: u32,
    pub vrsave: u32,
    /// The address `lwarx` or `ldarx` reserved, or `NO_RESERVATION`, and what was there.
    pub reserved_at: u64,
    pub reserved: u64,
    /// Guest address 0.
    pub memory: *mut u8,
    /// What the generated code calls (`fod-codegen`).
    pub host: *const std::ffi::c_void,
    /// The runtime's own data for this thread.
    pub thread: *mut std::ffi::c_void,
}

/// Goes up with every change of [`Cpu`]'s layout.
pub const LAYOUT: u32 = 1;
pub const NO_RESERVATION: u64 = u64::MAX;

pub const LT: usize = 0;
pub const GT: usize = 1;
pub const EQ: usize = 2;
pub const SO: usize = 3;

impl Default for Cpu {
    fn default() -> Self {
        Self {
            gpr: [0; 32],
            fpr: [0.0; 32],
            vr: [0; 32],
            cr: [0; 32],
            lr: 0,
            ctr: 0,
            ca: 0,
            ov: 0,
            so: 0,
            fpscr: 0,
            vscr: 0,
            vrsave: 0,
            reserved_at: NO_RESERVATION,
            reserved: 0,
            memory: std::ptr::null_mut(),
            host: std::ptr::null(),
            thread: std::ptr::null_mut(),
        }
    }
}

impl Cpu {
    /// The condition register as one word.
    pub fn cr_word(&self) -> u32 {
        self.cr.iter().fold(0, |w, &b| w << 1 | u32::from(b))
    }

    /// Sets the fields `mask` names (its highest bit is field 0) from a whole word.
    pub fn set_cr_word(&mut self, word: u32, mask: usize) {
        for bit in (0..32).filter(|b| mask & 0x80 >> (b / 4) != 0) {
            self.cr[bit] = (word >> (31 - bit) & 1) as u8;
        }
    }

    pub fn xer(&self) -> u64 {
        u64::from(self.so) << 31 | u64::from(self.ov) << 30 | u64::from(self.ca) << 29
    }

    pub fn set_xer(&mut self, v: u64) {
        [self.so, self.ov, self.ca] = [31, 30, 29].map(|b| (v >> b & 1) as u8);
    }
}
