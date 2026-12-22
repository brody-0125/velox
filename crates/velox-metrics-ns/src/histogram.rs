use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HistogramSnapshot {
    pub metric_name: String,
    pub buckets: Vec<u64>,
    pub count: u64,
    pub sum_ns: u64,
    pub max_ns: u64,
}
impl HistogramSnapshot {
    /// Approximate upper bound for the percentile of log2 buckets.
    pub fn percentile_upper_bound(&self, numerator: u64, denominator: u64) -> Option<u64> {
        if self.count == 0 || denominator == 0 || numerator == 0 || numerator > denominator {
            return None;
        }
        let target = ((u128::from(self.count) * u128::from(numerator))
            .div_ceil(u128::from(denominator))) as u64;
        let mut seen = 0u64;
        for (i, &n) in self.buckets.iter().enumerate() {
            seen = seen.saturating_add(n);
            if seen >= target {
                return Some(if i == self.buckets.len() - 1 {
                    self.max_ns
                } else {
                    (1u64.checked_shl((i + 1) as u32).unwrap_or(0))
                        .saturating_sub(1)
                        .min(self.max_ns)
                });
            }
        }
        Some(self.max_ns)
    }
}
pub struct LatencyHistogramNs {
    buckets: [AtomicU64; 28],
    sum_ns: AtomicU64,
    max_ns: AtomicU64,
}
impl Default for LatencyHistogramNs {
    fn default() -> Self {
        Self::new()
    }
}
impl LatencyHistogramNs {
    pub const fn new() -> Self {
        Self {
            buckets: [const { AtomicU64::new(0) }; 28],
            sum_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
        }
    }
    pub fn record_ns(&self, delta: u64) {
        let i = if delta <= 1 {
            0
        } else {
            (63 - delta.leading_zeros() as usize).min(27)
        };
        self.buckets[i].fetch_add(1, Ordering::Relaxed);
        let mut sum = self.sum_ns.load(Ordering::Relaxed);
        loop {
            match self.sum_ns.compare_exchange_weak(
                sum,
                sum.saturating_add(delta),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => sum = actual,
            }
        }
        self.max_ns.fetch_max(delta, Ordering::Relaxed);
    }
    pub fn measure<F: FnOnce() -> R, R>(&self, f: F) -> R {
        let start = std::time::Instant::now();
        let result = f();
        self.record_ns(start.elapsed().as_nanos().min(u64::MAX as u128) as u64);
        result
    }
    /// A concurrent snapshot is approximate: counters are individually swapped, not transactionally sampled.
    pub fn take_snapshot(&self, name: &str) -> HistogramSnapshot {
        let buckets: Vec<_> = self
            .buckets
            .iter()
            .map(|v| v.swap(0, Ordering::Relaxed))
            .collect();
        let count = buckets.iter().fold(0u64, |a, b| a.saturating_add(*b));
        HistogramSnapshot {
            metric_name: name.into(),
            buckets,
            count,
            sum_ns: self.sum_ns.swap(0, Ordering::Relaxed),
            max_ns: self.max_ns.swap(0, Ordering::Relaxed),
        }
    }
}
pub struct LockFreeLogHistogram {
    buckets: [AtomicU64; 32],
}
impl Default for LockFreeLogHistogram {
    fn default() -> Self {
        Self::new()
    }
}
impl LockFreeLogHistogram {
    pub const fn new() -> Self {
        Self {
            buckets: [const { AtomicU64::new(0) }; 32],
        }
    }
    pub const fn bucket_index(delta: u64) -> usize {
        if delta <= 1 {
            0
        } else {
            let i = 63 - delta.leading_zeros() as usize;
            if i >= 32 {
                31
            } else {
                i
            }
        }
    }
    pub fn record(&self, delta: u64) {
        self.buckets[Self::bucket_index(delta)].fetch_add(1, Ordering::Relaxed);
    }
    pub fn snapshot(&self) -> [u64; 32] {
        std::array::from_fn(|i| self.buckets[i].load(Ordering::Relaxed))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn count_and_tail_bound() {
        let h = LatencyHistogramNs::new();
        for x in [0, 1, 2, 4, 1000, u64::MAX] {
            h.record_ns(x)
        }
        let s = h.take_snapshot("decode");
        assert_eq!(s.count, 6);
        assert_eq!(s.max_ns, u64::MAX);
        assert_eq!(s.percentile_upper_bound(999, 1000), Some(u64::MAX));
        assert_eq!(h.take_snapshot("decode").count, 0);
    }
    #[test]
    fn fixed_log_bounds() {
        let h = LockFreeLogHistogram::new();
        h.record(0);
        h.record(u64::MAX);
        assert_eq!(h.snapshot()[0], 1);
        assert_eq!(h.snapshot()[31], 1);
    }
}
