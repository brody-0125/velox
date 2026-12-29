#!/usr/bin/env python3
"""Collect release compiler artifacts and the normal target graph inside the image build."""
import hashlib
import json
from pathlib import Path
import re
import subprocess

RUNTIME = "velox-runtime"
VSS = "velox-vss-adapter"
ROOTS = {RUNTIME: ("--no-default-features", "--features", "aot"), VSS: ()}
BINARIES = {
    RUNTIME: {"signal_sentinel", "rt_collector", "spool_writer", "metrics_exporter",
              "local_diag_cli", "velox_runtime"},
    VSS: {"vss_adapter"},
}
CARGO = ["cargo", "--locked", "--offline"]


def sha(data):
    return hashlib.sha256(data).hexdigest()


def canonical(data):
    return (json.dumps(data, sort_keys=True, separators=(",", ":"), allow_nan=False) + "\n").encode()


def source_hash(files):
    """Bind relative path and content. Reject ambiguous paths and duplicate inputs."""
    names = {}
    for name, blob in files:
        if name in names or name.startswith("/") or ".." in name.split("/"):
            raise ValueError("invalid source path")
        names[name] = sha(blob)
    return sha(canonical(names))


INPUTS = ("Cargo.toml", "Cargo.lock", "crates", "canonical_model", "adapters", "examples",
          "Dockerfile", "scripts/image_build.py", "deploy/container/run-aot-replay.sh",
          "deploy/container/replay-aot.sha256")


def build_inputs():
    for item in INPUTS:
        path = Path(item)
        for entry in (path.rglob("*") if path.is_dir() else [path]):
            if entry.is_symlink():
                raise ValueError("unexpected source link")
            if entry.is_file():
                yield entry.as_posix(), entry.read_bytes()


def normal_graph(tree, artifacts, root):
    """cargo tree, resolved for the target, cross-checked against emitted libraries."""
    stack, edges, nodes = [], set(), set()
    for line in tree.splitlines():
        row = re.fullmatch(r"(\d+)([A-Za-z_][\w-]*) v([^\s]+)(?: \([^)]*\))?(?: \(\*\))?", line)
        if not row:
            raise ValueError(f"unrecognized cargo tree row {line!r}")
        depth, name, version = row.groups()
        depth = int(depth)
        key = f"{name}@{version}"
        if key not in artifacts or depth > len(stack) or (depth == 0 and (stack or name != root)):
            raise ValueError(f"unattested dependency or bad tree depth for {key}")
        if name in {"cranelift-codegen", "wasmtime-internal-cranelift"}:
            raise ValueError("JIT dependency in AOT runtime")
        stack = stack[:depth]
        if stack:
            edges.add((stack[-1], key))
        nodes.add(key)
        stack.append(key)
    if not stack:
        raise ValueError("missing normal dependency graph")
    return {"root": stack[0], "edges": sorted(edges),
            "packages": {key: artifacts[key] for key in sorted(nodes)}}


def command(*args):
    return subprocess.check_output(args, text=True)


def build(root, target, metadata):
    opts = [*CARGO[1:], "-p", root, *ROOTS[root]]
    output = command("cargo", "build", *opts, "--release", "--bins",
                     "--message-format=json-render-diagnostics")
    artifacts, bins = {}, {}
    for message in map(json.loads, output.splitlines()):
        if message["reason"] != "compiler-artifact" or message["profile"]["test"]:
            continue
        pkg = metadata[message["package_id"]]
        key = pkg["name"] + "@" + pkg["version"]
        if "bin" in message["target"]["kind"] and pkg["name"] == root:
            executable = Path(message["executable"])
            bins[executable.name] = sha(executable.read_bytes())
        if "lib" not in message["target"]["kind"] and "rlib" not in message["target"]["kind"]:
            continue
        rec = {"source": pkg["source"] or "workspace",
               "features": sorted(message["features"]), "license": pkg["license"]}
        if key in artifacts and artifacts[key]["source"] != rec["source"]:
            raise ValueError("ambiguous package source")
        if key in artifacts:
            rec["features"] = sorted(set(artifacts[key]["features"] + rec["features"]))
        artifacts[key] = rec
    if set(bins) != BINARIES[root]:
        raise ValueError("unexpected set of release binaries")
    tree = command("cargo", "tree", *opts, "--target", target, "--edges", "normal,no-proc-macro",
                   "--prefix", "depth", "--charset", "ascii")
    return {**normal_graph(tree, artifacts, root), "executables": bins}


def main():
    inputs = source_hash(build_inputs())
    rustc = command("rustc", "-vV")
    host = next(line[6:] for line in rustc.splitlines() if line.startswith("host: "))
    meta = json.loads(command("cargo", "metadata", "--format-version", "1", *CARGO[1:]))
    packages = {pkg["id"]: pkg for pkg in meta["packages"]}
    report = {"schema": 1, "target": host, "profile": "release", "rustc": rustc.splitlines()[0],
              "source_sha256": inputs, "lock_sha256": sha(Path("Cargo.lock").read_bytes()),
              "graphs": {root: build(root, host, packages) for root in ROOTS}}
    Path("/runtime-build.json").write_bytes(canonical(report))


if __name__ == "__main__":
    main()
