use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NsTraceEvent {
    pub ts_boot_ms: u64,
    pub stage_id: u16,
    pub delta_ns: u64,
    pub flags: u16,
}
#[repr(align(64))]
struct Padded<T>(T);
pub struct SpscTraceRing<const N: usize> {
    slots: [AtomicU64; N],
    head: Padded<AtomicUsize>,
    tail: Padded<AtomicUsize>,
    dropped: Padded<AtomicU64>,
}
pub struct TraceProducer<'a, const N: usize> {
    ring: &'a SpscTraceRing<N>,
}
pub struct TraceConsumer<'a, const N: usize> {
    ring: &'a SpscTraceRing<N>,
}
impl<const N: usize> Default for SpscTraceRing<N> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const N: usize> SpscTraceRing<N> {
    pub const fn new() -> Self {
        assert!(N > 0);
        Self {
            slots: [const { AtomicU64::new(0) }; N],
            head: Padded(AtomicUsize::new(0)),
            tail: Padded(AtomicUsize::new(0)),
            dropped: Padded(AtomicU64::new(0)),
        }
    }
    pub fn split(&mut self) -> (TraceProducer<'_, N>, TraceConsumer<'_, N>) {
        (TraceProducer { ring: self }, TraceConsumer { ring: self })
    }
}
impl<const N: usize> TraceProducer<'_, N> {
    pub fn push_packed(&mut self, stage: u16, delta: u64) -> bool {
        let r = self.ring;
        let h = r.head.0.load(Ordering::Relaxed);
        let t = r.tail.0.load(Ordering::Acquire);
        // Never truncate an oversized timing measurement.
        if h.wrapping_sub(t) >= N || delta > 0xffff_ffff_ffff {
            r.dropped.0.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        r.slots[h % N].store((u64::from(stage) << 48) | delta, Ordering::Relaxed);
        r.head.0.store(h.wrapping_add(1), Ordering::Release);
        true
    }
}
impl<const N: usize> TraceConsumer<'_, N> {
    pub fn dropped(&self) -> u64 {
        self.ring.dropped.0.load(Ordering::Relaxed)
    }
    pub fn drain_up_to(&mut self, max: usize) -> Vec<(u16, u64)> {
        let r = self.ring;
        let mut out = Vec::new();
        let mut t = r.tail.0.load(Ordering::Relaxed);
        let h = r.head.0.load(Ordering::Acquire);
        while t != h && out.len() < max {
            let packed = r.slots[t % N].load(Ordering::Relaxed);
            out.push(((packed >> 48) as u16, packed & 0xffff_ffff_ffff));
            t = t.wrapping_add(1);
        }
        r.tail.0.store(t, Ordering::Release);
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_and_wrap() {
        let mut r = SpscTraceRing::<2>::new();
        let (mut p, mut c) = r.split();
        assert!(p.push_packed(1, 5));
        assert!(p.push_packed(2, 6));
        assert!(!p.push_packed(3, 7));
        assert_eq!(c.drain_up_to(1), vec![(1, 5)]);
        assert!(p.push_packed(3, 7));
        assert_eq!(c.drain_up_to(8), vec![(2, 6), (3, 7)]);
        assert!(!p.push_packed(4, u64::MAX));
        assert_eq!(c.dropped(), 2);
    }
    #[test]
    fn producer_consumer_scoped_threads() {
        let mut r = SpscTraceRing::<16>::new();
        let (mut p, mut c) = r.split();
        std::thread::scope(|s| {
            let w = s.spawn(move || {
                for n in 0..1000 {
                    while !p.push_packed(7, n) {
                        std::thread::yield_now();
                    }
                }
            });
            let reader = s.spawn(move || {
                let mut n = 0;
                while n < 1000 {
                    for (id, val) in c.drain_up_to(16) {
                        assert_eq!((id, val), (7, n));
                        n += 1;
                    }
                    std::thread::yield_now();
                }
            });
            w.join().unwrap();
            reader.join().unwrap();
        });
    }
}
