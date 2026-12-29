use super::*;
use crate::lifecycle::ServiceState;
use serde_json::json;
use std::{io::Write, path::PathBuf, time::Duration};
use velox_os_adapters::VehicleOsAdapter;
use velox_shm_ipc::{ConsumerSlot, PosixSpmrMapping, TracedCanonicalFrame};
use velox_spool::PersistentTelemetryQueue;

mod observer;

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
    let queue = PersistentTelemetryQueue::new(primary, fallback);
    let host = if role == "sentinel" {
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
    let observer = observer::Observer {
        slot,
        catalog,
        count,
        idle,
        queue,
        host,
    };
    observer.run(&args[1], role)
}
