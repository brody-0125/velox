//! Public handoff from an embedded wheel fixture to capture-age evaluation.
use velox_os_adapters::clock::{CaptureTime, ClockPolicy, ClockTracker};
use velox_runtime::measurement::{Accuracy, Binding, BoundSource, RawAccuracy, RawResult, Sample};
use velox_runtime::subscription::{
    Ingest, Latest, Observation, Subscription, SubscriptionPolicy, Unavailable,
};

const MODEL: &str = include_str!("../../../../canonical_model/signals.yaml");

#[test]
fn wheel_reference_preserves_error_and_queue_delay_through_the_quality_boundary() {
    let binding = Binding {
        channel: "front_left",
        signal_id: 105,
        unit: "m/s",
        scale: -3,
    };
    let source = BoundSource::new(MODEL, "1.1", "eit-source/1", 7, 1, &[binding]).unwrap();
    let clock = ClockTracker::new(
        [1; 16],
        ClockPolicy {
            max_sample_age_ns: 0,
            max_holdover_age_ns: 0,
            max_uncertainty_ns: 0,
            holdover_drift_ppb: 0,
            history_capacity: 0,
        },
    )
    .unwrap();
    let raw = RawResult::Reading {
        raw: 12500,
        scale: -3,
        accuracy: RawAccuracy::Symmetric {
            bias: 0,
            deviation: 3,
            scale: -1,
        },
    };
    let capture = CaptureTime::BoundedGatewayDelay {
        max_delay_ns: 80_000_000,
    };
    let item = source
        .capture("front_left", 1, "m/s", raw, capture)
        .unwrap();
    let m = source.receive(item, clock.stamp(80_000_000)).unwrap();
    let Sample::Reading { value, accuracy } = m.sample else {
        panic!("expected a numeric wheel reading");
    };
    assert_eq!(value, 12.5);
    assert_eq!(
        accuracy,
        Accuracy::Symmetric {
            bias: 0.0,
            deviation: 0.3,
        }
    );

    // The caller cannot replace gateway receipt time with dequeue time.
    let mut sub = Subscription::new(SubscriptionPolicy {
        source: 7,
        signal_id: 105,
        unit: "m/s".into(),
        min: 0.0,
        max: 100.0,
        ttl_ns: 100_000_000,
        recovery_samples: 1,
        max_rate: None,
    })
    .unwrap();
    let observation = Observation {
        source: m.source_id,
        signal_id: m.signal_id,
        position: m.position,
        unit: m.unit,
        value,
        valid: true,
        time: m.time,
    };
    let boundary = clock.stamp(100_000_000);
    assert_eq!(
        sub.observe(observation, boundary, Some(0)),
        Ingest::Accepted
    );
    let Latest::Fresh { age, .. } = sub.advance(boundary, Some(0)) else {
        panic!("the TTL endpoint must be included");
    };
    assert_eq!(age.max_ns, 100_000_000);
    assert_eq!(
        sub.advance(clock.stamp(100_000_001), Some(0)),
        Latest::Unavailable(Unavailable::Expired)
    );
}
