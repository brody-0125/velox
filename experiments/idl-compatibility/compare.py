"""Reproduce binary evolution on neutral synthetic records. No vehicle access."""
import io
import json
import platform
import tempfile
from pathlib import Path
from importlib.metadata import version

from fastavro import schemaless_reader, schemaless_writer
from fastavro.read import SchemaResolutionError
from google.protobuf import descriptor_pb2 as dp, descriptor_pool, message_factory, json_format
from grpc_tools import protoc


def proto_class(new, name="Observation"):
    """Compile independent old/new .proto sources, then use descriptor pools."""
    root = Path(__file__).resolve().parent / "schemas" / ("new" if new else "old")
    with tempfile.TemporaryDirectory() as tmp:
        output = Path(tmp) / "fixture.pb"
        if protoc.main(["protoc", f"-I{root}", f"--descriptor_set_out={output}",
                        str(root / "observation.proto")]) != 0:
            raise RuntimeError("fixture IDL compilation failed")
        descriptor_set = dp.FileDescriptorSet.FromString(output.read_bytes())
    pool = descriptor_pool.DescriptorPool()
    for descriptor in descriptor_set.file:
        pool.Add(descriptor)
    return message_factory.GetMessageClass(pool.FindMessageTypeByName("fixture." + name))


def protobuf_result():
    old, new = proto_class(False), proto_class(True)
    missing = old.FromString(old().SerializeToString())
    explicit = old.FromString(old(available=False).SerializeToString())
    values = [0, 2**53 + 1, 2**64 - 1]
    counters = [old.FromString(old(count=n).SerializeToString()).count == n for n in values]
    written = new(available=False, count=values[-1], quality=77, note="future")
    direct = old.FromString(written.SerializeToString())
    relay = new.FromString(direct.SerializeToString())
    old_to_new = new.FromString(old(available=False).SerializeToString())
    old_variant, new_variant = proto_class(False, "Variant"), proto_class(True, "Variant")
    old_view = old_variant.FromString(new_variant(future_label="future").SerializeToString())
    restored_variant = new_variant.FromString(old_view.SerializeToString())
    packed_json = json_format.MessageToDict(direct)
    json_relay = new.FromString(json_format.ParseDict(packed_json, old()).SerializeToString())
    return {
        "missing_vs_false": not missing.HasField("available") and explicit.HasField("available") and not explicit.available,
        "uint64_roundtrip": counters,
        "old_to_new": old_to_new.HasField("available") and not old_to_new.HasField("note"),
        "unknown_enum_old_numeric": direct.quality,
        "old_terminal_known_fields": direct.available is False and direct.count == values[-1],
        "new_field_survives_binary_relay": relay.HasField("note") and relay.note == "future",
        "unknown_enum_survives_binary_relay": relay.quality == 77,
        "json_count_is_decimal_string": packed_json.get("count") == str(values[-1]),
        "new_field_survives_json_relay": json_relay.HasField("note"),
        "new_variant_old_no_known_alternative": old_view.WhichOneof("observed") is None,
        "new_variant_survives_binary_relay": restored_variant.WhichOneof("observed") == "future_label"
    }


def avro_schema(new, enum_default=True):
    root = Path(__file__).resolve().parent / "schemas" / ("new" if new else "old")
    schema = json.loads((root / "observation.avsc").read_text(encoding="utf-8"))
    if not enum_default:
        quality = next(field for field in schema["fields"] if field["name"] == "quality")
        quality["type"].pop("default", None)
    return schema


def write_avro(schema, data):
    out = io.BytesIO()
    schemaless_writer(out, schema, data)
    return out.getvalue()


def read_avro(writer, reader, raw):
    return schemaless_reader(io.BytesIO(raw), writer, reader)


def avro_result():
    old, new = avro_schema(False), avro_schema(True)
    missing = read_avro(old, old, write_avro(old, {"quality": "UNKNOWN"}))
    explicit = read_avro(old, old, write_avro(old, {"available": False, "quality": "NOMINAL"}))
    values = [0, 2**53 + 1, 2**64 - 1]
    counts = [read_avro(old, old, write_avro(old, {"count": str(n), "quality": "NOMINAL"}))["count"] == str(n) for n in values]
    written = {"available": False, "count": str(values[-1]), "quality": "FUTURE", "note": "future"}
    raw = write_avro(new, written)
    direct = read_avro(new, old, raw)
    relay = read_avro(old, new, write_avro(old, direct))
    old_to_new = read_avro(old, new, write_avro(old, explicit))
    unknown_rejected = False
    try:
        read_avro(new, avro_schema(False, enum_default=False), raw)
    except SchemaResolutionError:
        unknown_rejected = True
    new_union_rejected = False
    try:
        read_avro(["null", "boolean", "string"], ["null", "boolean"], write_avro(["null", "boolean", "string"], "future"))
    except SchemaResolutionError:
        new_union_rejected = True
    unsigned_as_long_rejected = False
    try:
        write_avro("long", values[-1])
    except (OverflowError, ValueError):
        unsigned_as_long_rejected = True
    return {
        "missing_vs_false": missing["available"] is None and explicit["available"] is False,
        "uint64_decimal_string_roundtrip": counts,
        "native_long_uint64_max_rejected": unsigned_as_long_rejected,
        "old_to_new": old_to_new["available"] is False and old_to_new["note"] is None,
        "unknown_enum_old_default": direct["quality"],
        "unknown_enum_without_default_rejected": unknown_rejected,
        "old_terminal_known_fields": direct["available"] is False and direct["count"] == str(values[-1]),
        "new_field_survives_binary_relay": relay["note"] == "future",
        "unknown_enum_survives_binary_relay": relay["quality"] == "FUTURE",
        "new_union_branch_old_rejected": new_union_rejected
    }


def catalog_compatibility(old, new):
    """Design rule for neutral catalog identity, not a vehicle mapping."""
    if any(old[field] != new[field] for field in ("key", "quantity", "type", "unit")):
        return "review"
    if old["path"] != new["path"] and old["path"] not in new.get("reviewed_aliases", []):
        return "review"
    return "compatible"


def catalog_result():
    old = {"key": "fixture_temperature", "quantity": "ambient_temperature",
           "type": "float64", "unit": "degC", "path": "Example.Temperature"}
    rename = dict(old, path="Example.AirTemperature",
                  reviewed_aliases=["Example.Temperature"])
    unit_change = dict(old, unit="K")
    meaning_change = dict(old, quantity="surface_temperature")
    return {
        "reviewed_rename": catalog_compatibility(old, rename),
        "unreviewed_rename": catalog_compatibility(old, dict(rename, reviewed_aliases=[])),
        "same_path_unit_change": catalog_compatibility(old, unit_change),
        "same_path_quantity_change": catalog_compatibility(old, meaning_change)
    }


def main():
    print(json.dumps({"python": platform.python_version(), "protobuf": version("protobuf"),
                      "fastavro": version("fastavro"), "grpcio-tools": version("grpcio-tools"), "protobuf_results": protobuf_result(),
                      "avro_results": avro_result(), "catalog_results": catalog_result()}, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
