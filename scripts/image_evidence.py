#!/usr/bin/env python3
"""Capture and verify one local AOT image. The only deployment verdict is HOLD."""
import argparse
from datetime import datetime, timezone
from io import BytesIO
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile

from image_build import BINARIES, INPUTS, canonical, sha, source_hash
from image_sbom import REVISION, SHA256, document
from verify_replay_outputs import verify as verify_replay

NAMES = ("runtime-build.json", "velox.spdx.json", "replay.json")
LEGACY_NAMES = ("lab-build.json", *NAMES[1:])
LEGACY_TYPE = "https://github.com/brody-0125/velox/attestations/lab-image/v1"
LEGACY_PINS = "/opt/velox/lab-aot.sha256"
FILE_LIMIT = 16 * 1024 * 1024
TYPE = "https://github.com/brody-0125/velox/attestations/runtime-image/v1"
PIN_FILE = "deploy/container/replay-aot.sha256"
IMAGE_PINS = "/opt/velox/replay-aot.sha256"
FIXTURE = "/opt/velox/fixture/"
FIXTURE_NAMES = ("test-only.cwasm", "test-only.manifest.json", "test-only.pub", "test-only.sig")


def run(*args, timeout=90):
    return subprocess.check_output(args, timeout=timeout)


def strict(raw):
    def unique(pairs):
        obj = dict(pairs)
        if len(obj) != len(pairs):
            raise ValueError("repeated JSON member")
        return obj

    def bad_number(_):
        raise ValueError("invalid number")

    return json.loads(raw, object_pairs_hook=unique, parse_constant=bad_number)


def read(path, limit=FILE_LIMIT):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > limit:
        raise ValueError(f"invalid evidence file {path.name}")
    return path.read_bytes()


def fixture_pins(raw):
    """Accept exactly the four reviewed paths, with no aliases or duplicate rows."""
    pins = {}
    for line in raw.decode("ascii").splitlines():
        digest, _, name = line.partition("  ")
        if not SHA256.fullmatch(digest) or name not in FIXTURE_NAMES or name in pins:
            raise ValueError("unexpected fixture pin")
        pins[name] = digest
    if set(pins) != set(FIXTURE_NAMES):
        raise ValueError("incomplete fixture pins")
    return {FIXTURE + name: digest for name, digest in pins.items()}


def check_fixture_inventory(sbom, raw, *, legacy=False):
    """Compare against checkout pins even for a correctly signed inventory."""
    expected = {**fixture_pins(raw), (LEGACY_PINS if legacy else IMAGE_PINS): sha(raw)}
    seen = set()
    for entry in sbom["files"]:
        name = entry["fileName"]
        if not name.startswith("./") or any(part in ("", ".", "..") for part in name[2:].split("/")):
            raise ValueError("unexpected image filename")
        path = name[1:]
        if path.startswith(FIXTURE) or path in (IMAGE_PINS, LEGACY_PINS):
            digests = [c["checksumValue"] for c in entry["checksums"] if c["algorithm"] == "SHA256"]
            if path not in expected or path in seen or digests != [expected[path]]:
                raise ValueError("fixture inventory differs from checkout")
            seen.add(path)
    if seen != set(expected):
        raise ValueError("missing pinned fixture file")


def source_files(revision):
    if not REVISION.fullmatch(revision):
        raise ValueError("expected a full source revision")
    raw = run("git", "-c", "core.autocrlf=false", "archive", "--format=tar", revision, "--", *INPUTS)
    with tarfile.open(fileobj=BytesIO(raw)) as archive:
        for entry in archive:
            if entry.isdir():
                continue
            if not entry.isfile() or entry.size > FILE_LIMIT:
                raise ValueError("invalid build input")
            yield entry.name, archive.extractfile(entry).read()


