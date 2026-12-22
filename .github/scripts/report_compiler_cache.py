"""Read bounded metrics from the pinned sccache JSON stats format."""

import json
import sys
from pathlib import Path


def count(value):
    if type(value) is not int or value < 0:
        raise ValueError("invalid compiler cache counter")
    return value


def report(arm, snapshot):
    stats = snapshot["stats"]
    hits = count(stats["cache_hits"]["counts"].get("Rust", 0))
    misses = count(stats["cache_misses"]["counts"].get("Rust", 0))
    requests = count(stats["compile_requests"])
    writes = count(stats["cache_writes"])
    not_cacheable = count(stats["requests_not_cacheable"])
    errors = sum(count(stats[key]) for key in (
        "cache_timeouts", "cache_read_errors", "cache_write_errors",
    )) + sum(count(value) for value in stats["cache_errors"]["counts"].values())
    if hits + misses > requests:
        raise ValueError("inconsistent compiler cache counters")
    for label, value in (
        ("Rust cache hits", hits), ("Rust cache misses", misses),
        ("Compiler wrapper requests", requests), ("Successful cache writes", writes),
        ("Requests not cacheable", not_cacheable), ("Cache errors and timeouts", errors),
    ):
        print(f"- {label}: {value}")
    if errors:
        raise ValueError("compiler cache errors make this trial incomparable")
    if arm == "cold-compiler-cache" and misses > 0 and writes > 0:
        return
    if arm == "warm-compiler-cache" and hits > 0:
        return
    raise ValueError("expected Rust compile misses and writes when cold or Rust hits when warm")


if __name__ == "__main__":
    try:
        if len(sys.argv) != 3:
            raise ValueError("expected arm and local sccache statistics path")
        report(sys.argv[1], json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")))
    except (AttributeError, KeyError, OSError, TypeError, ValueError) as error:
        print(f"Compiler cache metrics failed validation: {error}", file=sys.stderr)
        sys.exit(1)
