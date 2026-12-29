//! Finite, offline observation runtime for Linux. No vehicle bus writer,
//! control API, or production update installer is part of this crate.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::Path,
};
use velox_shm_ipc::TracedCanonicalFrame;
use velox_wasm_host::{ModuleHealth, PooledWasmHost};

#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
mod ingest;
pub mod measurement;
#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
mod provider;
pub mod subscription;

pub const MAX_CONFIG: usize = 1024 * 1024;
pub const MAX_REPLAY: usize = 16 * 1024 * 1024;

pub fn read_limited(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "input too large",
        ));
    }
    Ok(bytes)
}
pub fn io_error(e: impl std::fmt::Debug) -> io::Error {
    io::Error::other(format!("{e:?}"))
}

#[derive(Clone, Debug)]
struct Signal {
    name: String,
    unit: String,
    value_type: String,
    min: f64,
    max: f64,
    ttl_ns: u64,
}
pub struct Catalog {
    registry_version: String,
    signals: BTreeMap<u32, Signal>,
}
impl Catalog {
    pub fn load(path: &Path) -> io::Result<Self> {
        Self::from_yaml(&velox_canonical_validate::read_config_yaml(path)?)
    }
    pub fn from_yaml(yaml: &str) -> io::Result<Self> {
        let doc = velox_canonical_validate::validate_yaml(yaml).map_err(io_error)?;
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
                unit: s["unit"].as_str().ok_or_else(|| io_error("unit"))?.into(),
                value_type: s["value_type"]
                    .as_str()
                    .ok_or_else(|| io_error("value type"))?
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
        Ok(Self {
            registry_version,
            signals,
        })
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
    fn evaluate_quality(
        &self,
        frame: &TracedCanonicalFrame,
        now: u64,
    ) -> io::Result<(&Signal, &'static str, u64)> {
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
        Ok((s, q, age))
    }
    pub fn local_record(
        &self,
        frame: &TracedCanonicalFrame,
        now: u64,
        lost: u64,
    ) -> io::Result<Value> {
        let (s, q, age) = self.evaluate_quality(frame, now)?;
        Ok(
            json!({"kind":"canonical_observation","canon_signal":s.name,"signal_id":frame.signal_id,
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
#[derive(Debug, Serialize)]
pub struct Observation {
    pub canon_signal: String,
    pub frame_seq: u64,
    pub ingest_age_ns: u64,
    pub quality: &'static str,
    pub value: Option<f64>,
    pub score: Option<i32>,
    pub rule_revision: u64,
    pub fallback: bool,
    pub newly_quarantined: bool,
    pub reported_overruns: u64,
    pub time_trusted: bool,
}
pub fn observe(
    catalog: &Catalog,
    host: &mut PooledWasmHost,
    frame: &TracedCanonicalFrame,
    now: u64,
    lost: u64,
) -> io::Result<Observation> {
    let (s, q, age) = catalog.evaluate_quality(frame, now)?;
    let mut obs = Observation {
        canon_signal: s.name.clone(),
        frame_seq: frame.frame_seq,
        ingest_age_ns: age,
        quality: q,
        value: None,
        score: None,
        rule_revision: host.telemetry.revision,
        fallback: false,
        newly_quarantined: false,
        reported_overruns: lost,
        time_trusted: frame.time_trusted == 1,
    };
    if q != "OK" {
        return Ok(obs);
    }
    obs.value = Some(frame.value);
    // Explicit numeric ABI: milli-units rounded to an i32. This is an
    // observational score only; no downstream control output exists.
    let milli = (frame.value * 1000.0).round();
    if !milli.is_finite() || milli < i32::MIN as f64 || milli > i32::MAX as f64 {
        obs.quality = "INVALID";
        obs.value = None;
        return Ok(obs);
    }
    let was_active = host.health == ModuleHealth::Active;
    let result = host.evaluate_pair(milli as i32, 0);
    obs.fallback = result.used_host_fallback;
    obs.newly_quarantined = was_active && host.health == ModuleHealth::Quarantined;
    if !result.used_host_fallback {
        obs.score = Some(result.value);
    }
    Ok(obs)
}

#[cfg(feature = "aot")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeManifest {
    revision: u64,
    compiler_version: String,
    target: String,
    config_id: String,
    payload_sha256: [u8; 32],
}

#[cfg(feature = "aot")]
pub fn load_aot(
    artifact: &Path,
    manifest: &Path,
    signature: &Path,
    trusted_key: &Path,
) -> io::Result<PooledWasmHost> {
    use ed25519_dalek::{Signature, VerifyingKey};
    use velox_wasm_host::{verify_aot, AotManifest, WasmLimits};
    let raw = read_limited(artifact, velox_wasm_host::aot::MAX_AOT_BYTES)?;
    let m: NativeManifest = serde_json::from_slice(&read_limited(manifest, MAX_CONFIG)?)?;
    let sig: [u8; 64] = read_limited(signature, 64)?
        .try_into()
        .map_err(|_| io_error("signature length"))?;
    let pk: [u8; 32] = read_limited(trusted_key, 32)?
        .try_into()
        .map_err(|_| io_error("key length"))?;
    let key = VerifyingKey::from_bytes(&pk).map_err(io_error)?;
    let manifest = AotManifest {
        revision: m.revision,
        compiler_version: m.compiler_version,
        target: m.target,
        config_id: m.config_id,
        payload_sha256: m.payload_sha256,
    };
    let v = verify_aot(raw, &manifest, &Signature::from_bytes(&sig), &key).map_err(io_error)?;
    PooledWasmHost::from_verified_aot(&v, WasmLimits::default(), -1).map_err(io_error)
}
#[cfg(feature = "jit")]
pub fn load_wasm(path: &Path) -> io::Result<PooledWasmHost> {
    PooledWasmHost::from_wasm_bytes(
        &read_limited(path, 4 * 1024 * 1024)?,
        velox_wasm_host::WasmLimits::default(),
        -1,
    )
    .map_err(io_error)
}

#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
pub mod cli;

pub mod lifecycle;
