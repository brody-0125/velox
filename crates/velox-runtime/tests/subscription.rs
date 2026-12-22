use velox_os_adapters::clock::{AgeError, CaptureTime, ClockPolicy, ClockTracker, FrameTime};
use velox_runtime::subscription::{
    Ingest, Latest, Observation, Position, Subscription, SubscriptionPolicy, Unavailable,
};

fn clock(domain: u8) -> ClockTracker {
    ClockTracker::new(
        [domain; 16],
        ClockPolicy {
            max_sample_age_ns: 100,
            max_holdover_age_ns: 100,
            max_uncertainty_ns: 100,
            holdover_drift_ppb: 0,
            history_capacity: 0,
        },
    )
    .unwrap()
}

fn policy() -> SubscriptionPolicy {
    SubscriptionPolicy {
        source: 7,
        signal_id: 1,
        unit: "unit".into(),
        min: 0.0,
        max: 100.0,
        ttl_ns: 100,
        recovery_samples: 3,
        max_rate: None,
    }
}

fn observation(c: &ClockTracker, seq: u64, ns: u64) -> Observation<'static> {
    Observation {
        source: 7,
        signal_id: 1,
        position: Position {
            generation: 1,
            sequence: seq,
        },
        unit: "unit",
        value: 12.0,
        valid: true,
        time: FrameTime {
            capture: CaptureTime::Measured {
                at: c.stamp(ns),
                uncertainty_ns: 0,
            },
            ingest: c.stamp(ns),
        },
    }
}

#[test]
fn quiet_source_expires_at_capture_bound_and_requires_three_good_observations() {
    let c = clock(1);
    let mut sub = Subscription::new(policy()).unwrap();
    assert_eq!(sub.advance(c.stamp(0), Some(0)), Latest::NoData);
    for seq in 1..=3 {
        assert_eq!(
            sub.observe(observation(&c, seq, seq * 10), c.stamp(seq * 10), Some(0)),
            Ingest::Accepted
        );
        if seq < 3 {
            assert_eq!(
                sub.advance(c.stamp(seq * 10), Some(0)),
                Latest::Recovering {
                    good: seq as u32,
                    required: 3
                }
            );
        }
    }
    assert!(matches!(
        sub.advance(c.stamp(129), Some(1)),
        Latest::Fresh { value: 12.0, .. }
    ));
    assert_eq!(
        sub.advance(c.stamp(129), Some(2)),
        Latest::Unavailable(Unavailable::Expired)
    );
    assert_eq!(
        sub.observe(observation(&c, 4, 130), c.stamp(130), Some(0)),
        Ingest::Accepted
    );
    assert_eq!(
        sub.advance(c.stamp(130), Some(0)),
        Latest::Recovering {
            good: 1,
            required: 3
        }
    );
}

#[test]
fn duplicate_and_old_generation_do_not_repopulate_or_count_toward_recovery() {
    let c = clock(1);
    let mut sub = Subscription::new(policy()).unwrap();
    let original = observation(&c, 10, 10);
    assert_eq!(
        sub.observe(original, c.stamp(10), Some(0)),
        Ingest::Accepted
    );
    assert_eq!(
        sub.observe(original, c.stamp(20), Some(0)),
        Ingest::Duplicate
    );
    assert_eq!(
        sub.observe(observation(&c, 9, 20), c.stamp(20), Some(0)),
        Ingest::OutOfOrder
    );
    let mut restarted = observation(&c, 0, 30);
    restarted.position.generation = 2;
    assert_eq!(
        sub.observe(restarted, c.stamp(30), Some(0)),
        Ingest::Accepted
    );
    assert_eq!(
        sub.observe(observation(&c, 999, 40), c.stamp(40), Some(0)),
        Ingest::OutOfOrder
    );
    assert_eq!(
        sub.advance(c.stamp(40), Some(0)),
        Latest::Recovering {
            good: 1,
            required: 3
        }
    );
    assert_eq!(
        sub.observe(restarted, c.stamp(131), Some(0)),
        Ingest::Duplicate
    );
    assert_eq!(
        sub.advance(c.stamp(131), Some(0)),
        Latest::Unavailable(Unavailable::Expired)
    );
}

#[test]
fn invalid_value_or_unit_revokes_latest_and_invalid_position_cannot_replay() {
    let c = clock(1);
    let mut sub = Subscription::new(SubscriptionPolicy {
        recovery_samples: 1,
        ..policy()
    })
    .unwrap();
    assert_eq!(
        sub.observe(observation(&c, 1, 10), c.stamp(10), Some(0)),
        Ingest::Accepted
    );
    for (offset, (value, valid, unit, reason)) in [
        (0.0, false, "unit", Unavailable::InvalidValue),
        (f64::NAN, true, "unit", Unavailable::InvalidValue),
        (101.0, true, "unit", Unavailable::InvalidValue),
        (12.0, true, "other", Unavailable::InvalidUnit),
    ]
    .into_iter()
    .enumerate()
    {
        let seq = offset as u64 + 2;
        let mut bad = observation(&c, seq, seq * 10);
        bad.value = value;
        bad.valid = valid;
        bad.unit = unit;
        assert_eq!(
            sub.observe(bad, c.stamp(seq * 10), Some(0)),
            Ingest::Rejected(reason)
        );
        assert_eq!(
            sub.advance(c.stamp(seq * 10), Some(0)),
            Latest::Unavailable(reason)
        );
        assert_eq!(
            sub.observe(observation(&c, seq, seq * 10), c.stamp(seq * 10), Some(0)),
            Ingest::Duplicate
        );
    }
}

