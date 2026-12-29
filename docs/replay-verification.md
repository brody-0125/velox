# Sealed v1 verification

[한국어](replay-verification.ko.md)

Run `python3 scripts/verify_replay_outputs.py --example OUTPUT` for the bundled four inputs and identity rule. Without `--example`, the verifier checks consistency across the readers of the bundled registry and overlay. It cannot establish the original input, a custom rule's expected score or storage durability from those artifacts alone.

Diagnostics, spool output and sentinel must cover every original sequence. VSS must retain exactly the mapped sequences (101 and 102), including null rows for mapped but ineligible readings. An empty VSS file is valid when nothing maps. Real boot time advances between readers, so later readers can observe expiry. The verifier checks conversions where a source value is known. VSS alone carries no evaluation age.

`verified` means the checked contracts held. Inspect `degraded` and `fallbacks` separately. Fallback suppresses the score even for a valid measurement. Sealed readers cannot report ring loss. Run `python3 -m unittest discover -s scripts/tests -p test_sealed_contract.py` for the projection matrix and negative controls.
