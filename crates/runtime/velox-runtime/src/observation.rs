use super::Catalog;
use serde::Serialize;
use std::io;
use velox_shm_ipc::TracedCanonicalFrame;
use velox_wasm_host::{ModuleHealth, PooledWasmHost};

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
    let (name, q, age) = catalog.evaluate_quality(frame, now)?;
    let mut obs = Observation {
        canon_signal: name.to_owned(),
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
