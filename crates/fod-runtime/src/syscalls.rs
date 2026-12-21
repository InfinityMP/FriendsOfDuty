//! System calls, by number.

use crate::error::*;
use crate::guest::{bytes, give, read, write};
use crate::kernel::*;
use crate::machine::{Call, HEAP};
use crate::{files, report, threads};
use fod_ppu::cpu::Cpu;
use fod_ppu::interp::time_base;
use std::collections::VecDeque;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LIST: &[(u32, &str, Call)] = &[
    (1, "sys_process_getpid", |_| 1),
    (43, "sys_ppu_thread_yield", |_| {
        std::thread::yield_now();
        0
    }),
    (44, "sys_ppu_thread_join", |c| threads::join(a(c, 0), a(c, 1)).into()),
    (47, "sys_ppu_thread_set_priority", |c| {
        let Some(t) = threads::find(a(c, 0)) else { return ESRCH.into() };
        t.priority.store(a(c, 1), Relaxed);
        0
    }),
    (48, "sys_ppu_thread_get_priority", |c| {
        let Some(t) = threads::find(a(c, 0)) else { return ESRCH.into() };
        write(a(c, 1), t.priority.load(Relaxed));
        0
    }),
    (49, "sys_ppu_thread_get_stack_information", |c| {
        let Some(t) = threads::find(threads::me()) else { return ESRCH.into() };
        write(a(c, 0), t.stack.0);
        write(a(c, 0) + 4, t.stack.1);
        0
    }),
    (90, "sys_semaphore_create", semaphore_create),
    (91, "sys_semaphore_destroy", destroy),
    (92, "sys_semaphore_wait", |c| semaphore_wait(a(c, 0), c.gpr[4], false)),
    (93, "sys_semaphore_trywait", |c| semaphore_wait(a(c, 0), 0, true)),
    (94, "sys_semaphore_post", |c| {
        let Some(Object::Semaphore(s)) = get(a(c, 0)) else { return ESRCH.into() };
        let n = a(c, 1) as i32;
        let r = s.value.change(|v| {
            if n <= 0 || i64::from(*v) + i64::from(n) > i64::from(s.max) {
                return EINVAL;
            }
            *v += n;
            OK
        });
        r.into()
    }),
    (100, "sys_mutex_create", |c| {
        let recursive = read::<u32>(a(c, 1) + 4) == 0x10;
        let m = GuestMutex { recursive, state: Wait::default() };
        write(a(c, 0), add(Object::Mutex(Arc::new(m))));
        0
    }),
    (101, "sys_mutex_destroy", destroy),
    (102, "sys_mutex_lock", |c| {
        let Some(Object::Mutex(m)) = get(a(c, 0)) else { return ESRCH.into() };
        m.lock(threads::me(), c.gpr[4]).into()
    }),
    (103, "sys_mutex_trylock", |c| {
        let Some(Object::Mutex(m)) = get(a(c, 0)) else { return ESRCH.into() };
        m.try_lock(threads::me()).into()
    }),
    (104, "sys_mutex_unlock", |c| {
        let Some(Object::Mutex(m)) = get(a(c, 0)) else { return ESRCH.into() };
        m.unlock(threads::me()).into()
    }),
    (105, "sys_cond_create", |c| {
        let Some(Object::Mutex(mutex)) = get(a(c, 1)) else { return ESRCH.into() };
        let k = GuestCondition { mutex, state: Wait::default() };
        write(a(c, 0), add(Object::Condition(Arc::new(k))));
        0
    }),
    (106, "sys_cond_destroy", destroy),
    (107, "sys_cond_wait", |c| {
        let Some(Object::Condition(k)) = get(a(c, 0)) else { return ESRCH.into() };
        k.wait(threads::me(), c.gpr[4]).into()
    }),
    (108, "sys_cond_signal", |c| signal(c, false)),
    (109, "sys_cond_signal_all", |c| signal(c, true)),
    (128, "sys_event_queue_create", |c| {
        let q = EventQueue { size: a(c, 3).clamp(1, 127) as usize, events: Wait::new(Some(VecDeque::new())) };
        write(a(c, 0), add(Object::Queue(Arc::new(q))));
        0
    }),
    (129, "sys_event_queue_destroy", |c| {
        let Some(Object::Queue(q)) = remove(a(c, 0)) else { return ESRCH.into() };
        q.events.change(|e| *e = None);
        0
    }),
    (130, "sys_event_queue_receive", |c| {
        let Some(Object::Queue(q)) = get(a(c, 0)) else { return ESRCH.into() };
        let got = q.events.until(c.gpr[5], |e| match e {
            None => Some(None),
            Some(e) => e.pop_front().map(Some),
        });
        match got {
            None => ETIMEDOUT.into(),
            Some(None) => ECANCELED.into(),
            Some(Some(e)) => {
                c.gpr[4..8].copy_from_slice(&e); // the game's side of the call stores them
                0
            }
        }
    }),
    (131, "sys_event_queue_tryreceive", |c| {
        let Some(Object::Queue(q)) = get(a(c, 0)) else { return ESRCH.into() };
        let most = a(c, 2) as usize;
        let got: Vec<Event> = q
            .events
            .change(|e| {
                e.as_mut().map(|e| {
                    let n = e.len().min(most);
                    e.drain(..n).collect()
                })
            })
            .unwrap_or_default();
        for (n, v) in got.iter().flatten().enumerate() {
            write(a(c, 1) + n as u32 * 8, *v);
        }
        write(a(c, 3), got.len() as u32);
        0
    }),
    (134, "sys_event_port_create", |c| {
        write(a(c, 0), add(Object::Port(Arc::new(EventPort { name: c.gpr[5], ..Default::default() }))));
        0
    }),
    (135, "sys_event_port_destroy", |c| match get(a(c, 0)) {
        Some(Object::Port(p)) if lock(&p.to).is_some() => EISCONN.into(),
        _ => destroy(c),
    }),
    (136, "sys_event_port_connect_local", |c| {
        let (Some(Object::Port(p)), Some(Object::Queue(q))) = (get(a(c, 0)), get(a(c, 1))) else {
            return ESRCH.into();
        };
        let mut to = lock(&p.to);
        if to.is_some() {
            return EISCONN.into();
        }
        *to = Some(q);
        0
    }),
    (137, "sys_event_port_disconnect", |c| {
        let Some(Object::Port(p)) = get(a(c, 0)) else { return ESRCH.into() };
        if lock(&p.to).take().is_some() { 0 } else { ENOTCONN.into() }
    }),
    (138, "sys_event_port_send", |c| {
        let Some(Object::Port(p)) = get(a(c, 0)) else { return ESRCH.into() };
        let source = if p.name == 0 { 1 << 32 | u64::from(a(c, 0)) } else { p.name };
        let to = lock(&p.to).clone();
        to.map_or(ENOTCONN, |q| q.send([source, c.gpr[4], c.gpr[5], c.gpr[6]])).into()
    }),
    (141, "sys_timer_usleep", |c| {
        std::thread::sleep(Duration::from_micros(c.gpr[3]));
        0
    }),
    (142, "sys_timer_sleep", |c| {
        std::thread::sleep(Duration::from_secs(c.gpr[3]));
        0
    }),
    (144, "sys_time_get_timezone", |c| {
        write(a(c, 0), 0i32);
        write(a(c, 1), 0i32);
        0
    }),
    (145, "sys_time_get_current_time", |c| {
        let t = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        write(a(c, 0), t.as_secs());
        write(a(c, 1), u64::from(t.subsec_nanos()));
        0
    }),
    (147, "sys_time_get_timebase_frequency", |_| 79_800_000),
    // The game's only SPU program copies memory for its graphics library, which does that itself when none is free.
    (160, "sys_raw_spu_create", |_| EAGAIN.into()),
    (169, "sys_spu_initialize", |_| 0),
    (348, "sys_memory_allocate", |c| {
        let align = if c.gpr[4] & 0x200 != 0 { 0x1_0000 } else { 0x10_0000 };
        let size = a(c, 0);
        if size == 0 || !size.is_multiple_of(align) {
            return EALIGN.into();
        }
        if size > MEMORY - HEAP.total().min(MEMORY) {
            return ENOMEM.into();
        }
        let Some(at) = HEAP.take(size, align) else { return ENOMEM.into() };
        write(a(c, 2), at);
        0
    }),
    (349, "sys_memory_free", |c| if HEAP.free(a(c, 0)) { 0 } else { EINVAL.into() }),
    (352, "sys_memory_get_user_memory_size", |c| {
        write(a(c, 0), MEMORY);
        write(a(c, 0) + 4, MEMORY - HEAP.total().min(MEMORY));
        0
    }),
    (402, "sys_tty_read", |c| {
        give(a(c, 3), 0u32);
        0
    }),
    (403, "sys_tty_write", |c| {
        // By lines: the game writes a line in pieces.
        static LINE: Mutex<String> = Mutex::new(String::new());
        let mut line = lock(&LINE);
        line.push_str(&String::from_utf8_lossy(bytes(a(c, 1), a(c, 2) as usize)));
        while let Some(end) = line.find('\n') {
            report::game(line[..end].trim_end());
            line.drain(..=end);
        }
        give(a(c, 3), a(c, 2));
        0
    }),
    (801, "sys_fs_open", files::open),
    (802, "sys_fs_read", files::read_file),
    (803, "sys_fs_write", files::write_file),
    (804, "sys_fs_close", files::close),
    (805, "sys_fs_opendir", files::open_folder),
    (806, "sys_fs_readdir", files::read_folder),
    (807, "sys_fs_closedir", files::close),
    (808, "sys_fs_stat", files::stat),
    (809, "sys_fs_fstat", files::stat_open),
    (811, "sys_fs_mkdir", files::make_folder),
    (812, "sys_fs_rename", files::rename),
    (813, "sys_fs_rmdir", files::remove_folder),
    (814, "sys_fs_unlink", files::remove),
    (817, "sys_fs_fcntl", files::control),
    (818, "sys_fs_lseek", files::seek),
    (831, "sys_fs_truncate", files::truncate),
    (832, "sys_fs_ftruncate", files::truncate_open),
    (834, "sys_fs_chmod", |_| 0),
];

