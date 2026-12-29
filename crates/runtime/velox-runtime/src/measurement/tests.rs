use super::*;
use crate::{ingest::prepare_v1, io_error, provider::jsonl, Catalog, ReplayRecord};
use std::io;
use velox_os_adapters::clock::{ClockPolicy, ClockTracker};

const MODEL: &str = include_str!("../../../../../canonical_model/signals.yaml");
const CONTRACT: &str = "eit-source/1";

fn wheels() -> [Binding<'static>; 4] {
    [
        ("front_left", 105),
        ("front_right", 106),
        ("rear_left", 107),
        ("rear_right", 108),
    ]
    .map(|(channel, signal_id)| Binding {
        channel,
        signal_id,
        unit: "m/s",
        scale: -3,
    })
}

fn stamp(ns: u64) -> BootStamp {
    ClockTracker::new(
        [1; 16],
        ClockPolicy {
            max_sample_age_ns: 100,
            max_holdover_age_ns: 100,
            max_uncertainty_ns: 0,
            holdover_drift_ppb: 0,
            history_capacity: 0,
        },
    )
    .unwrap()
    .stamp(ns)
}

fn reading(raw: i32) -> RawResult {
    RawResult::Reading {
        raw,
        scale: -3,
        accuracy: RawAccuracy::Unknown,
    }
}

fn source(generation: u64) -> BoundSource {
    BoundSource::new(MODEL, "1.1", CONTRACT, 7, generation, &wheels()).unwrap()
}

// Only the compatibility fixture can discard synthetic evidence. There is no
// production fallback from a rich measurement to an ingest-only v1 frame.
fn fixture_v1(item: Measurement) -> io::Result<ReplayRecord> {
    let Sample::Reading { value, .. } = item.sample else {
        return Err(io_error("v1 requires a numeric reading"));
    };
    Ok(ReplayRecord {
        signal_id: item.signal_id,
        value,
        quality: 0,
    })
}

#[test]
fn independent_wheel_inputs_produce_identical_frames_and_views() {
    let catalog = Catalog::from_yaml(MODEL).unwrap();
    let provider = source(1);
    let reference = br#"{"signal_id":105,"value":12.5,"quality":0}
{"signal_id":108,"value":0,"quality":0}
{"signal_id":106,"value":100,"quality":0}
{"signal_id":107,"value":100.001,"quality":0}
{"signal_id":105,"value":0.009,"quality":0}"#;
    let fixture = [
        ("front_left", 1, 12500),
        ("rear_right", 1, 0),
        ("front_right", 1, 100000),
        ("rear_left", 1, 100001),
        ("front_left", 2, 9),
    ];
    let input = fixture.into_iter().map(|(channel, seq, raw)| {
        let item = provider
            .capture(channel, seq, "m/s", reading(raw), CaptureTime::Unknown)
            .unwrap();
        fixture_v1(provider.receive(item, stamp(0)).unwrap())
    });
    let expected = prepare_v1(&catalog, jsonl(reference), 7, 5, || Ok(10)).unwrap();
    let actual = prepare_v1(&catalog, input, 7, 5, || Ok(10)).unwrap();
    assert_eq!(actual, expected);
    assert_eq!(actual.len(), 5);
    assert_eq!(actual[3].quality, 2);
    assert_eq!(actual[4].frame_seq, 5);
    assert_eq!(actual[4].value, 0.009);
    for (i, frame) in actual.iter().enumerate() {
        for now in [100_000_010, 100_000_011] {
            let view = catalog.local_record(frame, now, 0).unwrap();
            assert_eq!(view, catalog.local_record(&expected[i], now, 0).unwrap());
            if i == 3 || now > 100_000_010 {
                assert!(view["value"].is_null());
            } else {
                assert_eq!(view["value"], frame.value);
            }
        }
    }
}

