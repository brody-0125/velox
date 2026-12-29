// Compiled only in disposable benchmark worktrees.
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Mutex,
};
use std::time::{Duration, Instant};

static DELAY: AtomicU64 = AtomicU64::new(0);
static STAGE: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static ACK: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static HTTP: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static QUEUE: Mutex<Vec<u64>> = Mutex::new(Vec::new());

pub fn reset(delay_us: u64) {
    DELAY.store(delay_us, Relaxed);
    for bucket in [&STAGE, &ACK, &HTTP, &QUEUE] {
        bucket.lock().unwrap().clear();
    }
}

pub struct Timer(Instant, &'static Mutex<Vec<u64>>);

impl Drop for Timer {
    fn drop(&mut self) {
        self.1.lock().unwrap().push(self.0.elapsed().as_nanos() as u64);
    }
}

pub fn disk(stage: bool) -> Timer {
    let timer = Timer(Instant::now(), if stage { &STAGE } else { &ACK });
    let delay = DELAY.load(Relaxed);
    if delay != 0 {
        std::thread::sleep(Duration::from_micros(delay));
    }
    timer
}

pub fn http() -> Timer {
    Timer(Instant::now(), &HTTP)
}

pub fn queued(ns: u64) {
    QUEUE.lock().unwrap().push(ns);
}

pub fn samples() -> [Vec<u64>; 4] {
    [&STAGE, &ACK, &HTTP, &QUEUE].map(|v| std::mem::take(&mut *v.lock().unwrap()))
}
