use super::io_error;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, io, path::Path};
use velox_shm_ipc::TracedCanonicalFrame;

#[derive(Clone, Debug)]
struct Signal {
    name: String,
    min: f64,
    max: f64,
    ttl_ns: u64,
}
pub struct Catalog {
    signals: BTreeMap<u32, Signal>,
}
impl Catalog {
    pub fn load(path: &Path) -> io::Result<Self> {
        Self::from_yaml(&velox_canonical_validate::read_config_yaml(path)?)
    }
    pub fn from_yaml(yaml: &str) -> io::Result<Self> {
        let doc = velox_canonical_validate::validate_yaml(yaml).map_err(io_error)?;
        if !doc["signal_registry_version"]
            .as_str()
            .is_some_and(|v| !v.is_empty())
        {
            return Err(io_error("missing signal_registry_version"));
        }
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
                min: s["valid_range"][0]
                    .as_f64()
                    .ok_or_else(|| io_error("range"))?,
                max: s["valid_range"][1]
                    .as_f64()
                    .ok_or_else(|| io_error("range"))?,
                ttl_ns: s["default_ttl_ms"]
                    .as_u64()
                    .and_then(|v| v.checked_mul(1_000_000))
                    .ok_or_else(|| io_error("ttl"))?,
            };
            if id == 0 || signals.insert(id, signal).is_some() {
                return Err(io_error("duplicate or zero signal_id"));
            }
        }
        Ok(Self { signals })
    }
    pub(super) fn measurement_limits(&self, id: u32) -> io::Result<(f64, f64, u64)> {
        let s = self
            .signals
            .get(&id)
            .ok_or_else(|| io_error("unknown signal_id"))?;
        Ok((s.min, s.max, s.ttl_ns))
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
        if quality == 2 || !value.is_finite() || value < s.min || value > s.max {
            return Ok((0.0, 2));
        }
        Ok((value, quality))
    }
    pub(super) fn evaluate_quality(
        &self,
        frame: &TracedCanonicalFrame,
        now: u64,
    ) -> io::Result<(&str, &'static str, u64)> {
        frame.validate().map_err(io_error)?;
        let s = self
            .signals
            .get(&frame.signal_id)
            .ok_or_else(|| io_error("unknown signal_id"))?;
        let age = now
            .checked_sub(frame.ingest_boot_ns)
            .ok_or_else(|| io_error("boot time regression"))?;
        let q = if frame.quality == 2 || frame.value < s.min || frame.value > s.max {
            "INVALID"
        } else if frame.quality == 1 || age > s.ttl_ns {
            "STALE"
        } else {
            "OK"
        };
        Ok((&s.name, q, age))
    }
    pub fn local_record(
        &self,
        frame: &TracedCanonicalFrame,
        now: u64,
        lost: u64,
    ) -> io::Result<Value> {
        let (name, q, age) = self.evaluate_quality(frame, now)?;
        Ok(
            json!({"kind":"canonical_observation","canon_signal":name,"signal_id":frame.signal_id,
          "frame_seq":frame.frame_seq,"ingest_boot_ns":frame.ingest_boot_ns,"ingest_age_ns":age,
          "signal_quality":q,"value":if q=="OK"{Some(frame.value)}else{None},"time_trusted":frame.time_trusted==1,
          "reported_overruns":lost,"transport_mode":"listen_only"}),
        )
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayRecord {
    pub signal_id: u32,
    pub value: f64,
    pub quality: u8,
}
