use super::*;
use crate::lifecycle::{
    service_state, DependencyHealth, RecoveryBudget, RecoveryDecision, ServiceState,
};
use std::{
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};
use velox_metrics_exporter::{AdaptiveEdgeSampler, SampleDecision, SpanSampleInput};
use velox_metrics_ns::LatencyHistogramNs;
use velox_os_adapters::VehicleOsAdapter;
use velox_shm_ipc::sealed::ObserverInput;
use velox_shm_ipc::{ConsumerSlot, PosixSpmrMapping, RingError};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};

pub fn collector(args: &[String]) -> io::Result<()> {
    if args.len() != 5 {
        return Err(io_error(
            "usage: rt_collector SHM CAPACITY CANONICAL_YAML REPLAY_JSONL BOOT_NONCE",
        ));
    }
    let cap = args[1].parse::<usize>().map_err(io_error)?;
    let frames = replay_frames(&args[2], &args[3], &args[4], 1_000_000)?;
    let mut mapping = PosixSpmrMapping::create(&args[0], cap).map_err(io_error)?;
    for &frame in &frames {
        mapping.push_frame(frame).map_err(io_error)?;
    }
    println!(
        "{}",
        json!({"published":frames.len(),"mode":"offline_replay","time_trusted":false,"transport_mode":"listen_only","ipc":"posix_ring"})
    );
    Ok(())
}

fn replay_frames(
    yaml: &str,
    path: &str,
    nonce: &str,
    limit: usize,
) -> io::Result<Vec<TracedCanonicalFrame>> {
    let catalog = Catalog::load(Path::new(yaml))?;
    let bytes = read_limited(Path::new(path), MAX_REPLAY)?;
    let nonce = nonce.parse::<u64>().map_err(io_error)?;
    if nonce == 0 {
        return Err(io_error("zero boot nonce"));
    }
    // Validate the entire finite input before creating a shared-memory object.
    let mut records = Vec::new();
    for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let r: ReplayRecord = serde_json::from_slice(line)?;
        let (v, q) = catalog.normalize(r.signal_id, r.value, r.quality)?;
        if records.len() >= limit {
            return Err(io_error("record count exceeds limit"));
        }
        records.push((r.signal_id, v, q));
    }
    if records.is_empty() {
        return Err(io_error("empty replay"));
    }
    let mut frames = Vec::with_capacity(records.len());
    for (i, (id, value, quality)) in records.into_iter().enumerate() {
        let now = VehicleOsAdapter::read_boottime_ns().map_err(io_error)?;
        let frame =
            TracedCanonicalFrame::new_root(nonce, (i + 1) as u64, now, id, value, quality, false)
                .map_err(io_error)?;
        frames.push(frame);
    }
    Ok(frames)
}
mod sealed_replay;
fn positive_count(v: &str) -> io::Result<usize> {
    let n = v.parse::<usize>().map_err(io_error)?;
    if n == 0 || n > 1_000_000 {
        return Err(io_error("invalid count"));
    }
    Ok(n)
}
fn report_service_state(role: &str, state: ServiceState) {
    let _ = writeln!(
        io::stderr().lock(),
        "{}",
        json!({"kind":"service_lifecycle","role":role,"state":state.label()})
    );
}

fn attach_observer(name: &str, slot: ConsumerSlot, role: &str) -> io::Result<ObserverInput> {
    let started = Instant::now();
    let seed = role
        .bytes()
        .fold(u64::from(std::process::id()), |seed, byte| {
            seed.wrapping_mul(31).wrapping_add(u64::from(byte))
        });
    let mut budget = RecoveryBudget::startup(seed);
    loop {
        match ObserverInput::open(name, slot) {
            Ok(mapping) => return Ok(mapping),
            // Only wait for a producer that has not created its object yet.
            // Invalid layouts, permission errors and duplicate leases fail immediately.
            Err(RingError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(e)),
        }
        let mut decision = budget.failed(started.elapsed());
        loop {
            match decision {
                RecoveryDecision::WaitUntil(due) => {
                    std::thread::sleep(due.saturating_sub(started.elapsed()));
                    decision = budget.poll(started.elapsed());
                }
                RecoveryDecision::Attempt => break,
                RecoveryDecision::Exhausted => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "required shared-memory dependency unavailable after three retries",
                    ));
                }
                RecoveryDecision::ClockRegression => {
                    return Err(io_error("observer monotonic clock regressed"));
                }
            }
        }
    }
}

pub fn run(args: &[String]) -> io::Result<()> {
    let role = args.first().map(String::as_str);
    let observer = role.filter(|r| matches!(*r, "sentinel" | "spool" | "metrics" | "diag"));
    if let Some(role) = observer {
        report_service_state(role, ServiceState::Starting);
    }
    let result = run_inner(args);
    if let (Some(role), Err(_)) = (observer, &result) {
        report_service_state(role, ServiceState::Failed);
    }
    result
}

