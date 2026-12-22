#!/usr/bin/env python3
"""Export a deterministic lockfile inventory, not a complete SPDX/CycloneDX SBOM."""
import hashlib
import json
from pathlib import Path
import sys
import tomllib

def inventory(path: Path) -> dict:
    raw = path.read_bytes()
    data = tomllib.loads(raw.decode("utf-8"))
    packages = [
        {"name": p["name"], "version": p["version"], "source": p.get("source", "workspace"),
         "checksum": p.get("checksum")}
        for p in data["package"]
    ]
    packages.sort(key=lambda p: (p["name"], p["version"], p["source"]))
    return {"format": "velox-cargo-lock-inventory-v1", "lock_sha256": hashlib.sha256(raw).hexdigest(),
            "packages": packages}

if __name__ == "__main__":
    print(json.dumps(inventory(Path(sys.argv[1])), indent=2, sort_keys=True))
