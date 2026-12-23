"""Check observed outcomes, not wall-clock or tool provenance."""
import json
from pathlib import Path
from compare import protobuf_result, avro_result, catalog_result

expected = json.loads(Path(__file__).with_name("result.json").read_text(encoding="utf-8"))
actual = {"protobuf_results": protobuf_result(), "avro_results": avro_result(),
          "catalog_results": catalog_result()}
for name, outcome in actual.items():
    if outcome != expected[name]:
        raise SystemExit(f"{name}: outcome differs from recorded fixture result")
    print(f"{name}: {len(outcome)} outcomes match")
