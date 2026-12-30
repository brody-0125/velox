//! In-process numeric measurement boundary for finite sources.
//! The session owner supplies identity before delay or duplication. Only the
//! binding table can choose a signal ID. This module neither publishes nor
//! decides freshness.
use crate::subscription::Position;
use std::collections::{BTreeMap, BTreeSet};
use velox_os_adapters::clock::{BootStamp, CaptureTime, FrameTime};

/// A descriptor is checked once, before reading any source records.
#[derive(Debug, Clone, Copy)]
pub struct Binding<'a> {
    pub channel: &'a str,
    pub signal_id: u32,
    pub unit: &'a str,
    pub scale: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindError {
    Registry,
    Version,
    Session,
    Empty,
    Duplicate,
    UnknownChannel,
    UnknownSignal,
    Semantics,
    Representation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteError {
    UnknownChannel,
    InvalidSequence,
    WrongSource,
    WrongGeneration,
}

/// Error metadata is descriptive. Its scale is independent of the reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawAccuracy {
    Unknown,
    NoMeasurementError,
    Symmetric { bias: i8, deviation: u8, scale: i8 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Accuracy {
    Unknown,
    NoMeasurementError,
    Symmetric { bias: f64, deviation: f64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawResult {
    Reading {
        raw: i32,
        scale: i8,
        accuracy: RawAccuracy,
    },
    TemporarilyUnavailable,
    Disabled,
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Unit,
    Scale,
    Source(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Sample {
    Reading { value: f64, accuracy: Accuracy },
    TemporarilyUnavailable,
    Disabled,
    Invalid(Fault),
}

/// An immutable source position. Queue this object, never retag a delayed
/// record with the session that happens to be active at dequeue time.
#[derive(Debug, Clone)]
pub struct Captured {
    source_id: u64,
    channel: &'static str,
    signal_id: u32,
    position: Position,
    capture: CaptureTime,
    sample: Sample,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub source_id: u64,
    pub channel: &'static str,
    pub signal_id: u32,
    pub unit: &'static str,
    pub position: Position,
    pub time: FrameTime,
    pub sample: Sample,
}

#[derive(Debug)]
pub struct BoundSource {
    source_id: u64,
    generation: u64,
    channels: BTreeMap<&'static str, (u32, i8)>,
}

impl BoundSource {
    /// The session owner authorizes the source and generation. Rebuild the
    /// bindings and reset all its subscriptions on a confirmed generation change.
    pub fn new(
        registry_yaml: &str,
        registry_version: &str,
        contract: &str,
        source_id: u64,
        generation: u64,
        bindings: &[Binding<'_>],
    ) -> Result<Self, BindError> {
        let registry = crate::catalog::ValidatedRegistry::parse(registry_yaml)
            .map_err(|_| BindError::Registry)?;
        Self::from_registry(
            &registry,
            registry_version,
            contract,
            source_id,
            generation,
            bindings,
        )
    }

    fn from_registry(
        registry: &crate::catalog::ValidatedRegistry,
        registry_version: &str,
        contract: &str,
        source_id: u64,
        generation: u64,
        bindings: &[Binding<'_>],
    ) -> Result<Self, BindError> {
        let doc = registry.document();
        if doc["signal_registry_version"].as_str() != Some(registry_version)
            || contract != "eit-source/1"
        {
            return Err(BindError::Version);
        }
        if source_id == 0 || generation == 0 {
            return Err(BindError::Session);
        }
        if bindings.is_empty() {
            return Err(BindError::Empty);
        }
        let signals = doc["signals"].as_array().ok_or(BindError::Registry)?;
        let mut channels = BTreeMap::new();
        let mut targets = BTreeSet::new();
        for b in bindings {
            // Explicit semantics, independent of labels supplied by a device.
            let (channel, id, name, scale): (_, u32, _, _) = match b.channel {
                "front_left" => ("front_left", 105, "wheel_speed_fl_mps", -3),
                "front_right" => ("front_right", 106, "wheel_speed_fr_mps", -3),
                "rear_left" => ("rear_left", 107, "wheel_speed_rl_mps", -3),
                "rear_right" => ("rear_right", 108, "wheel_speed_rr_mps", -3),
                _ => return Err(BindError::UnknownChannel),
            };
            if channels.contains_key(channel) || !targets.insert(b.signal_id) {
                return Err(BindError::Duplicate);
            }
            let signal = signals
                .iter()
                .find(|s| s["signal_id"] == b.signal_id)
                .ok_or(BindError::UnknownSignal)?;
            if id != b.signal_id || signal["canon_signal"] != name {
                return Err(BindError::Semantics);
            }
            if signal["unit"] != "m/s"
                || b.unit != "m/s"
                || b.scale != scale
                || signal["value_type"] != "float64"
            {
                return Err(BindError::Representation);
            }
            channels.insert(channel, (id, scale));
        }
        Ok(Self {
            source_id,
            generation,
            channels,
        })
    }

    /// A malformed stream is rejected before routing. A bad measurement in
    /// a known stream retains its position so Quality can revoke a prior value.
    pub fn capture(
        &self,
        channel: &str,
        sequence: u64,
        unit: &str,
        result: RawResult,
        capture: CaptureTime,
    ) -> Result<Captured, RouteError> {
        let (&channel, &(signal_id, scale)) = self
            .channels
            .get_key_value(channel)
            .ok_or(RouteError::UnknownChannel)?;
        if sequence == 0 {
            return Err(RouteError::InvalidSequence);
        }
        let sample = if unit == "m/s" {
            convert(result, scale)
        } else {
            Sample::Invalid(Fault::Unit)
        };
        Ok(Captured {
            source_id: self.source_id,
            channel,
            signal_id,
            position: Position {
                generation: self.generation,
                sequence,
            },
            capture,
            sample,
        })
    }

    /// Supply the first gateway receipt stamp, before downstream queuing.
    pub fn receive(&self, item: Captured, ingest: BootStamp) -> Result<Measurement, RouteError> {
        if item.source_id != self.source_id {
            return Err(RouteError::WrongSource);
        }
        if item.position.generation != self.generation {
            return Err(RouteError::WrongGeneration);
        }
        if !self.channels.contains_key(item.channel) {
            return Err(RouteError::UnknownChannel);
        }
        Ok(Measurement {
            source_id: item.source_id,
            channel: item.channel,
            signal_id: item.signal_id,
            unit: "m/s",
            position: item.position,
            time: FrameTime {
                capture: item.capture,
                ingest,
            },
            sample: item.sample,
        })
    }
}

fn decimal(raw: i32, scale: i8) -> f64 {
    let value = f64::from(raw);
    let factor = 10_f64.powi(i32::from(scale).abs());
    if scale < 0 {
        value / factor
    } else {
        value * factor
    }
}

fn convert(result: RawResult, expected: i8) -> Sample {
    match result {
        RawResult::Reading {
            raw,
            scale,
            accuracy,
        } if scale == expected => Sample::Reading {
            value: decimal(raw, scale),
            accuracy: match accuracy {
                RawAccuracy::Unknown => Accuracy::Unknown,
                RawAccuracy::NoMeasurementError => Accuracy::NoMeasurementError,
                RawAccuracy::Symmetric {
                    bias,
                    deviation,
                    scale,
                } => Accuracy::Symmetric {
                    bias: decimal(bias.into(), scale),
                    deviation: decimal(deviation.into(), scale),
                },
            },
        },
        RawResult::Reading { .. } => Sample::Invalid(Fault::Scale),
        RawResult::TemporarilyUnavailable => Sample::TemporarilyUnavailable,
        RawResult::Disabled => Sample::Disabled,
        RawResult::Invalid(reason) => Sample::Invalid(Fault::Source(reason)),
    }
}

#[cfg(all(test, target_os = "linux", target_has_atomic = "64"))]
mod tests;

mod replay;
mod session;
mod stream;
mod wire;
pub use replay::measurement_replay;
