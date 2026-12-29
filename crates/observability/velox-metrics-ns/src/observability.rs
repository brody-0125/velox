use std::sync::atomic::{AtomicU64, Ordering};
pub const HDR_LITE_BUCKETS: usize = 64;
pub struct HdrLiteHistogram {
    buckets: [AtomicU64; HDR_LITE_BUCKETS],
}
impl Default for HdrLiteHistogram {
    fn default() -> Self {
        Self::new()
    }
}
impl HdrLiteHistogram {
    pub const fn new() -> Self {
        Self {
            buckets: [const { AtomicU64::new(0) }; HDR_LITE_BUCKETS],
        }
    }
    pub const fn bucket_index(ns: u64) -> usize {
        if ns <= 1 {
            return 0;
        }
        let msb = 63 - ns.leading_zeros() as usize;
        let sub = ((ns >> (msb - 1)) & 1) as usize;
        let idx = (msb << 1) | sub;
        if idx >= 64 {
            63
        } else {
            idx
        }
    }
    pub fn record(&self, ns: u64) {
        self.buckets[Self::bucket_index(ns)].fetch_add(1, Ordering::Relaxed);
    }
    pub fn snapshot(&self) -> [u64; HDR_LITE_BUCKETS] {
        std::array::from_fn(|i| self.buckets[i].load(Ordering::Relaxed))
    }
}
pub struct FaultCounters {
    pub shm_drop_newest: AtomicU64,
    pub spool_tmpfs_fallbacks: AtomicU64,
    pub wasm_fuel_exhausted: AtomicU64,
    pub wasm_epoch_timeout: AtomicU64,
    pub egress_policy_blocked: AtomicU64,
    pub urgent_audit_flushes: AtomicU64,
}
impl Default for FaultCounters {
    fn default() -> Self {
        Self::new()
    }
}
impl FaultCounters {
    pub const fn new() -> Self {
        Self {
            shm_drop_newest: AtomicU64::new(0),
            spool_tmpfs_fallbacks: AtomicU64::new(0),
            wasm_fuel_exhausted: AtomicU64::new(0),
            wasm_epoch_timeout: AtomicU64::new(0),
            egress_policy_blocked: AtomicU64::new(0),
            urgent_audit_flushes: AtomicU64::new(0),
        }
    }
    pub fn inc(c: &AtomicU64) {
        c.fetch_add(1, Ordering::Relaxed);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn buckets_monotone_and_saturated() {
        let mut last = 0;
        for x in 0..10000 {
            let i = HdrLiteHistogram::bucket_index(x);
            assert!(i >= last);
            last = i;
        }
        let h = HdrLiteHistogram::new();
        h.record(u64::MAX);
        assert_eq!(h.snapshot()[63], 1);
        let faults = FaultCounters::new();
        FaultCounters::inc(&faults.shm_drop_newest);
        assert_eq!(faults.shm_drop_newest.load(Ordering::Relaxed), 1);
        assert_eq!(faults.egress_policy_blocked.load(Ordering::Relaxed), 0);
    }
}
