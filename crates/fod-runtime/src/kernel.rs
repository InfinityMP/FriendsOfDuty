//! What the game's threads wait on: locks, conditions, semaphores and event queues.

use crate::error::*;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A state, and who waits for it to change.
#[derive(Default)]
pub struct Wait<T> {
    state: Mutex<T>,
    changed: Condvar,
}

impl<T> Wait<T> {
    pub fn new(state: T) -> Self {
        Self { state: Mutex::new(state), changed: Condvar::new() }
    }

    /// Changes the state and wakes those who wait.
    pub fn change<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let r = f(&mut lock(&self.state));
        self.changed.notify_all();
        r
    }

    /// Waits until `f` gives something. `micros` 0 is for ever, as in the console's calls.
    pub fn until<R>(&self, micros: u64, mut f: impl FnMut(&mut T) -> Option<R>) -> Option<R> {
        let end = (micros != 0).then(|| Instant::now() + Duration::from_micros(micros));
        let mut state = lock(&self.state);
        loop {
            if let Some(r) = f(&mut state) {
                return Some(r);
            }
            state = match end {
                None => self.changed.wait(state).unwrap_or_else(PoisonError::into_inner),
                Some(end) => {
                    let left = end.checked_duration_since(Instant::now())?;
                    self.changed.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0
                }
            };
        }
    }
}

#[derive(Default)]
pub struct Owned {
    pub owner: u32,
    pub count: u32,
}

pub struct GuestMutex {
    pub recursive: bool,
    pub state: Wait<Owned>,
}

impl GuestMutex {
    pub fn lock(&self, me: u32, micros: u64) -> u32 {
        let got = self.state.until(micros, |s| {
            if s.owner == me {
                return Some(if self.recursive {
                    s.count += 1;
                    OK
                } else {
                    EDEADLK
                });
            }
            (s.count == 0).then(|| {
                *s = Owned { owner: me, count: 1 };
                OK
            })
        });
        got.unwrap_or(ETIMEDOUT)
    }

    pub fn try_lock(&self, me: u32) -> u32 {
        self.state.change(|s| match (s.count, s.owner == me) {
            (0, _) => {
                *s = Owned { owner: me, count: 1 };
                OK
            }
            (_, true) if self.recursive => {
                s.count += 1;
                OK
            }
            (_, true) => EDEADLK,
            _ => EBUSY,
        })
    }

    pub fn unlock(&self, me: u32) -> u32 {
        self.state.change(|s| {
            if s.owner != me || s.count == 0 {
                return EPERM;
            }
            s.count -= 1;
            if s.count == 0 {
                s.owner = 0;
            }
            OK
        })
    }
}

#[derive(Default)]
pub struct Queue {
    next: u64,
    waiting: VecDeque<u64>,
}

pub struct GuestCondition {
    pub mutex: Arc<GuestMutex>,
    pub state: Wait<Queue>,
}

impl GuestCondition {
    pub fn wait(&self, me: u32, micros: u64) -> u32 {
        let ticket = self.state.change(|q| {
            q.next += 1;
            q.waiting.push_back(q.next);
            q.next
        });
        // Let go of the mutex whole, however often it is held, and take it back the same.
        let count = self.mutex.state.change(|s| {
            if s.owner != me || s.count == 0 {
                return 0;
            }
            std::mem::take(s).count
        });
        if count == 0 {
            self.state.change(|q| q.waiting.retain(|&t| t != ticket));
            return EPERM;
        }
        let woken = self.state.until(micros, |q| (!q.waiting.contains(&ticket)).then_some(()));
        if woken.is_none() {
            self.state.change(|q| q.waiting.retain(|&t| t != ticket));
        }
        self.mutex.state.until(0, |s| (s.count == 0).then(|| *s = Owned { owner: me, count }));
        if woken.is_some() { OK } else { ETIMEDOUT }
    }

    pub fn signal(&self, all: bool) {
        self.state.change(|q| {
            let n = if all { q.waiting.len() } else { 1 };
            q.waiting.drain(..n.min(q.waiting.len()));
        });
    }
}

pub struct Semaphore {
    pub max: i32,
    pub value: Wait<i32>,
}

pub type Event = [u64; 4];

pub struct EventQueue {
    pub size: usize,
    /// `None` once destroyed.
    pub events: Wait<Option<VecDeque<Event>>>,
}

impl EventQueue {
    pub fn send(&self, e: Event) -> u32 {
        self.events.change(|q| match q {
            None => ENOTCONN,
            Some(q) if q.len() >= self.size => EBUSY,
            Some(q) => {
                q.push_back(e);
                OK
            }
        })
    }
}

#[derive(Default)]
pub struct EventPort {
    pub name: u64,
    pub to: Mutex<Option<Arc<EventQueue>>>,
}

#[derive(Clone)]
pub enum Object {
    Mutex(Arc<GuestMutex>),
    Condition(Arc<GuestCondition>),
    Semaphore(Arc<Semaphore>),
    Queue(Arc<EventQueue>),
    Port(Arc<EventPort>),
}

static OBJECTS: RwLock<Option<HashMap<u32, Object>>> = RwLock::new(None);
static NEXT: AtomicU32 = AtomicU32::new(0x100);

/// A new number for something the game keeps by number.
pub fn number() -> u32 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn add(o: Object) -> u32 {
    let id = number();
    OBJECTS.write().unwrap_or_else(PoisonError::into_inner).get_or_insert_default().insert(id, o);
    id
}

pub fn get(id: u32) -> Option<Object> {
    OBJECTS.read().unwrap_or_else(PoisonError::into_inner).as_ref()?.get(&id).cloned()
}

pub fn remove(id: u32) -> Option<Object> {
    OBJECTS.write().unwrap_or_else(PoisonError::into_inner).as_mut()?.remove(&id)
}