def container_file(container, path, limit=FILE_LIMIT):
    blob = run("docker", "cp", f"{container}:{path}", "-")
    with tarfile.open(fileobj=BytesIO(blob)) as archive:
        members = archive.getmembers()
        if (len(members) != 1 or not members[0].isfile() or members[0].size > limit
                or Path(members[0].name).name != Path(path).name):
            raise ValueError(f"unexpected image file at {path}")
        return archive.extractfile(members[0]).read()


def inventory(container, source, revision, digest, created):
    status = container_file(container, "/var/lib/dpkg/status")
    files = {}
    for names in BINARIES.values():
        for name in names:
            path = f"/usr/local/bin/{name}"
            files[path] = container_file(container, path, 128 * 1024 * 1024)
    for path in ("canonical_model/signals.yaml", "adapters/vss/canonical_to_vss.yaml",
                 "examples/replay.jsonl", "deploy/container/run-aot-replay.sh"):
        dst = "/usr/local/bin/velox-runtime" if path.endswith(".sh") else "/opt/velox/" + path
        files[dst] = container_file(container, dst)
        if files[dst] != source[path]:
            raise ValueError("packaged runtime input does not match checkout")
    files[IMAGE_PINS] = container_file(container, IMAGE_PINS, 4096)
    if files[IMAGE_PINS] != source[PIN_FILE]:
        raise ValueError("image pin file differs from checkout")
    for path, expected in fixture_pins(source[PIN_FILE]).items():
        files[path] = container_file(container, path)
        if sha(files[path]) != expected:
            raise ValueError("image AOT fixture differs from checkout")
    raw = container_file(container, "/opt/velox/runtime-build.json")
    files["/opt/velox/runtime-build.json"] = raw
    build = strict(raw)
    if build["source_sha256"] != source_hash(source.items()):
        raise ValueError("image source differs from Git revision")
    sbom, counts = document(digest, revision, created, build, source["Cargo.lock"], status, files)
    return raw, sbom, counts, sha(status)


def inspect_image(image, revision):
    source = dict(source_files(revision))
    [item] = strict(run("docker", "image", "inspect", image))
    config = item["Config"]
    digest = item["Id"].removeprefix("sha256:")
    if (not SHA256.fullmatch(digest) or config["Labels"]["org.opencontainers.image.revision"] != revision
            or config["User"] != "10001:10001" or item["Os"] != "linux" or item["Architecture"] != "amd64"
            or config["Entrypoint"] != ["/usr/local/bin/velox-runtime"] or config["Cmd"] != ["/data/run"]):
        raise ValueError("unexpected image identity, user, platform or launch configuration")
    stamp = datetime.fromisoformat(item["Created"]).astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    container = run("docker", "create", "--network=none", "--cap-drop=ALL",
                    "--security-opt=no-new-privileges", "--pids-limit=64", "--memory=1g",
                    "sha256:" + digest).decode().strip()
    if not SHA256.fullmatch(container):
        raise ValueError("invalid local container id")
    try:
        build, sbom, counts, os_hash = inventory(container, source, revision, digest, stamp)
        run("docker", "start", "-a", container)
        if run("docker", "inspect", "--format", "{{.State.ExitCode}}", container).strip() != b"0":
            raise ValueError("image replay failed")
        with tempfile.TemporaryDirectory() as tmp:
            for file in ("collector.json", "sentinel.jsonl", "diag.jsonl", "spool.jsonl", "metrics.json", "vss.jsonl"):
                (Path(tmp) / file).write_bytes(container_file(container, f"/data/run/{file}"))
            replay = verify_replay(Path(tmp))
    finally:
        run("docker", "rm", "-f", container)
    return digest, dict(zip(NAMES, (build, sbom, canonical(replay)))), counts, os_hash


def key_id(public):
    read(public, 4096)
    der = run("openssl", "pkey", "-pubin", "-in", public, "-outform", "DER")
    # Reject other key formats, including keys that could sign a different protocol.
    if len(der) != 44 or not der.startswith(bytes.fromhex("302a300506032b6570032100")):
        raise ValueError("expected an Ed25519 verification key")
    return sha(der)


