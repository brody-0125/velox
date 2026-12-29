"""Compare two local Velox checkouts on a single Linux host."""
import json
from pathlib import Path
from statistics import median
import shutil
import subprocess
import sys
import tempfile
from time import perf_counter_ns

from verify_replay_outputs import verify


def build(root, target, dest):
    def run(*args):
        subprocess.run(args, cwd=root, check=True)

    run("git", "rev-parse", "HEAD")
    if target.exists():
        # Discard local crate products even if checkout timestamps agree.
        for manifest in root.glob("crates/*/*/Cargo.toml"):
            run("cargo", "clean", "--release", "--target-dir", target,
                "--locked", "-p", manifest.parent.name)
    run("cargo", "build", "--locked", "--release", "--target-dir", target,
        "-p", "velox-runtime", "-p", "velox-vss-adapter", "--bins",
        "--example", "build_replay_wasm")
    dest.mkdir()
    for name in ("velox_runtime", "signal_sentinel", "spool_writer",
                 "metrics_exporter", "local_diag_cli", "vss_adapter"):
        shutil.copy2(target / "release" / name, dest / name)
    run(target / "release/examples/build_replay_wasm",
        "examples/sentinel_observation_score.wat", dest / "score.wasm")


def semantics(out):
    verify(out)
    rows = {}
    for path in sorted(out.glob("*.jsonl")):
        records = [json.loads(line) for line in path.read_text().splitlines()]
        for record in records:
            for key in ("ingest_age_ns", "ingest_boot_ns"):
                record.pop(key, None)
        rows[path.name] = records
    metrics = json.loads((out / "metrics.json").read_text())
    del metrics["histogram"]
    return rows, metrics


def compare(base, head, work, reuse_head=False):
    bins = [work / ("baseline" if reuse_head else "base"), work / "head"]
    build(base, work / "target", bins[0])
    if not reuse_head:
        build(head, work / "target", bins[1])
    # Avoid scheduling-dependent TTL transitions in the timing workload.
    registry = work / "registry.yaml"
    source = (base / "canonical_model/signals.yaml").read_text()
    registry.write_text(source.replace("default_ttl_ms: 100\n", "default_ttl_ms: 60000\n"))
    replay = work / "frames.jsonl"
    replay.write_bytes((base / "examples/replay.jsonl").read_bytes() * 32)
    overlay = base / "adapters/vss/canonical_to_vss.yaml"
    times = [[], []]
    reference = None
    for pair in range(22):
        for i in ((0, 1) if pair % 2 == 0 else (1, 0)):
            with tempfile.TemporaryDirectory(dir=work) as out:
                cmd = [bins[i] / "velox_runtime", "sealed", registry, overlay,
                       replay, "42", out, "wasm", bins[i] / "score.wasm"]
                start = perf_counter_ns()
                subprocess.run(cmd, check=True, stderr=subprocess.PIPE)
                elapsed = (perf_counter_ns() - start) / 1e6
                result = semantics(Path(out))
                if reference is None:
                    reference = result
                if reference != result:
                    raise ValueError(f"Replay mismatch at pair {pair}, checkout {i}")
                if pair >= 2:
                    times[i].append(round(elapsed, 3))
    for name, samples in zip(("base", "head"), times):
        print(name, "ms", samples)
        print(name, "median_ms", median(samples), "p95_ms", sorted(samples)[18])
    print("paired_median_percent", median(100 * (b/a - 1) for a, b in zip(*times)))


if __name__ == "__main__":
    if len(sys.argv) not in (3, 4):
        sys.exit("usage: compare_replay.py BASE HEAD [DESIGN_BASELINE]")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        base, head = (Path(arg).resolve() for arg in sys.argv[1:3])
        print("Comparison against PR base", flush=True)
        compare(base, head, work)
        if len(sys.argv) == 4:
            print("Comparison against design baseline", flush=True)
            compare(Path(sys.argv[3]).resolve(), head, work, reuse_head=True)
