//! Which pages of the game's memory were written since something of ours read them, such as a texture: so that it is
//! read again only when it may have changed, and not at every picture.
//!
//! A watched page cannot be written. The first write to it stops in the handler of faults, which notes it here and
//! opens the page again; then the write goes on as if nothing had happened. So only the first write after each look
//! costs anything.

use std::ops::Range;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Acquire, Ordering::Relaxed, Ordering::Release};

const PAGE: usize = 0x1000;
const PAGES: usize = 1 << 20;

/// Never watched.
const NEVER: u8 = 0;
/// A write would be noticed.
const WATCHED: u8 = 1;
/// Watched before, and written or opened since.
const WRITTEN: u8 = 2;

static STATES: [AtomicU8; PAGES] = [const { AtomicU8::new(NEVER) }; PAGES];
/// When each page was last noticed written, by `CLOCK`.
static WRITES: [AtomicU64; PAGES] = [const { AtomicU64::new(0) }; PAGES];
static CLOCK: AtomicU64 = AtomicU64::new(1);
/// Held while pages change between watched and open, so that the system's protection and `STATES` agree. Who holds it
/// writes nothing of the game's, so a fault never comes while it is held by the same thread.
static HELD: AtomicBool = AtomicBool::new(false);
static STOPS: AtomicU64 = AtomicU64::new(0);

/// How many writes were stopped on watched pages so far, for reports.
pub fn stops() -> u64 {
    STOPS.load(Relaxed)
}

struct Hold;

fn hold() -> Hold {
    while HELD.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() {
        std::hint::spin_loop();
    }
    Hold
}

impl Drop for Hold {
    fn drop(&mut self) {
        HELD.store(false, Release);
    }
}

fn pages(at: u32, len: u32) -> Range<usize> {
    let first = at as usize / PAGE;
    let end = (at as usize + len.max(1) as usize).div_ceil(PAGE);
    first..end.min(PAGES)
}

/// Watches a range from now on, and gives the time from which its writes count, for `written`. Read the range after
/// this and not before, so that no write falls between the two.
pub fn watch(at: u32, len: u32) -> u64 {
    let range = pages(at, len);
    let _hold = hold();
    let mut run = None;
    for p in range.clone() {
        let open = STATES[p].load(SeqCst) != WATCHED;
        if open {
            // Before the protection: a write that comes between is in what the caller reads next.
            STATES[p].store(WATCHED, SeqCst);
            run.get_or_insert(p);
        } else if let Some(first) = run.take() {
            closed(first..p);
        }
    }
    if let Some(first) = run {
        closed(first..range.end);
    }
    CLOCK.fetch_add(1, SeqCst) + 1
}

/// Protects pages that were just marked watched. Those the system will not protect stay open, and are said to be.
fn closed(pages: Range<usize>) {
    if !system::protect(pages.clone(), false) {
        pages.for_each(|p| STATES[p].store(WRITTEN, SeqCst));
    }
}

/// Whether some of the range may have been written since `since`, from `watch`.
pub fn written(at: u32, len: u32, since: u64) -> bool {
    pages(at, len).any(|p| STATES[p].load(SeqCst) != WATCHED || WRITES[p].load(SeqCst) > since)
}

/// Opens a range for good, as before the system writes into it for us when a file is read: it would not stop for us
/// the way the game's own writes do. It counts as written.
pub fn open(at: u32, len: u32) {
    let _hold = hold();
    for p in pages(at, len) {
        if STATES[p].load(SeqCst) == WATCHED {
            note(p);
        }
    }
}

/// Opens a page, and says that it was written now.
fn note(p: usize) -> bool {
    let opened = system::protect(p..p + 1, true);
    WRITES[p].store(CLOCK.fetch_add(1, SeqCst) + 1, SeqCst);
    STATES[p].store(WRITTEN, SeqCst);
    opened
}

/// For the handler of faults: whether a write that stopped at this address of ours was to a watched page. It is open
/// then, and the write can go on.
pub fn fault(address: usize) -> bool {
    let Some(at) = address.checked_sub(crate::guest::start() as usize).filter(|&a| a < 1 << 32) else {
        return false;
    };
    let p = at / PAGE;
    if STATES[p].load(SeqCst) == NEVER {
        return false;
    }
    STOPS.fetch_add(1, Relaxed);
    let _hold = hold();
    // Another thread may have opened it meanwhile; opening it again does no harm.
    note(p)
}

#[cfg(windows)]
mod system {
    use super::PAGE;
    use std::ops::Range;
    use windows_sys::Win32::System::Memory::{PAGE_READONLY, PAGE_READWRITE, VirtualProtect};

    pub fn protect(pages: Range<usize>, open: bool) -> bool {
        let at = crate::guest::start().wrapping_add(pages.start * PAGE);
        let mut old = 0;
        let to = if open { PAGE_READWRITE } else { PAGE_READONLY };
        // SAFETY: pages of the game's memory, which are open as long as the program runs. Only their protection changes.
        unsafe { VirtualProtect(at.cast(), pages.len() * PAGE, to, &mut old) != 0 }
    }
}

#[cfg(unix)]
mod system {
    use super::PAGE;
    use std::ops::Range;

    pub fn protect(pages: Range<usize>, open: bool) -> bool {
        let at = crate::guest::start().wrapping_add(pages.start * PAGE);
        let to = libc::PROT_READ | if open { libc::PROT_WRITE } else { 0 };
        // SAFETY: as on Windows.
        unsafe { libc::mprotect(at.cast(), pages.len() * PAGE, to) == 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::pages;

    #[test]
    fn a_range_covers_its_pages() {
        assert_eq!(pages(0x1000, 0x1000), 1..2);
        assert_eq!(pages(0x1FFF, 2), 1..3);
        assert_eq!(pages(0xFFFF_F000, 0x1000), 0xF_FFFF..0x10_0000);
        assert_eq!(pages(0x2000, 0), 2..3);
    }
}
