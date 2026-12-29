# Sealed v1 verification

[한국어](replay-verification.ko.md)

Run `python3 scripts/verify_replay_outputs.py --example OUTPUT` for the bundled four inputs and identity rule. Without `--example`, the verifier checks consistency across the readers of the bundled registry and overlay. It cannot establish the original input, a custom rule's expected score or storage durability from those artifacts alone.

Diagnostics, spool output and sentinel must cover every original sequence. VSS must retain exactly the mapped sequences (101 and 102), including null rows for mapped but ineligible readings. An empty VSS file is valid when nothing maps. Real boot time advances between readers, so later readers can observe expiry. The verifier checks conversions where a source value is known. VSS alone carries no evaluation age.

`verified` means the checked contracts held. Inspect `degraded` and `fallbacks` separately. Fallback suppresses the score even for a valid measurement. Sealed readers cannot report ring loss. Run `python3 -m unittest discover -s scripts/tests -p test_sealed_contract.py` for the projection matrix and negative controls.

## Rule execution

The internal evaluator rounds the canonical value times 1,000 to the nearest integer, with ties away from zero. The signed i32 limit applies after rounding. A conversion failure avoids Wasm. The v1 sentinel still presents this case as INVALID. A host fallback records the fault category, fuel and whether this call changed the module to quarantined. Only successful execution carries a score. The rule decides the sign. A raw threshold and a threshold on rounded milli-units can differ near the boundary.

## Logical scoring

The optional JIT example consumes decision JSONL produced by the measurement receiver. Run `cargo run --locked -p velox-runtime --example scored_replay -- decisions.jsonl`. Use trusted receiver output. This consumer checks eligibility and does not authenticate decisions or re-evaluate the source schedule.

Only an accepted delivery whose source/channel view is fresh at exactly its generation and sequence runs the identity rule. A duplicate or tick can leave a fresh value visible without scoring it again. Preserve event order across clock regressions. Reject malformed input before running Wasm. The input and output are each limited to 16 MiB and 16,384 events. This is a finite session with a new host per run. No live IPC, external publication or vehicle commands.

For a single-process test, run `bash scripts/check-scored-replay.sh QUALITY_CHECKOUT EMBEDDED_CHECKOUT`. The check stages the scorer beside the actual receiver in a temporary archive and reads the existing restart and withdrawal schedules. See the pinned revisions in [CI](../.github/workflows/scored-replay.yml). Only the scorer runs Wasm. Once both upstream changes land, both checkout arguments can point to the same integrated revision.

## Scored run evidence

For Python 3.11+ and a Linux JIT checkout, capture a new local bundle after the single-process checks. Use the two revisions from [the interoperability workflow](../.github/workflows/scored-replay.yml) or compatible checkouts.

```bash
bash scripts/check-scored-replay.sh "$QUALITY" "$EMBEDDED" \
    "$EMBEDDED/tests/embedded/restart.jsonl" ./new-run
python3 scripts/scored_replay_evidence.py verify ./new-run
```

The script runs the quality suite with the scored binary and checks the embedded fixtures with both identity and trapping rules. The optional saved run uses the identity rule. Each run keeps the exact registry, schedule, rule bytes and scored decisions. The schedule contains the binding profile, session generations, logical time and delivery order. The completion marker binds the executable digest, artifact digests, counts and reasons. Reject missing markers and mismatched files. The verifier checks internal consistency only. A local digest cannot prove origin, power-loss durability or remote acceptance.

Count deliveries by input disposition. Ticks count separately. Every event has exactly one execution outcome. A completed run may be degraded. Only the first trap changes the quarantine state. Sequence gaps are observations within one source/channel/generation. Without a sender inventory, confirmed source loss remains unknown even after a gap. Compare these checks with [the proposed decision](decisions/0005-scored-evidence.md).