fn run_inner(args: &[String]) -> io::Result<()> {
    let role = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| io_error("expected sentinel|spool|metrics|diag|cleanup"))?;
    if role == "sealed" {
        return sealed_replay::run(&args[1..]);
    }
    if role == "cleanup" {
        if args.len() != 2 {
            return Err(io_error("usage: velox_runtime cleanup SHM"));
        }
        return PosixSpmrMapping::unlink_after_shutdown(&args[1]).map_err(io_error);
    }
    if args.len() < 7 {
        return Err(io_error(
            "usage: velox_runtime ROLE SHM CANONICAL_YAML MAX_FRAMES IDLE_MS PRIMARY_DIR FALLBACK_DIR [wasm WASM | aot NATIVE MANIFEST SIG KEY]",
        ));
    }
    let slot = match role {
        "sentinel" => ConsumerSlot::SignalSentinel,
        "spool" => ConsumerSlot::SpoolWriter,
        "metrics" => ConsumerSlot::MetricsExporter,
        "diag" => ConsumerSlot::LocalDiagCli,
        _ => return Err(io_error("invalid role")),
    };
    let catalog = Catalog::load(Path::new(&args[2]))?;
    let count = positive_count(&args[3])?;
    let idle = Duration::from_millis(args[4].parse::<u64>().map_err(io_error)?);
    if idle.is_zero() || idle > Duration::from_secs(60) {
        return Err(io_error("invalid idle timeout"));
    }
    let primary = PathBuf::from(&args[5]).join(role);
    let fallback = PathBuf::from(&args[6]).join(role);
    let mut queue = PersistentTelemetryQueue::new(primary, fallback);
    let mut host = if role == "sentinel" {
        Some(match args.get(7).map(String::as_str) {
            #[cfg(feature = "jit")]
            Some("wasm") if args.len() == 9 => load_wasm(Path::new(&args[8]))?,
            #[cfg(feature = "aot")]
            Some("aot") if args.len() == 12 => load_aot(
                Path::new(&args[8]),
                Path::new(&args[9]),
                Path::new(&args[10]),
                Path::new(&args[11]),
            )?,
            _ => {
                return Err(io_error(
                    "expected supported sentinel module mode and files",
                ));
            }
        })
    } else {
        if args.len() != 7 {
            return Err(io_error("unexpected observer arguments"));
        }
        None
    };
    let mut ring = attach_observer(&args[1], slot, role)?;
    let ring_health = DependencyHealth {
        required: true,
        available: true,
    };
    report_service_state(role, service_state(false, false, &[ring_health]));
    let histogram = LatencyHistogramNs::new();
    let sampler = AdaptiveEdgeSampler::new(500);
    let (mut sampled, mut immediate) = (0u64, 0u64);
    let mut processed = 0;
    let mut lost_total = 0u64;
    let mut last = Instant::now();
    let mut output = io::stdout().lock();
    while processed < count {
        match ring.pop_frame_for(slot) {
            Ok(Some((frame, lost))) => {
                processed += 1;
                last = Instant::now();
                lost_total = lost_total.saturating_add(lost);
                let now = VehicleOsAdapter::read_boottime_ns().map_err(io_error)?;
                let mut record = if let Some(host) = host.as_mut() {
                    let observation = observe(&catalog, host, &frame, now, lost)?;
                    let record = serde_json::to_value(&observation)?;
                    if observation.newly_quarantined {
                        let policy_score = DependencyHealth {
                            required: false,
                            available: false,
                        };
                        report_service_state(
                            role,
                            service_state(true, false, &[ring_health, policy_score]),
                        );
                        queue.append_security_audit(&json!({"event":"wasm_quarantine_observed","frame_seq":frame.frame_seq,
                          "rule_revision":observation.rule_revision,"fallback_observed":true,"ingest_boot_ns":frame.ingest_boot_ns}))?;
                    }
                    queue.append_record(SpoolClass::AuditLong, &record, Some(true))?;
                    record
                } else {
                    catalog.local_record(&frame, now, lost)?
                };
                if role == "spool" {
                    queue.append_record(SpoolClass::MediumWindow, &record, Some(true))?;
                } else if role == "metrics" {
                    histogram.record_ns(
                        now.checked_sub(frame.ingest_boot_ns)
                            .ok_or_else(|| io_error("clock regression"))?,
                    );
                    // This slot observes only frame quality and loss. It does not
                    // claim to see the separately isolated sentinel's health.
                    let sample = SpanSampleInput {
                        ctx: frame.otel,
                        is_error: record["signal_quality"] != "OK",
                        is_quarantined: false,
                        is_anti_rollback_err: false,
                        shm_drop_delta: lost,
                        spool_tmpfs_fallback_delta: 0,
                        time_trusted: frame.time_trusted == 1,
                    };
                    match sampler.decide(&sample) {
                        SampleDecision::Drop => {}
                        SampleDecision::EmitBatch => {
                            sampled += 1;
                            queue.append_record(SpoolClass::AuditLong, &record, None)?;
                        }
                        SampleDecision::EmitImmediate(reason) => {
                            immediate += 1;
                            record["sample_reason"] = json!(reason);
                            let class = if reason == "UNTRUSTED_TIME" {
                                SpoolClass::AuditLong
                            } else {
                                SpoolClass::SecurityAudit
                            };
                            queue.append_record(class, &record, Some(true))?;
                        }
                    }
                }
                if role != "metrics" {
                    serde_json::to_writer(&mut output, &record)?;
                    output.write_all(b"\n")?;
                    output.flush()?;
                }
            }
            Ok(None) | Err(RingError::Busy) => {
                if last.elapsed() >= idle {
                    return Err(io_error("idle timeout before requested frame count"));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(io_error(e)),
        }
    }
    if role == "metrics" {
        let report = json!({"kind":"local_ingest_age_summary","histogram":histogram.take_snapshot("ingest_age_ns"),
            "processed":processed,"reported_overruns":lost_total,"sampled_normal":sampled,"sampled_immediate":immediate,"remote_exported":false});
        queue.append_record(SpoolClass::AuditLong, &report, Some(true))?;
        serde_json::to_writer(&mut output, &report)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}
