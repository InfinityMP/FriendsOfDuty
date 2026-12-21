//! How busy the computer is: processor, memory and graphics card. What it does not tell is `None`.

use crate::kernel::lock;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Memory is in megabytes, and what is busy in parts of 100.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub processor: Option<f32>,
    /// Of the whole processor, what we use.
    pub processor_ours: Option<f32>,
    pub memory: Option<f32>,
    pub memory_all: Option<f32>,
    pub memory_ours: Option<f32>,
    pub card: Option<f32>,
    pub card_heat: Option<f32>,
    /// In watts.
    pub card_power: Option<f32>,
    /// In megahertz.
    pub card_clock: Option<f32>,
    pub card_memory: Option<f32>,
    pub card_memory_all: Option<f32>,
}

static NOW: Mutex<Option<Load>> = Mutex::new(None);
static WATCHED: AtomicBool = AtomicBool::new(false);

/// The last figures, taken twice a second while they are watched.
pub fn now() -> Load {
    lock(&NOW).unwrap_or_default()
}

/// Begins to take figures, or stops: nothing is asked while nobody looks.
pub fn watch(yes: bool) {
    if WATCHED.swap(yes, Relaxed) || !yes {
        return;
    }
    std::thread::spawn(|| {
        let card = card::open();
        let mut before = (Instant::now(), system::processor());
        while WATCHED.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(500));
            let mut l = Load::default();
            let new = (Instant::now(), system::processor());
            if let (Some(a), Some(b)) = (before.1, new.1) {
                let all = (b.all - a.all).max(1e-6);
                l.processor = Some((100.0 * (b.busy - a.busy) / all).clamp(0.0, 100.0) as f32);
                l.processor_ours = Some((100.0 * (b.ours - a.ours) / all).clamp(0.0, 100.0) as f32);
            }
            before = new;
            system::memory(&mut l);
            if let Some(c) = &card {
                card::ask(c, &mut l);
            }
            *lock(&NOW) = Some(l);
        }
    });
}

/// Seconds of all processors together, since some time that stays the same.
#[derive(Clone, Copy, Debug)]
struct Times {
    all: f64,
    busy: f64,
    ours: f64,
}

#[cfg(windows)]
mod system {
    use super::{Load, Times};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};

    const NEVER: FILETIME = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };

    fn seconds(t: FILETIME) -> f64 {
        (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e7
    }

    pub fn processor() -> Option<Times> {
        let [mut idle, mut kernel, mut user] = [NEVER; 3];
        let [mut from, mut to, mut our_kernel, mut our_user] = [NEVER; 4];
        // SAFETY: every pointer is to a whole record of ours.
        let done = unsafe {
            GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0
                && GetProcessTimes(GetCurrentProcess(), &mut from, &mut to, &mut our_kernel, &mut our_user) != 0
        };
        // What it calls the kernel's time has the idle time in it.
        let all = seconds(kernel) + seconds(user);
        done.then(|| Times { all, busy: all - seconds(idle), ours: seconds(our_kernel) + seconds(our_user) })
    }

    pub fn memory(l: &mut Load) {
        const MEGABYTE: f64 = (1 << 20) as f64;
        // SAFETY: records of plain numbers, whose sizes are set as the functions want.
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut m) != 0 {
                l.memory_all = Some((m.ullTotalPhys as f64 / MEGABYTE) as f32);
                l.memory = Some(((m.ullTotalPhys - m.ullAvailPhys) as f64 / MEGABYTE) as f32);
            }
            let mut p: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut p, size) != 0 {
                l.memory_ours = Some((p.WorkingSetSize as f64 / MEGABYTE) as f32);
            }
        }
    }
}

#[cfg(unix)]
mod system {
    use super::{Load, Times};

    fn numbers(file: &str) -> Option<Vec<f64>> {
        let text = std::fs::read_to_string(file).ok()?;
        // A program's name may have spaces, and stands in brackets.
        let text = text.rsplit_once(')').map_or(text.as_str(), |t| t.1);
        Some(text.lines().next()?.split_whitespace().map(|w| w.parse().unwrap_or(0.0)).collect())
    }

    pub fn processor() -> Option<Times> {
        // SAFETY: only asks for a number.
        let each = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
        let (all, ours) = (numbers("/proc/stat")?, numbers("/proc/self/stat")?);
        // After the word "cpu": user, nice, system, idle, waiting, and more.
        let sum: f64 = all.get(1..9)?.iter().sum();
        let idle = all[4] + all[5];
        Some(Times { all: sum / each, busy: (sum - idle) / each, ours: (ours.get(11)? + ours.get(12)?) / each })
    }

    pub fn memory(l: &mut Load) {
        let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let value = |name: &str| {
            let line = text.lines().find(|t| t.starts_with(name))?;
            Some(line.split_whitespace().nth(1)?.parse::<f32>().ok()? / 1024.0)
        };
        l.memory_all = value("MemTotal:");
        l.memory = l.memory_all.zip(value("MemAvailable:")).map(|(all, free)| all - free);
        // SAFETY: only asks for a number.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as f64;
        l.memory_ours = numbers("/proc/self/statm").and_then(|n| Some((n.get(1)? * page / 1048576.0) as f32));
    }
}

