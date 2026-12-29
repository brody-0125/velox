//! Deterministic trace selection shared by replay and export.
use crate::OtelTraceContext;
#[derive(Debug, Clone, Copy)]
pub struct SpanSampleInput {
    pub ctx: OtelTraceContext,
    pub is_error: bool,
    pub is_quarantined: bool,
    pub is_anti_rollback_err: bool,
    pub shm_drop_delta: u64,
    pub spool_tmpfs_fallback_delta: u64,
    pub time_trusted: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleDecision {
    Drop,
    EmitBatch,
    EmitImmediate(&'static str),
}
pub struct AdaptiveEdgeSampler {
    normal_rate_bps: u16,
}
impl AdaptiveEdgeSampler {
    pub fn new(bps: u16) -> Self {
        Self {
            normal_rate_bps: bps.min(10000),
        }
    }
    pub fn decide(&self, i: &SpanSampleInput) -> SampleDecision {
        if i.is_quarantined {
            return SampleDecision::EmitImmediate("WASM_MODULE_QUARANTINE");
        }
        if i.is_anti_rollback_err {
            return SampleDecision::EmitImmediate("ANTI_ROLLBACK_ERR");
        }
        if i.shm_drop_delta > 0 {
            return SampleDecision::EmitImmediate("SHM_FRAME_LOSS");
        }
        if i.spool_tmpfs_fallback_delta > 0 {
            return SampleDecision::EmitImmediate("SPOOL_TMPFS_FALLBACK");
        }
        if i.is_error {
            return SampleDecision::EmitImmediate("SPAN_ERROR");
        }
        if !i.time_trusted {
            return SampleDecision::EmitImmediate("UNTRUSTED_TIME");
        }
        let lo = u64::from_be_bytes(i.ctx.trace_id[8..].try_into().unwrap());
        let hi = u64::from_be_bytes(i.ctx.trace_id[..8].try_into().unwrap());
        let mut z = (lo ^ hi.rotate_left(17)).wrapping_add(0x9e3779b97f4a7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        if (z ^ (z >> 31)) % 10000 < u64::from(self.normal_rate_bps) {
            SampleDecision::EmitBatch
        } else {
            SampleDecision::Drop
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deterministic_sampling_and_anomalies() {
        let a = AdaptiveEdgeSampler::new(500);
        let mut num = 0;
        for seq in 0..10000 {
            let i = SpanSampleInput {
                ctx: OtelTraceContext::root(42, seq, 1).unwrap(),
                is_error: false,
                is_quarantined: false,
                is_anti_rollback_err: false,
                shm_drop_delta: 0,
                spool_tmpfs_fallback_delta: 0,
                time_trusted: true,
            };
            let d = a.decide(&i);
            if d == SampleDecision::EmitBatch {
                num += 1
            }
            let mut c = i;
            c.ctx = i.ctx.child(2u64.to_be_bytes()).unwrap();
            assert_eq!(d, a.decide(&c));
            c.is_quarantined = true;
            assert!(matches!(
                AdaptiveEdgeSampler::new(0).decide(&c),
                SampleDecision::EmitImmediate(_)
            ));
        }
        assert!((350..650).contains(&num));
    }
}
