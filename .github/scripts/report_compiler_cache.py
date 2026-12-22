"""Report bounded sccache 0.12.0 metrics and mark healthy archives for saving."""

import json
import os
import sys
from pathlib import Path


def count(value):
    if type(value) is not int or value < 0:
        raise ValueError("invalid compiler cache counter")
    return value


def report(snapshot):
    stats = snapshot["stats"]
    hits = count(stats["cache_hits"]["counts"].get("Rust", 0))
    misses = count(stats["cache_misses"]["counts"].get("Rust", 0))
    requests = count(stats["compile_requests"])
    writes = count(stats["cache_writes"])
    errors = sum(count(stats[key]) for key in (
        "cache_timeouts", "cache_read_errors", "cache_write_errors",
    )) + sum(count(value) for value in stats["cache_errors"]["counts"].values())
    if hits + misses > requests:
        raise ValueError("inconsistent compiler cache counters")
    for label, value in (
        ("Rust cache hits", hits), ("Rust cache misses", misses),
        ("Compiler wrapper requests", requests), ("Successful cache writes", writes),
        ("Cache errors and timeouts", errors),
    ):
        print(f"- {label}: {value}")
    return writes > 0 and errors == 0


if __name__ == "__main__":
    try:
        if report(json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))):
            with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
                output.write("save=true\n")
    except (AttributeError, IndexError, KeyError, OSError, TypeError, ValueError):
        print("Could not validate sccache statistics; skipping cache save.", file=sys.stderr)
        sys.exit(1)
