//! The console as the game sees it: memory, threads, system calls and libraries, on top of this computer's own.
//!
//! One game runs in a process, so its state is global. A console function we do not have stops the game with its name:
//! nothing pretends to work: an unimplemented console function stops with its own name.

pub mod calls;
pub mod files;
pub mod game;
pub mod gcm;
pub mod guest;
pub mod hooks;
pub mod io;
pub mod kernel;
pub mod libraries;
pub mod load;
pub mod machine;
pub mod network;
pub mod pace;
pub mod pointer;
pub mod report;
pub mod rooms;
pub mod saves;
pub mod screen;
pub mod syscalls;
pub mod threads;
pub mod watch;

/// What the console's functions answer.
pub mod error {
    pub const OK: u32 = 0;
    pub const EAGAIN: u32 = 0x8001_0001;
    pub const EINVAL: u32 = 0x8001_0002;
    pub const ENOMEM: u32 = 0x8001_0004;
    pub const ESRCH: u32 = 0x8001_0005;
    pub const ENOENT: u32 = 0x8001_0006;
    pub const EDEADLK: u32 = 0x8001_0008;
    pub const EPERM: u32 = 0x8001_0009;
    pub const EBUSY: u32 = 0x8001_000A;
    pub const ETIMEDOUT: u32 = 0x8001_000B;
    pub const EALIGN: u32 = 0x8001_0010;
    pub const EISDIR: u32 = 0x8001_0012;
    pub const ECANCELED: u32 = 0x8001_0013;
    pub const EEXIST: u32 = 0x8001_0014;
    pub const EISCONN: u32 = 0x8001_0015;
    pub const ENOTCONN: u32 = 0x8001_0016;
    pub const EBADF: u32 = 0x8001_002A;
    pub const EIO: u32 = 0x8001_002B;
    pub const ENOTDIR: u32 = 0x8001_002E;
    pub const ENOTEMPTY: u32 = 0x8001_0036;
}
