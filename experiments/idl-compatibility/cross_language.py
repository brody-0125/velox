"""Compare generated Protobuf readers using only neutral, offline fixtures."""
import argparse
import hashlib
import json
import os
import platform
import subprocess
import sys
import tempfile
from importlib.metadata import version
from pathlib import Path

from compare import proto_class

ROOT = Path(__file__).resolve().parent
LANGUAGES = ("python", "rust", "java")
COUNTS = (0, 2**53 + 1, 2**64 - 1)


def run(command, **kwargs):
    kwargs.setdefault("stderr", subprocess.PIPE)
    try:
        return subprocess.run([str(x) for x in command], check=True, text=True,
                              stdout=subprocess.PIPE, **kwargs).stdout
    except subprocess.CalledProcessError as error:
        print(error.stdout or "", file=sys.stderr)
        print(error.stderr or "", file=sys.stderr)
        raise


def invoke(command):
    return json.loads(run(command))


def python_write(output):
    output.mkdir()
    old, new = proto_class(False), proto_class(True)
    fixtures = {"old": old(available=False), "missing": old(),
                "new": new(available=False, count=COUNTS[-1], quality=77, note="future"),
                "variant": proto_class(True, "Variant")(future_label="future")}
    fixtures.update({f"counter{i}": old(count=n) for i, n in enumerate(COUNTS)})
    for key, value in fixtures.items():
        (output / (key + ".pb")).write_bytes(value.SerializeToString())


def python_read(source, relay):
    relay.mkdir()
    old, new = proto_class(False), proto_class(True)

    def read(cls, name):
        return cls.FromString((source / (name + ".pb")).read_bytes())

    direct = read(old, "new")
    variant = read(proto_class(False, "Variant"), "variant")
    missing, explicit, newer = read(old, "missing"), read(old, "old"), read(new, "old")
    for filename, value in (("new.pb", direct), ("variant.pb", variant)):
        (relay / filename).write_bytes(value.SerializeToString())
    return {
        "missing_vs_false": not missing.HasField("available") and explicit.HasField("available") and not explicit.available,
        "uint64_roundtrip": all((value := read(old, f"counter{i}")).HasField("count") and value.count == n
                                for i, n in enumerate(COUNTS)),
        "old_to_new": newer.HasField("available") and not newer.available and not newer.HasField("note"),
        "unknown_enum_old_numeric": direct.quality,
        "old_terminal_known_fields": direct.HasField("available") and not direct.available and direct.HasField("count") and direct.count == COUNTS[-1],
        "new_variant_old_no_known_alternative": variant.WhichOneof("observed") is None,
    }


