//! Finite replay supervisor. No shared writable metadata or named segment.
use super::{io_error, replay_frames};
use serde_json::json;
use std::{
    env,
    fs::{File, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::{Command, Stdio},
};
use velox_shm_ipc::{
    sealed::{seal, SEALED_STDIN},
    spmr_ring::MAX_CAPACITY,
};

fn output(dir: &Path, name: &str) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(name))
}

pub(super) fn run(args: &[String]) -> io::Result<()> {
    let [yaml, overlay, replay, nonce, out, mode, files @ ..] = args else {
        return Err(io_error("usage: velox_runtime sealed YAML OVERLAY REPLAY NONCE OUT (wasm FILE | aot NATIVE MANIFEST SIG KEY)"));
    };
    if !matches!((mode.as_str(), files.len()), ("wasm", 1) | ("aot", 4)) {
        return Err(io_error("invalid sentinel inputs"));
    }
    let frames = replay_frames(yaml, replay, nonce, MAX_CAPACITY)?;
    let input = seal(&frames).map_err(io_error)?;
    let exe = env::current_exe()?;
    let bin = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let out = Path::new(out);
    let count = frames.len().to_string();
    let mut collector = output(out, "collector.json")?;
    writeln!(
        collector,
        "{}",
        json!({"published":frames.len(),"mode":"offline_replay","time_trusted":false,"transport_mode":"listen_only","ipc":"sealed_memfd_v1"})
    )?;
    drop(frames);
    for (role, name) in [
        ("signal_sentinel", "sentinel.jsonl"),
        ("spool_writer", "spool.jsonl"),
        ("metrics_exporter", "metrics.json"),
        ("local_diag_cli", "diag.jsonl"),
        ("vss_adapter", "vss.jsonl"),
    ] {
        let mut child = Command::new(bin.join(role));
        child
            .stdin(Stdio::from(input.try_clone()?))
            .stdout(Stdio::from(output(out, name)?))
            .arg(SEALED_STDIN)
            .arg(yaml);
        if role == "vss_adapter" {
            child.arg(overlay).arg(&count).arg("5000");
        } else {
            child
                .arg(&count)
                .arg("5000")
                .arg(out.join("spool"))
                .arg(out.join("fallback"));
            if role == "signal_sentinel" {
                child.arg(mode).args(files);
            }
        }
        if !child.status()?.success() {
            return Err(io_error(format!("sealed replay failed in {role}")));
        }
    }
    Ok(())
}
