#!/usr/bin/env python3
"""Package or verify offline replay evidence; not a regulatory submission."""
import argparse
from datetime import date
import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import tarfile

MAX_FILE = 64 * 1024 * 1024
MAX_TOTAL = 128 * 1024 * 1024
MAX_METADATA = 1024 * 1024
MAX_FILES = 512
MAX_TAR = MAX_TOTAL + 4 * MAX_METADATA
SCOPE = "offline_replay_evidence_only"
LEGACY_SCOPE = "offline_lab_evidence_only"
MANIFEST = "manifest.json"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def canonical(value):
    return json.dumps(
        value, sort_keys=True, separators=(",", ":"), ensure_ascii=True, allow_nan=False
    ).encode("ascii")


def object_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def invalid_constant(value):
    raise ValueError(f"invalid JSON constant: {value}")


def decode_json(raw):
    return json.loads(raw, object_pairs_hook=object_pairs, parse_constant=invalid_constant)


def is_name(name):
    return (
        isinstance(name, str)
        and name not in {"", ".", "..", MANIFEST}
        and len(name.encode("utf-8")) <= 200
        and not any(ord(c) < 32 or ord(c) == 127 or c in "/\\" for c in name)
    )


def read_limited(path, limit):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > limit:
        raise ValueError(f"expected regular non-symlink file of at most {limit} bytes")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError("file size exceeds limit")
    return data


def fields(value, expected, context):
    if not isinstance(value, dict) or set(value) != set(expected.split()):
        raise ValueError(f"invalid {context} fields")


def nonempty(value, context):
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"invalid {context}")
    return value


def identifiers(value, context):
    if not isinstance(value, list):
        raise ValueError(f"expected list of {context}")
    items = [nonempty(item, context) for item in value]
    if len(set(items)) != len(items):
        raise ValueError(f"duplicate {context}")
    return sorted(items)


def metadata_and_index(metadata, filenames):
    fields(metadata, "checks build retention correction", "metadata")
    build = metadata["build"]
    fields(build, "source_revision toolchain dependency_inventory", "build")
    for key in build:
        if build[key] is not None:
            nonempty(build[key], key)
    inventory = build["dependency_inventory"]
    if inventory is not None and inventory not in filenames:
        raise ValueError("dangling dependency inventory")

    retention = metadata["retention"]
    fields(retention, "policy_reference retain_until", "retention")
    policy, until = retention["policy_reference"], retention["retain_until"]
    if policy is not None or until is not None:
        nonempty(policy, "retention policy reference")
        nonempty(until, "retain-until date")
        if date.fromisoformat(until).isoformat() != until:
            raise ValueError("expected retain-until date in YYYY-MM-DD form")

    correction = metadata["correction"]
    if correction is not None:
        fields(correction, "supersedes reason", "correction")
        if not re.fullmatch("[0-9a-f]{64}", nonempty(correction["supersedes"], "predecessor")):
            raise ValueError("invalid predecessor generation ID")
        nonempty(correction["reason"], "correction reason")

    if not isinstance(metadata["checks"], list) or not metadata["checks"]:
        raise ValueError("expected at least one recorded or unknown check")
    checks, seen = [], set()
    index = {"requirements": {}, "gates": {}, "files": {}}
    for check in metadata["checks"]:
        fields(check, "id requirements gates files status reason", "check")
        check_id = nonempty(check["id"], "check ID")
        if check_id in seen:
            raise ValueError(f"duplicate check ID: {check_id}")
        seen.add(check_id)
        links = {key: identifiers(check[key], key) for key in index}
        if not links["requirements"] or not links["gates"]:
            raise ValueError(f"check {check_id} requires requirement and gate references")
        if any(name not in filenames for name in links["files"]):
            raise ValueError(f"dangling evidence file in check {check_id}")
        if check["status"] == "recorded":
            if not links["files"] or check["reason"] is not None:
                raise ValueError("recorded check requires evidence files and null reason")
        elif check["status"] == "unknown":
            nonempty(check["reason"], "reason for unknown check")
        else:
            raise ValueError("expected recorded or unknown check status")
        checks.append({**check, **links})
        for key, names in links.items():
            for name in names:
                index[key].setdefault(name, []).append(check_id)
    referenced = set(index["files"])
    if inventory is not None:
        referenced.add(inventory)
    if referenced != filenames:
        raise ValueError("unreferenced evidence file")
    for mapping in index.values():
        for linked in mapping.values():
            linked.sort()
    return {**metadata, "checks": sorted(checks, key=lambda c: c["id"])}, index


def build_manifest(entries, metadata=None, *, legacy=False):
    manifest = {
        "schema_version": 1,
        "scope": LEGACY_SCOPE if legacy else SCOPE,
        "regulatory_submission": False,
        "files": [
            {"name": name, "size": len(data), "sha256": digest(data)}
            for name, data in sorted(entries.items())
        ],
    }
    if metadata is not None:
        normalized, index = metadata_and_index(metadata, set(entries))
        manifest.update(
            schema_version=2, metadata=normalized, trace_index=index, review_status="HOLD"
        )
        manifest["generation_id"] = digest(canonical(manifest))
    return manifest