def python_inspect(source):
    newer = proto_class(True).FromString((source / "new.pb").read_bytes())
    variant = proto_class(True, "Variant").FromString((source / "variant.pb").read_bytes())
    return {
        "new_field_survives_binary_relay": newer.HasField("note") and newer.note == "future",
        "unknown_enum_survives_binary_relay": newer.HasField("quality") and newer.quality == 77,
        "new_variant_survives_binary_relay": variant.WhichOneof("observed") == "future_label" and variant.future_label == "future",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--protoc", type=Path, required=True)
    parser.add_argument("--protobuf-java", type=Path, required=True)
    parser.add_argument("--ecj", type=Path, required=True)
    parser.add_argument("--verify", action="store_true", help="compare outcomes with the recorded receipt")
    args = parser.parse_args()
    protoc, jar, ecj = (p.resolve(strict=True) for p in (args.protoc, args.protobuf_java, args.ecj))
    def digest(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    expected_tools = {
        jar: "d60dfe7c68a0d38a248cca96924f289dc7e1966a887ee7cae397701af08575ae",
        ecj: "01f5a92ac19bb2b3bf85e295a68f2c73c264369109158b566ce9b490af982948",
        protoc: "caaf8517e57c57d34a7d6f0544172d9051abf58556aa35c70d3fb0d824b8cfbb",
    }
    for path, expected in expected_tools.items():
        if digest(path) != expected:
            raise SystemExit(f"tool checksum differs: {path}")
    compiler_version = run([protoc, "--version"]).strip()
    if compiler_version != "libprotoc 31.1":
        raise SystemExit(f"expected libprotoc 31.1, got {compiler_version}")
    if version("protobuf") != "6.31.1" or version("grpcio-tools") != "1.73.1":
        raise SystemExit("install the pinned Python experiment requirements")
    rust_version = run(["rustc", "--version"]).strip()
    java_version = run(["java", "-version"], stderr=subprocess.STDOUT).strip().splitlines()[0]
    if not rust_version.startswith("rustc 1.100.1 ") or not java_version.startswith('openjdk version "21.'):
        raise SystemExit("expected Rust 1.100.1 and OpenJDK 21")
    with tempfile.TemporaryDirectory(prefix="idl-readers-") as tmp:
        work = Path(tmp)
        rust_target = work / "rust-target"
        run(["cargo", "build", "--locked", "--offline", "--manifest-path", ROOT / "rust-reader/Cargo.toml",
             "--target-dir", rust_target], env=dict(os.environ, PROTOC=str(protoc)))
        rust = rust_target / "debug/idl-fixture-reader"
        classpaths = {}
        for schema, reader in (("old", "OldReader"), ("new", "NewReader")):
            source = ROOT / "schemas" / schema
            generated, classes = work / f"{schema}-generated", work / f"{schema}-classes"
            generated.mkdir()
            classes.mkdir()
            run([protoc, f"-I{source}", f"--java_out={generated}", source / "observation.proto"])
            run(["java", "-jar", ecj, "-21", "-cp", jar, "-d", classes,
                 *sorted(generated.rglob("*.java")), ROOT / "java-reader" / (reader + ".java")])
            classpaths[schema] = ["java", "-cp", os.pathsep.join((str(classes), str(jar))), reader]
        sources = {lang: work / f"{lang}-source" for lang in LANGUAGES}
        python_write(sources["python"])
        run([rust, "write", work, sources["rust"]])
        run([*classpaths["old"], "write", work, sources["java"]])
        run([*classpaths["new"], "write", sources["java"]])
        terminal, relays = {}, {}
        for writer, source in sources.items():
            terminal[writer], relays[writer] = {}, {}
            for reader in LANGUAGES:
                out = work / f"relay-{writer}-{reader}"
                if reader == "python":
                    terminal[writer][reader] = python_read(source, out)
                elif reader == "rust":
                    terminal[writer][reader] = invoke([rust, "read", source, out])
                else:
                    terminal[writer][reader] = invoke([*classpaths["old"], "read", source, out])
                    terminal[writer][reader].update(invoke([*classpaths["new"], "read", source]))
                relays[writer][reader] = {
                    "python": python_inspect(out),
                    "rust": invoke([rust, "inspect", out, work / "unused"]),
                    "java": invoke([*classpaths["new"], "inspect", out]),
                }

        receipt = {
            "versions": {
                "python": platform.python_version(),
                "python_protobuf": version("protobuf"),
                "grpcio-tools": version("grpcio-tools"),
                "rustc": rust_version,
                "cargo": run(["cargo", "--version"]).strip(),
                "java": java_version,
                "protoc": compiler_version,
                "prost": "0.14.4",
                "protobuf-java": "4.31.1", "ecj": "3.39.0",
                "protobuf_java_sha256": digest(jar), "ecj_sha256": digest(ecj),
                "protoc_sha256": digest(protoc),
            },
            "schemas": {f"{schema}/observation.proto": digest(ROOT / "schemas" / schema / "observation.proto")
                        for schema in ("old", "new")},
            "terminal": terminal,
            "relays": relays,
        }
        if args.verify:
            recorded = json.loads((ROOT / "cross-language-result.json").read_text(encoding="utf-8"))
            for key in ("schemas", "terminal", "relays"):
                if receipt[key] != recorded[key]:
                    raise SystemExit(f"{key}: outcome differs from recorded fixture result")
        print(json.dumps(receipt, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