/// NVIDIA's own library, which comes with its driver.
#[cfg(windows)]
mod card {
    use super::Load;
    use libloading::Library;
    use std::ffi::c_void;

    type Device = *mut c_void;

    pub struct Card(Library, Device);

    #[repr(C)]
    #[derive(Default)]
    struct Busy {
        card: u32,
        memory: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        all: u64,
        free: u64,
        used: u64,
    }

    pub fn open() -> Option<Card> {
        // SAFETY: the driver's own library, whose functions have been the same for ten years. It is asked by one
        // thread, and its first card is the only one of a computer that is for playing.
        unsafe {
            let library = Library::new("nvml.dll").ok()?;
            let start = library.get::<unsafe extern "C" fn() -> i32>(b"nvmlInit_v2\0").ok()?;
            if start() != 0 {
                return None;
            }
            let mut device = std::ptr::null_mut();
            let find = library
                .get::<unsafe extern "C" fn(u32, *mut Device) -> i32>(b"nvmlDeviceGetHandleByIndex_v2\0")
                .ok()?;
            let found = find(0, &mut device) == 0;
            found.then_some(Card(library, device))
        }
    }

    pub fn ask(Card(library, device): &Card, l: &mut Load) {
        let device = *device;
        // SAFETY: as in `open`; each function fills the record it is given.
        unsafe {
            let number = |name: &[u8]| {
                let f = library.get::<unsafe extern "C" fn(Device, *mut u32) -> i32>(name).ok()?;
                let mut v = 0;
                (f(device, &mut v) == 0).then_some(v as f32)
            };
            // The kind of clock or of heat comes before the place for the answer.
            let of_kind = |name: &[u8]| {
                let f = library.get::<unsafe extern "C" fn(Device, u32, *mut u32) -> i32>(name).ok()?;
                let mut v = 0;
                (f(device, 0, &mut v) == 0).then_some(v as f32)
            };
            l.card_power = number(b"nvmlDeviceGetPowerUsage\0").map(|w| w / 1000.0);
            l.card_heat = of_kind(b"nvmlDeviceGetTemperature\0");
            l.card_clock = of_kind(b"nvmlDeviceGetClockInfo\0");
            if let Ok(f) =
                library.get::<unsafe extern "C" fn(Device, *mut Busy) -> i32>(b"nvmlDeviceGetUtilizationRates\0")
            {
                let mut b = Busy::default();
                l.card = (f(device, &mut b) == 0).then_some(b.card as f32);
            }
            if let Ok(f) = library.get::<unsafe extern "C" fn(Device, *mut Memory) -> i32>(b"nvmlDeviceGetMemoryInfo\0")
            {
                let mut m = Memory::default();
                if f(device, &mut m) == 0 {
                    l.card_memory = Some((m.used as f64 / 1048576.0) as f32);
                    l.card_memory_all = Some((m.all as f64 / 1048576.0) as f32);
                }
            }
        }
    }
}

/// What AMD's driver writes in files, as on a Steam Deck.
#[cfg(unix)]
mod card {
    use super::Load;

    pub struct Card(std::path::PathBuf);

    pub fn open() -> Option<Card> {
        let cards = std::fs::read_dir("/sys/class/drm").ok()?;
        cards.flatten().map(|c| c.path().join("device")).find(|p| p.join("gpu_busy_percent").exists()).map(Card)
    }

    pub fn ask(Card(folder): &Card, l: &mut Load) {
        let read = |p: std::path::PathBuf| std::fs::read_to_string(p).ok()?.trim().parse::<f64>().ok();
        let here = |name: &str, by: f64| read(folder.join(name)).map(|v| (v / by) as f32);
        l.card = here("gpu_busy_percent", 1.0);
        l.card_memory = here("mem_info_vram_used", 1048576.0);
        l.card_memory_all = here("mem_info_vram_total", 1048576.0);
        let sensors = std::fs::read_dir(folder.join("hwmon")).ok().and_then(|mut d| d.next()).and_then(Result::ok);
        if let Some(s) = sensors.map(|s| s.path()) {
            l.card_heat = read(s.join("temp1_input")).map(|v| (v / 1000.0) as f32);
            l.card_power = read(s.join("power1_average")).map(|v| (v / 1e6) as f32);
            l.card_clock = read(s.join("freq1_input")).map(|v| (v / 1e6) as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_computer_tells_of_itself() {
        let a = system::processor().expect("times");
        let from = Instant::now();
        while from.elapsed() < Duration::from_millis(60) {
            std::hint::spin_loop();
        }
        let b = system::processor().expect("times");
        assert!(b.all > a.all && b.busy >= a.busy && b.ours >= a.ours, "{a:?} {b:?}");
        let mut l = Load::default();
        system::memory(&mut l);
        let (used, all, ours) = (l.memory.expect("used"), l.memory_all.expect("all"), l.memory_ours.expect("ours"));
        assert!(0.0 < ours && ours < used && used < all, "{l:?}");
    }
}
