//! Private fixture contracts. A missing number is never synthesized.
pub(crate) mod replay;
mod stream;
mod session;
use crate::{io_error, provider::scaled};
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RawAccuracy {
    Unknown {},
    NoMeasurementError {},
    Symmetric { bias: i8, deviation: u8, scale: i8 },
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Accuracy {
    Unknown,
    NoMeasurementError,
    Symmetric { bias: f64, deviation: f64 },
}

impl From<RawAccuracy> for Accuracy {
    fn from(raw: RawAccuracy) -> Self {
        match raw {
            RawAccuracy::Unknown {} => Self::Unknown,
            RawAccuracy::NoMeasurementError {} => Self::NoMeasurementError,
            RawAccuracy::Symmetric { bias, deviation, scale } => Self::Symmetric {
                bias: scaled(bias.into(), scale),
                deviation: scaled(deviation.into(), scale),
            },
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RawResult {
    Reading { raw: i32, scale: i8, accuracy: RawAccuracy },
    TemporarilyUnavailable {},
    Disabled {},
    Invalid { reason: String },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceSample {
    contract: String,
    channel: String,
    sequence: u64,
    unit: String,
    result: RawResult,
}

#[derive(Debug, PartialEq)]
enum Sample {
    Reading { value: f64, accuracy: Accuracy },
    TemporarilyUnavailable,
    ChannelDisabled,
    Invalid(String),
}

fn key(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

impl SourceSample {
    fn normalize(&self, expected_scale: i8) -> io::Result<Sample> {
        if self.contract != "eit-source/1"
            || self.sequence == 0
            || !key(&self.channel)
            || !(1..=32).contains(&self.unit.len())
        {
            return Err(io_error("invalid source record"));
        }
        match &self.result {
            RawResult::Reading { raw, scale, accuracy } if *scale == expected_scale => {
                Ok(Sample::Reading {
                    value: scaled(*raw, *scale),
                    accuracy: (*accuracy).into(),
                })
            }
            RawResult::TemporarilyUnavailable {} => Ok(Sample::TemporarilyUnavailable),
            RawResult::Disabled {} => Ok(Sample::ChannelDisabled),
            RawResult::Invalid { reason } if key(reason) => Ok(Sample::Invalid(reason.clone())),
            _ => Err(io_error("unexpected channel scale or fault code")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_and_error_have_independent_scale() {
        let sample = SourceSample {
            contract: "eit-source/1".into(),
            channel: "GroundSpeed".into(),
            unit: "m/s".into(),
            sequence: 1,
            result: RawResult::Reading {
                raw: 12_500_000,
                scale: -6,
                accuracy: RawAccuracy::Symmetric { bias: -2, deviation: 3, scale: -1 },
            },
        };
        assert_eq!(sample.normalize(-6).unwrap(), Sample::Reading {
            value: 12.5,
            accuracy: Accuracy::Symmetric { bias: -0.2, deviation: 0.3 },
        });
        assert!(sample.normalize(-3).is_err());
        assert_ne!(Accuracy::from(RawAccuracy::Unknown {}), Accuracy::from(RawAccuracy::NoMeasurementError {}));
    }

    #[test]
    fn reject_contradictory_presence_and_negative_deviation() {
        for input in [
            r#"{"kind":"disabled","raw":0}"#,
            r#"{"kind":"temporarily_unavailable","accuracy":{"kind":"unknown"}}"#,
            r#"{"kind":"reading","raw":0,"scale":-3}"#,
            r#"{"kind":"reading","raw":0,"scale":-3,"accuracy":{"kind":"symmetric","scale":-1,"bias":0,"deviation":-1}}"#,
        ] {
            assert!(serde_json::from_str::<RawResult>(input).is_err());
        }
    }
}
