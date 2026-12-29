# Spool I/O comparison

[한국어](README.ko.md)

Run the [workflow](../../.github/workflows/spool-verify.yml) or run
`bash lab/spool/run.sh` from a full clone on Linux with Rust, Python 3,
a private mount namespace and sudo for the tmpfs test. Each run uses fresh
worktrees and writes `results.txt` in the repository root.

The comparison pins the inline baseline, bounded writer and single-pass
admission revisions in `run.sh`. It tests each revision before adding timing
hooks to that disposable copy. The hooks measure real staging, HTTP through
receipt validation and acknowledgement. The delay case adds 2 ms to each
disk call. The 32-lane case rotates writer capacities 1, 4 and 32.
Eight workloads across six orders yield 168 trials.

Stage, HTTP and acknowledgement times are means per measured request.
Queue p99 covers individual writer operations after admission and is null
for inline calls. I/O fraction is total stage plus acknowledgement time
divided by elapsed time, including injected delay. Warmup is excluded from
timings and included in the HTTP and ledger identity checks.
