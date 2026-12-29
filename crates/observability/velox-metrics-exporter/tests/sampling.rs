use velox_metrics_exporter::adaptive_sampler::SampleDecision;
use velox_metrics_exporter::{AdaptiveEdgeSampler, SpanSampleInput};
use velox_metrics_ns::OtelTraceContext;

#[test]
fn exporter_paths_preserve_sampling_identity_and_priority() {
    use SampleDecision::{Drop, EmitBatch, EmitImmediate};

    let sampler: velox_metrics_ns::sampling::AdaptiveEdgeSampler = AdaptiveEdgeSampler::new(500);
    let mut input = SpanSampleInput {
        ctx: OtelTraceContext::root(42, 1, 1).unwrap(),
        is_error: false,
        is_quarantined: false,
        is_anti_rollback_err: false,
        shm_drop_delta: 0,
        spool_tmpfs_fallback_delta: 0,
        time_trusted: true,
    };
    assert_eq!(sampler.decide(&input), Drop);
    input.ctx = OtelTraceContext::root(42, 9, 1).unwrap();
    assert_eq!(sampler.decide(&input), EmitBatch);

    input.time_trusted = false;
    assert_eq!(sampler.decide(&input), EmitImmediate("UNTRUSTED_TIME"));
    input.is_error = true;
    assert_eq!(sampler.decide(&input), EmitImmediate("SPAN_ERROR"));
    input.spool_tmpfs_fallback_delta = 1;
    assert_eq!(
        sampler.decide(&input),
        EmitImmediate("SPOOL_TMPFS_FALLBACK")
    );
    input.shm_drop_delta = 1;
    assert_eq!(sampler.decide(&input), EmitImmediate("SHM_FRAME_LOSS"));
    input.is_anti_rollback_err = true;
    assert_eq!(sampler.decide(&input), EmitImmediate("ANTI_ROLLBACK_ERR"));
    input.is_quarantined = true;
    let expected = EmitImmediate("WASM_MODULE_QUARANTINE");
    assert_eq!(sampler.decide(&input), expected);
}
