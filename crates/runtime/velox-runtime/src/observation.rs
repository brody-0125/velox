use super::{replay_rule, Catalog};
use serde::Serialize;
use std::io;
use velox_canonical_validate::quality::Quality;
use velox_shm_ipc::TracedCanonicalFrame;
use velox_wasm_host::PooledWasmHost;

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
    let (name, quality, age) = catalog.evaluate_quality(frame, now)?;
    let mut obs = Observation {
        canon_signal: name.to_owned(),
        frame_seq: frame.frame_seq,
        ingest_age_ns: age,
        quality: quality.label(),
        value: None,
        score: None,
        rule_revision: host.telemetry.revision,
        fallback: false,
        newly_quarantined: false,
        reported_overruns: lost,
        time_trusted: frame.time_trusted == 1,
    };
    if quality != Quality::Ok {
        return Ok(obs);
    }
    obs.value = Some(frame.value);
    match replay_rule::evaluate(host, frame.value) {
        replay_rule::Execution::Unrepresentable => {
            obs.quality = Quality::Invalid.label();
            obs.value = None;
        }
        replay_rule::Execution::Evaluated { score, .. } => obs.score = Some(score),
        replay_rule::Execution::Fallback {
            newly_quarantined, ..
        } => {
            obs.fallback = true;
            obs.newly_quarantined = newly_quarantined;
        }
    }
    Ok(obs)
}