def check_predecessor(manifest, previous):
    correction = (manifest.get("metadata") or {}).get("correction")
    if correction is None:
        if previous is not None:
            raise ValueError("predecessor provided without a correction")
        return
    if previous is None:
        raise ValueError("correction requires predecessor bundle")
    prior = read_bundle(previous)
    if prior.get("generation_id") != correction["supersedes"]:
        raise ValueError("predecessor generation ID mismatch")
    if prior["generation_id"] == manifest["generation_id"]:
        raise ValueError("correction cannot reference its own generation")


def package(output, sources, metadata=None, previous=None):
    entries = {}
    total = 0
    for path in sources:
        if not is_name(path.name) or path.name in entries:
            raise ValueError("duplicate, reserved or invalid evidence name")
        data = read_limited(path, MAX_FILE)
        total += len(data)
        if total > MAX_TOTAL or len(entries) >= MAX_FILES:
            raise ValueError("evidence size or count exceeds limit")
        entries[path.name] = data
    if not entries:
        raise ValueError("no evidence provided")
    manifest = build_manifest(entries, metadata)
    check_predecessor(manifest, previous)
    manifest_bytes = (json.dumps(manifest, sort_keys=True, indent=2) + "\n").encode("utf-8")
    if len(manifest_bytes) > MAX_METADATA:
        raise ValueError("manifest exceeds size limit")
    entries[MANIFEST] = manifest_bytes
    with output.open("xb") as raw:
        with gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w") as archive:
                for name, data in sorted(entries.items()):
                    member = tarfile.TarInfo(name)
                    member.size = len(data)
                    member.mode = 0o600
                    member.mtime = 0
                    archive.addfile(member, io.BytesIO(data))
    return manifest


def read_bundle(path):
    if path.is_symlink() or not path.is_file() or path.stat().st_size > MAX_TAR:
        raise ValueError("expected a bounded regular non-symlink bundle")
    with gzip.open(path, "rb") as stream:
        raw = stream.read(MAX_TAR + 1)
    if len(raw) > MAX_TAR:
        raise ValueError("uncompressed bundle exceeds size limit")
    entries = {}
    total = 0
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as archive:
        for member in archive:
            name = member.name
            if name in entries or (name != MANIFEST and not is_name(name)):
                raise ValueError("duplicate or invalid bundle member name")
            limit = MAX_METADATA if name == MANIFEST else MAX_FILE
            if not member.isreg() or not 0 <= member.size <= limit:
                raise ValueError("invalid bundle member type or size")
            if name != MANIFEST:
                total += member.size
            if total > MAX_TOTAL or len(entries) >= MAX_FILES + 1:
                raise ValueError("evidence size or count exceeds limit")
            with archive.extractfile(member) as stream:
                entries[name] = stream.read()
    if MANIFEST not in entries or len(entries) < 2:
        raise ValueError("missing manifest or evidence")
    manifest = decode_json(entries.pop(MANIFEST))
    if not isinstance(manifest, dict) or type(manifest.get("schema_version")) is not int:
        raise ValueError("invalid manifest")
    version = manifest["schema_version"]
    if version not in (1, 2):
        raise ValueError("unsupported manifest version")
    metadata = manifest.get("metadata")
    if version == 2 and metadata is None:
        raise ValueError("missing version 2 metadata")
    expected = build_manifest(entries, metadata if version == 2 else None,
                              legacy=manifest.get("scope") == LEGACY_SCOPE)
    if canonical(manifest) != canonical(expected):
        raise ValueError("manifest does not match bundle contents, trace index or generation ID")
    return expected


def verify(path, previous=None, expected_generation=None):
    manifest = read_bundle(path)
    if expected_generation is not None and manifest.get("generation_id") != expected_generation:
        raise ValueError("generation ID does not match expected value")
    check_predecessor(manifest, previous)
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--out", type=Path)
    mode.add_argument("--verify", type=Path)
    parser.add_argument("--metadata", type=Path)
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--expected-generation")
    parser.add_argument("files", nargs="*", type=Path)
    args = parser.parse_args()
    try:
        if args.verify is not None:
            if args.files or args.metadata is not None:
                parser.error("--verify does not accept evidence files or --metadata")
            manifest = verify(args.verify, args.previous, args.expected_generation)
            print(json.dumps({
                "integrity": "verified", "review_status": "HOLD",
                "schema_version": manifest["schema_version"],
                "generation_id": manifest.get("generation_id"),
            }, sort_keys=True))
        else:
            if not args.files or args.expected_generation is not None:
                parser.error("--out requires evidence files and does not accept --expected-generation")
            metadata = None
            if args.metadata is not None:
                metadata = decode_json(read_limited(args.metadata, MAX_METADATA))
                if not isinstance(metadata, dict):
                    raise ValueError("expected a metadata object")
            package(args.out, args.files, metadata, args.previous)
    except (ValueError, OSError, EOFError, tarfile.TarError, RecursionError) as error:
        parser.exit(2, f"evidence bundle: {error}\n")


if __name__ == "__main__":
    main()
