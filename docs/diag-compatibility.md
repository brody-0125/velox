# Local diagnostic JSONL compatibility

English / [한국어](diag-compatibility.ko.md)

The [provider and consumer manifest](../contracts/local-diag-observation.v1.json) describes the `canonical_observation` records that `local_diag_cli` writes to `diag.jsonl` during a local replay. The consumer in this contract is `check_diag_compat.py`. The contract excludes shared-memory layouts, UDP frames, Wasm modules, and third-party readers.

The existing JSON Lines format has no inline version marker. Keep the versioned provider manifest with the output as a sidecar and pass it explicitly to the reader. The command checks the declared contract and the records supplied to it; it cannot infer a file's original producer or authenticate its manifest.

## Compare two declarations

```sh
python3 scripts/check_diag_compat.py compare OLD_MANIFEST.json NEW_MANIFEST.json
```

Within the same major version, the required field set and its types must stay unchanged. An existing optional field cannot be removed or retyped. A new optional field is allowed when the minor version increases. The older reader skips that field; the newer reader accepts older records without it. A different major version is not readable through this check, even if a particular sample happens to match. The 1.1 `observer_label` example exists only in test fixtures, not in the current producer.

A matching schema does not establish timing or operational suitability. Changes to the declared clock, delivery deadline, or grade require separate evidence and review before use with that consumer. This tool does not accept an evidence claim as approval and never marks a consumer as qualified. The declared version 1.0 contract uses local boot-relative measurements, promises no delivery deadline, and covers an offline development replay only.

## Read a replay artifact

Generate `./replay-output/diag.jsonl` with the [local replay](../README.md#quick-start), then run:

```sh
python3 scripts/check_diag_compat.py read \
  contracts/local-diag-observation.v1.json \
  contracts/local-diag-observation.v1.json \
  ./replay-output/diag.jsonl
```

The first manifest describes the producer. The second describes the reader. The checker rejects missing required fields, undeclared provider fields, invalid types, and non-null values on stale or invalid observations. The reader recognizes only the fields in its own manifest. Exit status 0 means the check succeeded, 2 means the schema or input was rejected, and 3 means the schema matched but a timing or grade change still requires evidence. The JSON result always sets `consumer_qualified` to false.

Run the focused fixtures with `python3 -m unittest discover -s scripts/tests -p test_diag_compat.py -v`.