def verify_signature(public, key, message, signature):
    if key_id(public) != key or len(read(signature, 64)) != 64:
        raise ValueError("unexpected signer or signature length")
    read(message)
    run("openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", public,
        "-sigfile", signature, "-in", message)


def statement(digest, revision, data, counts, os_hash, key, *, legacy=False):
    names = LEGACY_NAMES if legacy else NAMES
    if not (SHA256.fullmatch(digest) and REVISION.fullmatch(revision)
            and SHA256.fullmatch(key) and SHA256.fullmatch(os_hash) and set(data) == set(names)):
        raise ValueError("incomplete image binding")
    return canonical({
        "_type": "https://in-toto.io/Statement/v1", "predicateType": LEGACY_TYPE if legacy else TYPE,
        "subject": [{"name": "velox-lab-docker-image-id" if legacy else "velox-runtime-docker-image-id", "digest": {"sha256": digest}}] +
                   [{"name": name, "digest": {"sha256": sha(data[name])}} for name in names],
        "predicate": {"revision": revision, "scope": "offline_lab" if legacy else "offline_replay", "issuer_key_sha256": key,
                      "inventory": counts, "dpkg_status_sha256": os_hash,
                      "signer": "ephemeral_lab" if legacy else "ephemeral_test", "release": "HOLD", "deployment_authorized": False},
    })


def capture(dest, digest, revision, data, counts, os_hash):
    dest.mkdir(mode=0o700)
    for name in NAMES:
        (dest / name).write_bytes(data[name])
    with tempfile.TemporaryDirectory() as private:
        key = Path(private) / "temporary.pem"
        run("openssl", "genpkey", "-algorithm", "ED25519", "-out", key)
        public = dest / "runtime-public.pem"
        run("openssl", "pkey", "-in", key, "-pubout", "-out", public)
        fingerprint = key_id(public)
        (dest / "statement.json").write_bytes(statement(digest, revision, data, counts, os_hash, fingerprint))
        run("openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", dest / "statement.json",
            "-out", dest / "statement.sig")
    return verify(dest, digest, revision, fingerprint)


def verify(dest, digest, revision, expected_key):
    message = dest / "statement.json"
    # Select a complete format. Never mix subject names, key paths or fixture pins.
    body = read(message)
    signed = strict(body)
    legacy = signed["predicateType"] == LEGACY_TYPE
    public = "lab-public.pem" if legacy else "runtime-public.pem"
    verify_signature(dest / public, expected_key, message, dest / "statement.sig")
    data = {name: read(dest / name) for name in (LEGACY_NAMES if legacy else NAMES)}
    pred = signed["predicate"]
    counts = pred["inventory"]
    if body != statement(digest, revision, data, counts, pred["dpkg_status_sha256"], expected_key, legacy=legacy):
        raise ValueError("signature subject differs from expected evidence")
    pins = read(Path(__file__).resolve().parents[1] / PIN_FILE, 4096)
    check_fixture_inventory(strict(data["velox.spdx.json"]), pins, legacy=legacy)
    return {"scope": pred["scope"], "image_sha256": digest, "revision": revision, "issuer_key_sha256": expected_key,
            "statement_sha256": sha(body), "inventory": counts, "signature_verified": True,
            "deployment_authorized": False, "release": "HOLD"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(required=True, dest="command")
    for command in ("capture", "verify"):
        action = sub.add_parser(command)
        action.add_argument("--directory", type=Path, required=True)
        action.add_argument("--revision", required=True)
        if command == "capture":
            action.add_argument("--image", required=True)
        else:
            action.add_argument("--image-sha256", required=True)
            action.add_argument("--expected-key-sha256", required=True)
    args = parser.parse_args()
    if args.command == "capture":
        digest, data, counts, os_hash = inspect_image(args.image, args.revision)
        result = capture(args.directory, digest, args.revision, data, counts, os_hash)
    else:
        result = verify(args.directory, args.image_sha256, args.revision, args.expected_key_sha256)
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
