# Local spool write budgets and target evidence

English / [한국어](local-spool-write-budgets.ko.md)

The local NDJSON spool can enforce exclusive byte allowances by class
and a shared limit on bytes attempted per time window. These limits bound writes from a single
cooperating queue. They do not reserve physical disk blocks or demonstrate
hardware isolation, Automotive Safety Integrity Level (ASIL) or Quality
Management (QM) separation.

## Configure the local queue

Construct a `PersistentTelemetryQueue` with distinct primary and fallback
directories that this queue owns exclusively. Call `with_write_limits`
before writing. In `SpoolWriteLimits`, the six `class_bytes` entries
follow `SpoolClass::ALL`. Each entry limits one class independently
in each directory. Classes cannot borrow from one another. A zero class
limit disables nonempty writes for that class.

The byte calculation includes recognized segments, class-tagged pending
files left by an interrupted write, and the full new temporary copy.
An append that rewrites a segment needs space for both the old segment
and its replacement. Recovery needs quota for the staged copy in the
primary directory before deleting the fallback source. Existing
per-segment size and count limits also apply. With the same settings
across reopens, resident usage is reconstructed from file lengths.
A queue without write limits keeps the existing append and recovery
behavior.

The window starts when the caller configures a bounded queue. Each queue instance tracks attempted bytes across both directories.
`max_attempt_bytes` applies to replacement, rotation, fallback, and
recovery writes across both directories. It charges the complete
temporary copy before attempting it and does not refund failed writes.
The fixed window permits boundary bursts; the clock is monotonic and
the rate state and counters reset when the queue process reopens. These
are logical byte counts, not block I/O, metadata writes, or a filesystem
rate limiter. They do not account for compressed spool paths or other
queue implementations.

## Handle exhaustion and write failure

| Event | What the caller observes |
| --- | --- |
| Class byte quota exhausted | `StorageFull`, one quota rejection, no write or automatic fallback for that check. |
| Write-attempt window exhausted | `WouldBlock`, one rate rejection, no new payload write. Repeated retry before the window expires may fail again. |
| Storage error before rename | A real I/O error from the storage operation. An automatic fallback can succeed if it meets both budget checks. The write-failure counter still includes a failed replacement attempt. |
| Directory sync fails after rename | An error with uncertain durability; the queue does not retry on fallback after installing the segment. |

`write_stats` returns in-memory counters for attempted copy bytes,
quota and rate rejections, and failures returned by the replacement
operation. Errors before the replacement begins, such as inability to
open the spool directory, remain ordinary I/O errors and are not
replacement failures. A retry after an ambiguous error needs application
reconciliation, not a blind duplicate append.

An unclassified legacy pending file prevents quota admission in that
directory. Before migration, stop its writers and review those files
rather than assuming they are safe to delete. Do not let other processes
write the managed directories, and do not put the primary and fallback
aliases on the same directory. Distinct directories can still share a
filesystem and cannot protect each other from physical space exhaustion.

## Verify on a host

```sh
cargo test --locked --offline -p velox-spool
```

The ordinary-file suite uses small class limits and injects a
`StorageFull` error after one byte of a temporary write. It checks
cleanup, old segment retention, fallback, recovery, and continued
accounting. It does not fill a real disk, measure a device endurance
limit, or verify a particular filesystem's power-loss behavior.

## Evidence required for target claims

Record each claim independently; leave it in `HOLD` until target
artifacts and acceptance results are available.

| Claim | Required evidence |
| --- | --- |
| Isolation of storage writes | Target board/image and filesystem identity, partition and volume mapping, service credentials and write permissions, quota configuration, and captured results for denied cross-boundary writes. |
| Resource and recovery limits | I/O workload and sample rate, existing disk occupancy, fallback placement, predeclared limits and pass criteria, time-stamped exhaustion and recovery traces, latency / bandwidth measurements, and missing-data markers. |
| Hardware and safety isolation | Target fault-containment architecture, OS and hardware enforcement features and configuration, approved fault plan, hardware-in-the-loop evidence, reviewer and independent disposition. A software-only pass does not satisfy this claim. |

For each result, retain the build commit, target and configuration
digest, test procedure version, observed results, artifacts, and
approver. Mark evidence with its scope: synthetic host, target software,
or target hardware. Do not promote one scope to another.