#[test]
fn bindings_check_identity_version_and_representation_before_capture() {
    fn bind(specs: &[Binding<'_>]) -> BindError {
        BoundSource::new(MODEL, "1.1", CONTRACT, 7, 1, specs).unwrap_err()
    }
    let fl = wheels()[0];
    assert_eq!(bind(&[]), BindError::Empty);
    assert_eq!(bind(&[fl, fl]), BindError::Duplicate);
    let mut spec = wheels()[1];
    spec.signal_id = 105;
    assert_eq!(bind(&[fl, spec]), BindError::Duplicate);
    assert_eq!(bind(&[spec]), BindError::Semantics);
    spec.signal_id = 999;
    assert_eq!(bind(&[spec]), BindError::UnknownSignal);
    spec = fl;
    spec.unit = "km/h";
    assert_eq!(bind(&[spec]), BindError::Representation);
    spec = fl;
    spec.scale = -6;
    assert_eq!(bind(&[spec]), BindError::Representation);
    for (channel, signal_id) in [("GroundSpeed", 101), ("Heading", 102), ("Temperature", 104)] {
        spec.channel = channel;
        spec.signal_id = signal_id;
        assert_eq!(bind(&[spec]), BindError::UnknownChannel);
    }
    for (version, contract) in [("1.0", CONTRACT), ("1.1", "eit-source/2")] {
        let result = BoundSource::new(MODEL, version, contract, 7, 1, &[fl]);
        assert_eq!(result.unwrap_err(), BindError::Version);
    }
    let renamed = MODEL.replace("wheel_speed_fl_mps", "wheel_speed_test_mps");
    let result = BoundSource::new(&renamed, "1.1", CONTRACT, 7, 1, &[fl]);
    assert_eq!(result.unwrap_err(), BindError::Semantics);
    for altered in [
        MODEL.replace("unit: m/s", "unit: km/h"),
        MODEL.replace("value_type: float64", "value_type: float32"),
    ] {
        let result = BoundSource::new(&altered, "1.1", CONTRACT, 7, 1, &[fl]);
        assert_eq!(result.unwrap_err(), BindError::Representation);
    }
    let result = BoundSource::new("{}", "1.1", CONTRACT, 7, 1, &[fl]);
    assert_eq!(result.unwrap_err(), BindError::Registry);
    let result = BoundSource::new(MODEL, "1.1", CONTRACT, 7, 0, &[fl]);
    assert_eq!(result.unwrap_err(), BindError::Session);
}

#[test]
fn value_and_error_have_independent_decimal_scales() {
    let raw = RawResult::Reading {
        raw: 12_500_000,
        scale: -6,
        accuracy: RawAccuracy::Symmetric {
            bias: -2,
            deviation: 3,
            scale: -1,
        },
    };
    assert_eq!(
        convert(raw, -6),
        Sample::Reading {
            value: 12.5,
            accuracy: Accuracy::Symmetric {
                bias: -0.2,
                deviation: 0.3,
            },
        }
    );
    assert_eq!(convert(reading(0), -6), Sample::Invalid(Fault::Scale));
    assert!(decimal(i32::MAX, i8::MAX).is_finite());
    assert!(decimal(1, i8::MIN) > 0.0);
}

#[test]
fn missing_measurements_survive_routing_but_abort_v1_before_framing() {
    let catalog = Catalog::from_yaml(MODEL).unwrap();
    let provider = source(1);
    let event = |seq, result| {
        let raw = provider
            .capture("front_left", seq, "m/s", result, CaptureTime::Unknown)
            .unwrap();
        provider.receive(raw, stamp(10)).unwrap()
    };
    for (raw, expected) in [
        (
            RawResult::TemporarilyUnavailable,
            Sample::TemporarilyUnavailable,
        ),
        (RawResult::Disabled, Sample::Disabled),
        (
            RawResult::Invalid("device_error".into()),
            Sample::Invalid(Fault::Source("device_error".into())),
        ),
    ] {
        let missing = event(4, raw);
        assert_eq!(missing.sample, expected);
        assert_eq!(missing.position.sequence, 4);
        assert_eq!(missing.time.capture, CaptureTime::Unknown);
        let batch = [event(3, reading(0)), missing].into_iter().map(fixture_v1);
        let result = prepare_v1(&catalog, batch, 1, 2, || panic!("partial batch"));
        assert!(result.is_err());
    }
}

#[test]
fn capture_identity_survives_delay_and_wrong_sessions_cannot_retag_it() {
    let a = source(1);
    let b = source(2);
    let other = BoundSource::new(MODEL, "1.1", CONTRACT, 8, 1, &wheels()).unwrap();
    let time = CaptureTime::BoundedGatewayDelay {
        max_delay_ns: 80_000_000,
    };
    let capture = |ch, seq, unit| a.capture(ch, seq, unit, reading(12500), time);
    let delayed = capture("front_right", 4, "m/s").unwrap();
    let ingest = stamp(90_000_000);
    assert_eq!(
        b.receive(delayed.clone(), ingest),
        Err(RouteError::WrongGeneration)
    );
    assert_eq!(
        other.receive(delayed.clone(), ingest),
        Err(RouteError::WrongSource)
    );
    let m = a.receive(delayed, ingest).unwrap();
    assert_eq!(
        (m.source_id, m.channel, m.signal_id),
        (7, "front_right", 106)
    );
    assert_eq!((m.position.generation, m.position.sequence), (1, 4));
    let age = m.time.capture_age(stamp(115_000_000), 0).unwrap();
    assert_eq!(age.max_ns, 105_000_000);
    let bad = capture("front_left", 5, "km/h").unwrap();
    let m = a.receive(bad, ingest).unwrap();
    assert_eq!(m.position.sequence, 5);
    assert_eq!(m.sample, Sample::Invalid(Fault::Unit));
    assert_eq!(
        capture("rear_left", 0, "m/s").unwrap_err(),
        RouteError::InvalidSequence
    );
    assert_eq!(
        capture("GroundSpeed", 1, "m/s").unwrap_err(),
        RouteError::UnknownChannel
    );
}