#[test]
fn missing_uncertainty_or_capture_evidence_never_uses_ingest_as_capture() {
    let c = clock(1);
    let mut sub = Subscription::new(policy()).unwrap();
    let mut obs = observation(&c, 1, 10);
    obs.time.capture = CaptureTime::Unknown;
    assert_eq!(
        sub.observe(obs, c.stamp(10), Some(0)),
        Ingest::Rejected(Unavailable::CaptureAge(AgeError::UnknownCapture))
    );
    assert_eq!(
        sub.observe(observation(&c, 2, 20), c.stamp(20), None),
        Ingest::Rejected(Unavailable::UnknownClockUncertainty)
    );
    let mut bounded = observation(&c, 3, 30);
    bounded.time.capture = CaptureTime::BoundedGatewayDelay { max_delay_ns: 101 };
    assert_eq!(
        sub.observe(bounded, c.stamp(30), Some(0)),
        Ingest::Rejected(Unavailable::Expired)
    );
}

#[test]
fn rate_check_uses_minimum_elapsed_bound_and_rejects_overlap() {
    let c = clock(1);
    let mut sub = Subscription::new(SubscriptionPolicy {
        ttl_ns: 5_000_000_000,
        max_rate: Some(2.0),
        ..policy()
    })
    .unwrap();
    assert_eq!(
        sub.observe(
            observation(&c, 1, 1_000_000_000),
            c.stamp(1_000_000_000),
            Some(0)
        ),
        Ingest::Accepted
    );
    let mut next = observation(&c, 2, 2_000_000_000);
    next.value = 13.0;
    assert_eq!(
        sub.observe(next, c.stamp(2_000_000_000), Some(0)),
        Ingest::Accepted
    );
    let excessively_fast = observation(&c, 3, 2_100_000_000);
    assert_eq!(
        sub.observe(excessively_fast, c.stamp(2_100_000_000), Some(0)),
        Ingest::Rejected(Unavailable::RateExceeded)
    );
    let restart = observation(&c, 4, 2_200_000_000);
    assert_eq!(
        sub.observe(restart, c.stamp(2_200_000_000), Some(0)),
        Ingest::Accepted
    );
    let mut overlapping = observation(&c, 5, 2_300_000_000);
    overlapping.time.capture = CaptureTime::Measured {
        at: c.stamp(2_300_000_000),
        uncertainty_ns: 200_000_000,
    };
    assert_eq!(
        sub.observe(overlapping, c.stamp(2_300_000_000), Some(0)),
        Ingest::Rejected(Unavailable::RateUnproven)
    );
}

#[test]
fn mismatched_stream_and_late_capture_do_not_replace_current_good_value() {
    let c = clock(1);
    let mut sub = Subscription::new(SubscriptionPolicy {
        recovery_samples: 1,
        ..policy()
    })
    .unwrap();
    assert_eq!(
        sub.observe(observation(&c, 1, 20), c.stamp(20), Some(0)),
        Ingest::Accepted
    );
    let mut unrelated = observation(&c, 9, 30);
    unrelated.source = 8;
    assert_eq!(
        sub.observe(unrelated, c.stamp(30), Some(0)),
        Ingest::WrongStream
    );
    assert!(matches!(
        sub.advance(c.stamp(30), Some(0)),
        Latest::Fresh { .. }
    ));
    assert_eq!(
        sub.observe(observation(&c, 2, 19), c.stamp(30), Some(0)),
        Ingest::Rejected(Unavailable::LateCapture)
    );
    assert_eq!(
        sub.advance(c.stamp(30), Some(0)),
        Latest::Unavailable(Unavailable::LateCapture)
    );
}

#[test]
fn clock_discontinuity_invalidates_candidate_but_keeps_source_watermark() {
    let c = clock(1);
    let next_clock = clock(2);
    let mut sub = Subscription::new(SubscriptionPolicy {
        recovery_samples: 1,
        ..policy()
    })
    .unwrap();
    assert_eq!(
        sub.observe(observation(&c, 3, 20), c.stamp(20), Some(0)),
        Ingest::Accepted
    );
    assert_eq!(
        sub.advance(c.stamp(19), Some(0)),
        Latest::Unavailable(Unavailable::ClockDiscontinuity)
    );
    assert_eq!(
        sub.advance(next_clock.stamp(1), Some(0)),
        Latest::Unavailable(Unavailable::ClockDiscontinuity)
    );
    assert_eq!(
        sub.observe(observation(&next_clock, 2, 2), next_clock.stamp(2), Some(0)),
        Ingest::OutOfOrder
    );
    assert_eq!(
        sub.observe(observation(&c, 4, 3), next_clock.stamp(3), Some(0)),
        Ingest::Rejected(Unavailable::CaptureAge(AgeError::EpochMismatch))
    );
    assert_eq!(
        sub.observe(observation(&next_clock, 5, 4), next_clock.stamp(4), Some(0)),
        Ingest::Accepted
    );
}
