//! Public API check for the **numeric** subset of the shared fixture.
//! The full receiver owns structural validation, source sessions and withdrawals.
use serde_json::Value;
use velox_os_adapters::clock::{CaptureTime, ClockPolicy, ClockTracker, FrameTime};
use velox_runtime::subscription::{
    Ingest, Latest, Observation, Position, Subscription, SubscriptionPolicy, Unavailable,
};

const RESTART: &str = include_str!("../../../../tests/embedded/restart.jsonl");

fn number(v: &Value) -> u64 {
    v.as_u64().unwrap()
}

#[test]
fn delayed_original_and_expired_duplicate_do_not_refresh_the_wheel() {
    let mut rows = RESTART
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap());
    let header = rows.next().unwrap();
    assert_eq!(header["contract"], "measurement-replay/1");
    assert_eq!(header["profile"], "wheel-reference");
    let clock = ClockTracker::new(
        [1; 16],
        ClockPolicy {
            max_sample_age_ns: 100_000_000,
            max_holdover_age_ns: 100_000_000,
            max_uncertainty_ns: 100_000_000,
            holdover_drift_ppb: 0,
            history_capacity: 0,
        },
    )
    .unwrap();
    let mut sub = Subscription::new(SubscriptionPolicy {
        source: 7,
        signal_id: 105,
        unit: "m/s".into(),
        min: 0.0,
        max: 100.0,
        ttl_ns: 100_000_000,
        recovery_samples: number(&header["recovery_samples"]).try_into().unwrap(),
        max_rate: None,
    })
    .unwrap();

    let mut results = Vec::new();
    for row in rows {
        let now = clock.stamp(number(&row["now_ns"]));
        let uncertainty = row["now_uncertainty_ns"].as_u64();
        let input = if row["kind"] == "tick" {
            None
        } else {
            let sample = &row["sample"];
            assert_eq!(sample["channel"], "front_left");
            assert_eq!(sample["result"]["scale"], -3);
            assert_eq!(row["capture"]["kind"], "measured");
            assert_eq!(row["capture"]["epoch"], row["gateway_epoch"]);
            let obs = Observation {
                source: number(&row["session"]["source_id"]),
                signal_id: 105,
                position: Position {
                    generation: number(&row["session"]["generation"]),
                    sequence: number(&sample["sequence"]),
                },
                unit: sample["unit"].as_str().unwrap(),
                value: sample["result"]["raw"].as_f64().unwrap() / 1000.0,
                valid: true,
                time: FrameTime {
                    capture: CaptureTime::Measured {
                        at: clock.stamp(number(&row["capture"]["ns"])),
                        uncertainty_ns: number(&row["capture"]["uncertainty_ns"]),
                    },
                    ingest: clock.stamp(number(&row["ingest_ns"])),
                },
            };
            Some(sub.observe(obs, now, uncertainty))
        };
        let latest = sub.advance(now, uncertainty);
        let view = match latest {
            Latest::Recovering { good, required: 3 } => (good, None),
            Latest::Fresh { value, .. } => (3, Some(value)),
            Latest::Unavailable(Unavailable::Expired) => (0, None),
            other => panic!("unexpected view {other:?}"),
        };
        results.push((input, view));
    }

    let accepted = Some(Ingest::Accepted);
    assert_eq!(
        results,
        [
            (accepted, (1, None)),
            (accepted, (2, None)),
            (accepted, (3, Some(12.5))),
            (accepted, (1, None)),
            (Some(Ingest::OutOfOrder), (1, None)),
            (accepted, (2, None)),
            (accepted, (3, Some(8.0))),
            (None, (3, Some(8.0))),
            (Some(Ingest::Duplicate), (0, None)),
        ]
    );
}
