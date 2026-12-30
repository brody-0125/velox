use super::io_error;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, io, path::Path};
use velox_canonical_validate::quality::{Quality, SignalLimits};
use velox_shm_ipc::TracedCanonicalFrame;

#[derive(Clone, Debug)]
struct Signal {
    name: String,
    limits: SignalLimits,
}
/// A registry that passed canonical validation. Borrow only during initialization.
pub(crate) struct ValidatedRegistry(Value);

impl ValidatedRegistry {
    pub(crate) fn parse(yaml: &str) -> Result<Self, Vec<velox_canonical_validate::CanonicalError>> {
        velox_canonical_validate::validate_yaml(yaml).map(Self)
    }

    pub(crate) fn document(&self) -> &Value {
        &self.0
    }
}

pub struct Catalog {
    signals: BTreeMap<u32, Signal>,
    pub(super) registry_version: String,
}
impl Catalog {
    pub fn load(path: &Path) -> io::Result<Self> {
        Self::from_yaml(&velox_canonical_validate::read_config_yaml(path)?)
    }
    pub fn from_yaml(yaml: &str) -> io::Result<Self> {
        Self::from_registry(&ValidatedRegistry::parse(yaml).map_err(io_error)?)
    }

    pub(crate) fn from_registry(registry: &ValidatedRegistry) -> io::Result<Self> {
        let doc = registry.document();
        let registry_version = doc["signal_registry_version"]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| io_error("missing signal_registry_version"))?
            .to_owned();
        let mut signals = BTreeMap::new();
        for s in doc["signals"]
            .as_array()
            .ok_or_else(|| io_error("missing signals"))?
        {
            let id = u32::try_from(
                s["signal_id"]
                    .as_u64()
                    .ok_or_else(|| io_error("missing signal_id"))?,
            )
            .map_err(io_error)?;
            let signal = Signal {
                name: s["canon_signal"]
                    .as_str()
                    .ok_or_else(|| io_error("signal name"))?
                    .into(),
                limits: SignalLimits::from_definition(s).map_err(io_error)?,
            };
            if id == 0 || signals.insert(id, signal).is_some() {
                return Err(io_error("duplicate or zero signal_id"));
            }
        }
        Ok(Self {
            signals,
            registry_version,
        })
    }
    pub(super) fn measurement_limits(&self, id: u32) -> io::Result<(f64, f64, u64)> {
        let s = self
            .signals
            .get(&id)
            .ok_or_else(|| io_error("unknown signal_id"))?;
        let (min, max) = s.limits.range();
        Ok((min, max, s.limits.ttl_ns()))
    }
    pub fn contains(&self, id: u32) -> bool {
        self.signals.contains_key(&id)
    }
    pub fn normalize(&self, id: u32, value: f64, quality: u8) -> io::Result<(f64, u8)> {
        let s = self
            .signals
            .get(&id)
            .ok_or_else(|| io_error("unknown signal_id"))?;
        if quality > 2 {
            return Err(io_error("invalid quality code"));
        }
        // Invalid samples carry no usable value. The zero placeholder is never
        // emitted as a valid observation by the consumers.
        if quality == 2 || !s.limits.contains(value) {
            return Ok((0.0, 2));
        }
        Ok((value, quality))
    }
    pub(super) fn evaluate_quality(
        &self,
        frame: &TracedCanonicalFrame,
        now: u64,
    ) -> io::Result<(&str, Quality, u64)> {
        frame.validate().map_err(io_error)?;
        let s = self
            .signals
            .get(&frame.signal_id)
            .ok_or_else(|| io_error("unknown signal_id"))?;
        let (quality, age) = s
            .limits
            .evaluate(frame.value, frame.quality, frame.ingest_boot_ns, now)
            .ok_or_else(|| io_error("boot time regression"))?;
        Ok((&s.name, quality, age))
    }
    pub fn local_record(
        &self,
        frame: &TracedCanonicalFrame,
        now: u64,
        lost: u64,
    ) -> io::Result<Value> {
        self.local_record_with_quality(frame, now, lost)
            .map(|(record, _)| record)
    }

    pub(super) fn local_record_with_quality(
        &self,
        frame: &TracedCanonicalFrame,
        now: u64,
        lost: u64,
    ) -> io::Result<(Value, Quality)> {
        let (name, quality, age) = self.evaluate_quality(frame, now)?;
        let record = json!({
            "kind": "canonical_observation",
            "canon_signal": name,
            "signal_id": frame.signal_id,
            "frame_seq": frame.frame_seq,
            "ingest_boot_ns": frame.ingest_boot_ns,
            "ingest_age_ns": age,
            "signal_quality": quality.label(),
            "value": (quality == Quality::Ok).then_some(frame.value),
            "time_trusted": frame.time_trusted == 1,
            "reported_overruns": lost,
            "transport_mode": "listen_only"
        });
        Ok((record, quality))
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayRecord {
    pub signal_id: u32,
    pub value: f64,
    pub quality: u8,
}