/// What the console leaves a game: 213 MB, less what the program itself takes.
const MEMORY: u32 = 0x0D50_0000 - 0x01C0_0000;

/// The argument `n`, as 32 bits.
pub fn a(c: &Cpu, n: usize) -> u32 {
    c.gpr[3 + n] as u32
}

pub fn find(number: u32) -> Option<(&'static str, Call)> {
    let n = LIST.binary_search_by_key(&number, |l| l.0).ok()?;
    Some((LIST[n].1, LIST[n].2))
}

/// Microseconds since the console was started.
pub fn system_time() -> u64 {
    // It has never just been started: a time near 0 can be taken for "not set".
    time_base() * 10 / 798 + 60_000_000
}

fn destroy(c: &mut Cpu) -> u64 {
    if remove(a(c, 0)).is_some() { 0 } else { ESRCH.into() }
}

fn signal(c: &mut Cpu, all: bool) -> u64 {
    let Some(Object::Condition(k)) = get(a(c, 0)) else { return ESRCH.into() };
    k.signal(all);
    0
}

fn semaphore_create(c: &mut Cpu) -> u64 {
    let (first, max) = (a(c, 2) as i32, a(c, 3) as i32);
    if max <= 0 || first < 0 || first > max {
        return EINVAL.into();
    }
    write(a(c, 0), add(Object::Semaphore(Arc::new(Semaphore { max, value: Wait::new(first) }))));
    0
}

fn semaphore_wait(id: u32, micros: u64, only_try: bool) -> u64 {
    let Some(Object::Semaphore(s)) = get(id) else { return ESRCH.into() };
    let take = |v: &mut i32| (*v > 0).then(|| *v -= 1);
    if only_try {
        return s.value.change(take).map_or(EBUSY, |()| OK).into();
    }
    s.value.until(micros, take).map_or(ETIMEDOUT, |()| OK).into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_list_is_in_order() {
        assert!(super::LIST.is_sorted_by_key(|l| l.0));
    }
}
