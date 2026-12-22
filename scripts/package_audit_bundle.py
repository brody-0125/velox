#!/usr/bin/env python3
"""Package named offline evidence files with checksums; not a regulatory submission."""
import argparse
import gzip
import hashlib
import io
import json
from pathlib import Path
import tarfile

MAX_FILE = 64 * 1024 * 1024
MAX_TOTAL = 128 * 1024 * 1024

def package(output, sources):
    entries = {}
    total = 0
    for path in sources:
        if path.is_symlink() or not path.is_file():
            raise ValueError("expected a regular non-symlink file")
        if path.stat().st_size > MAX_FILE:
            raise ValueError("file too large")
        with path.open("rb") as f:
            data = f.read(MAX_FILE + 1)
        total += len(data)
        if len(data) > MAX_FILE or total > MAX_TOTAL:
            raise ValueError("evidence size exceeds limit")
        if path.name in entries or path.name == "manifest.json" or path.name in ("", ".", ".."):
            raise ValueError("duplicate or reserved evidence name")
        entries[path.name] = data
    if not entries:
        raise ValueError("no evidence provided")
    manifest = {"schema_version": 1, "scope": "offline_lab_evidence_only",
                "regulatory_submission": False,
                "files": [{"name": n, "size": len(d), "sha256": hashlib.sha256(d).hexdigest()} for n,d in sorted(entries.items())]}
    entries["manifest.json"] = (json.dumps(manifest, sort_keys=True,indent=2)+"\n").encode()
    with output.open("xb") as raw:
        with gzip.GzipFile(fileobj=raw, mode="wb", filename="", mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w") as archive:
                for name, data in sorted(entries.items()):
                    info=tarfile.TarInfo(name)
                    info.size=len(data)
                    info.mode=0o600
                    info.mtime=0
                    archive.addfile(info,io.BytesIO(data))
    return manifest

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out",type=Path, required=True)
    p.add_argument("files",nargs="+",type=Path)
    args=p.parse_args()
    package(args.out,args.files)

if __name__=="__main__":
    main()
