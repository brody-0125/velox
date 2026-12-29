//! Strict fixture DTOs. Only readings have numeric payloads.
use super::{RawAccuracy, RawResult};
use crate::io_error;
use serde::Deserialize;
use std::io;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ErrorSpec {
    Unknown {},
    NoMeasurementError {},
    Symmetric { bias: i8, deviation: u8, scale: i8 },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Payload {
    Reading {
        raw: i32,
        scale: i8,
        accuracy: ErrorSpec,
    },
    TemporarilyUnavailable {},
    Disabled {},
    Invalid {
        reason: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceSample {
    contract: String,
    pub channel: String,
    pub sequence: u64,
    pub unit: String,
    result: Payload,
}

pub(super) fn key(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

impl From<ErrorSpec> for RawAccuracy {
    fn from(raw: ErrorSpec) -> Self {
        match raw {
            ErrorSpec::Unknown {} => Self::Unknown,
            ErrorSpec::NoMeasurementError {} => Self::NoMeasurementError,
            ErrorSpec::Symmetric {
                bias,
                deviation,
                scale,
            } => Self::Symmetric {
                bias,
                deviation,
                scale,
            },
        }
    }
}

impl SourceSample {
    pub fn raw(&self) -> io::Result<RawResult> {
        if self.contract != "eit-source/1"
            || self.sequence == 0
            || !key(&self.channel)
            || !(1..=32).contains(&self.unit.len())
        {
            return Err(io_error("invalid source record"));
        }
        match &self.result {
            Payload::Reading {
                raw,
                scale,
                accuracy,
            } => Ok(RawResult::Reading {
                raw: *raw,
                scale: *scale,
                accuracy: (*accuracy).into(),
            }),
            Payload::TemporarilyUnavailable {} => Ok(RawResult::TemporarilyUnavailable),
            Payload::Disabled {} => Ok(RawResult::Disabled),
            Payload::Invalid { reason } if key(reason) => Ok(RawResult::Invalid(reason.clone())),
            _ => Err(io_error("invalid fault code")),
        }
    }
}
