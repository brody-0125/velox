# IDL selection for offline observation providers

Prefer a small, versioned logical contract for observations and separate
catalog metadata. Protocol Buffers is the first candidate to validate for
generated interfaces. Avro is a candidate for schema-resolved data
records. Neither choice authorizes deploying an interface to a vehicle.

The [capability profile](sdv-observation-profile.md) describes semantics.
The [typed fixture contract](typed-observation-contract.md) provides values
and presence rules. An interface definition language (IDL) defines the
types of data exchanged across an interface. A provider manifest can
declare which observations it supports. These artifacts must not be
confused with a physical device mapping.

## Selection criteria

| Candidate | Compatibility and expression | Management and cost | Fit for this lab |
| --- | --- | --- | --- |
| Protobuf | Explicit presence, signed/unsigned integers, enums, unions and service definitions. Field numbers distinguish wire identity from source names. | Compact text, versioned compiler/plugins and independent language bindings; [Buf][buf] separates generated-source and wire/JSON checks. | First candidate for portable logical interfaces; validate Rust and other actual consumer runtimes before adoption. |
| Avro IDL / schema | Writer and reader schema resolution; named records, unions, defaults and aliases. Native long is signed. | Schema evolution is explicit; obtain the writer schema and test each reader combination. IDL compiles to data schema; protocol support depends on the ecosystem. | Candidate for archived or streamed data records where the writer schema is retained. |
| OMG IDL / DDS-XTypes | Rich types and data-centric compatibility profiles; DDS-XTypes assigns extensibility and representation rules separately from IDL syntax. | Choose a concrete DDS implementation, code generator and support profile; test assignability and representation per target. | Consider if the target already requires DDS. No DDS runtime test here. |
| Franca / CommonAPI | Logical interfaces/types, methods and broadcasts, separate deployment/binding; evolution depends on the selected generator and binding. | Additional compiler, generator and middleware version matrices; check optionality and interoperability rather than relying on a single tool's accepted syntax. | Consider where an existing CommonAPI interface needs adaptation. No compiler/runtime test here. |
| AUTOSAR ARXML | Model-based service/type definitions and a VSS representation/import relationship. | Requires version-aligned AUTOSAR tooling and explicit model compatibility review; more artifacts than a minimal lab interface needs. | Use at an authorized AUTOSAR integration boundary, not as the default lab schema. No import test here. |
| FlatBuffers | Tables support controlled evolution, with a separate schema conformity check. | Compact schema and generated code; enforce field-ID/order/default rules and test readers. | Consider when a measured access or allocation bottleneck justifies another format. No implementation benchmark here. |

The table is a qualitative assessment based on the linked specifications.
It does not claim measured build time, wire size, latency, or universal
language/tooling interoperability. A new runtime would add a dependency,
compiler and release-management burden.

## Separate catalog and interface revisions

Track a stable project semantic key, VSS release, path and reviewed aliases,
quantity, type and unit in the catalog. Track the independent interface
schema version and its stable field identity in the logical contract.
An abstract provider capability descriptor references these two revisions
and declares available or unsupported observations, with a provenance
reference and a validity policy. It does not contain physical identifiers
or operational addresses.

[COVESA governance][vss-governance] distinguishes deprecation from
breaking changes. A catalog rename may retain a stable semantic key if
a reviewed alias preserves the original meaning. A change in unit, type
or quantity under an unchanged path still needs review. The synthetic
catalog tests demonstrate this rule; they do not verify an actual
provider or the contents of a vehicle.

## Common compatibility experiment

The [experiment](../experiments/idl-compatibility/compare.py) compiles
independent old and new Protobuf definitions using grpcio-tools 1.73.1
and uses the Python Protobuf 6.31.1 dynamic message API to test the
compiled descriptors. The Avro side uses fastavro 1.11.1 and separately
versioned Avro schemas. The experiment does not run a service, use an
actual controller, or modify the existing transport.

Compare old-to-new, new-to-old terminal read, and new-to-old-to-new
decode/re-encode relay. The latter tests value survival, not merely whether
an old decoder accepts a record.

| Fixture | Protobuf Python 6.31.1 | Avro fastavro 1.11.1 |
| --- | --- | --- |
| Absent vs false | Distinct with explicit presence | Distinct using nullable Boolean |
| 0, 2^53+1, uint64 max | All native uint64 values survived | All survived as decimal strings; uint64 max rejected as native long |
| Old writer, new reader | New optional field absent | New field resolved to null |
| New writer, old terminal reader | Familiar fields retained | Familiar fields retained |
| Unknown enum | Numeric 77 preserved | Unknown symbol resolved to UNKNOWN; without default, reader rejected |
| New optional field through old binary relay | Retained | Lost |
| Unknown enum through old binary relay | Retained | Lost after the default substitution |
| New variant through old reader | No known alternative; original alternative survived binary relay | New union branch rejected |
| JSON relay | Counter became a decimal string; new binary field lost | Not tested |

The complete [result receipt](../experiments/idl-compatibility/result.json)
contains 11 Protobuf outcomes, 10 Avro outcomes and four catalog identity
outcomes. These are Python results, not a Rust, Java or C++ compatibility
test. For Avro, the decimal string carries a value convention that the
data contract must validate separately.

A terminal reader must treat an unfamiliar enum or union alternative as
unsupported, not as a valid false or zero. Relay preservation is stronger
than terminal compatibility. Python Protobuf binary preservation does not
prove all generated runtimes behave that way. Source inspection of
[prost 0.14.4 derive][prost-derive] and [field skipping][prost-skip] identifies
a potential loss of unknown fields in ordinary typed decode/re-encode.
That Rust runtime was not compiled or tested in this experiment. Its enum
getter behavior is likewise separate from preserving the raw numeric
value. Do not infer lossless forwarding from a successful parse or from
a schema compatibility tool.

## Recommendation and management gates

Adopt no new production IDL yet. Keep the VSS semantics and typed lab
fixtures as independent artifacts. Protobuf is the preferred first
candidate because it combines service/type definitions, explicit
presence, native unsigned counters and mature schema checks. Use Avro only
where a data ingestion or storage boundary benefits from its explicit
writer/reader schema model, not as a second required interface stack.

Before choosing a deployed representation:

1. Define required consumers, compilation targets, transport constraints
   and whether an intermediary must relay unfamiliar content losslessly.
2. Pin compiler, code generator, runtime and schema versions. Compare
   generated source compatibility independently of wire and JSON
   compatibility. Reserve removed Protobuf field numbers and names.
3. Enforce reviewed semantic identity/alias/unit changes in the catalog.
   Diff schemas separately from provider capability revisions.
4. Reproduce the common fixtures in the actual Rust reader, an independent
   JVM or C++ reader and any required relay. Include new union alternatives,
   unfamiliar enum values and exact counter boundaries.
5. If lossless relay is required, preserve the original opaque record
   independently of the typed terminal view or verify a lossless runtime.
   Do not add a second serialization stack before measuring the need.

Use `buf lint` and a generated-source-sensitive breaking-change policy
for a future Protobuf schema once that tool is introduced. Require the
actual runtime tests too: schema checks cannot establish relay behavior
or semantic units. CI should fail for an unintended structural or
semantic incompatibility. No new Buf or runtime dependency is added by
this review.

## Reproduce the experiment

Run from the repository root with an isolated Python environment:

```sh
python3 -m venv /tmp/velox-idl-review
/tmp/velox-idl-review/bin/python -m pip install -r experiments/idl-compatibility/requirements.txt
/tmp/velox-idl-review/bin/python experiments/idl-compatibility/compare.py
/tmp/velox-idl-review/bin/python experiments/idl-compatibility/verify.py
```

The comparison prints the observed outcomes and tool versions. The
verification command matches the semantic results against the receipt
without requiring the same Python patch version. The optional experiment
dependencies are excluded from the default workspace build and tests.
There is no runtime networking and no executable vehicle mapping.

## References

- [Protobuf language guide][protobuf], [field presence][presence], [enum behavior][enums] and [ProtoJSON][protojson].
- [Apache Avro 1.12 specification][avro] and [IDL language][avro-idl].
- [OMG IDL 4.2][omg] and [DDS-XTypes 1.3][dds].
- [Franca][franca], [CommonAPI C++][commonapi].
- [AUTOSAR Automotive API R25-11][autosar] and [VSS Representation R26-11][representation].
- [FlatBuffers schema evolution][flatbuffers], [Buf breaking rules][buf], [COVESA VSS governance][vss-governance].

[protobuf]: https://protobuf.dev/programming-guides/proto3/
[presence]: https://protobuf.dev/programming-guides/field_presence/
[enums]: https://protobuf.dev/programming-guides/enum/
[protojson]: https://protobuf.dev/programming-guides/json/
[avro]: https://avro.apache.org/docs/1.12.0/specification/
[avro-idl]: https://avro.apache.org/docs/1.12.0/idl-language/
[omg]: https://www.omg.org/spec/IDL/4.2/About-IDL
[dds]: https://www.omg.org/spec/DDS-XTypes/1.3
[franca]: https://github.com/franca/franca
[commonapi]: https://github.com/COVESA/capicxx-core-tools
[autosar]: https://www.autosar.org/fileadmin/standards/R25-11/AP/AUTOSAR_AP_EXP_AutomotiveAPI.pdf
[representation]: https://www.autosar.org/fileadmin/standards/R26-11/AP/AUTOSAR_AP_TR_VSSRepresentation.pdf
[flatbuffers]: https://flatbuffers.dev/evolution/
[buf]: https://buf.build/docs/breaking/rules/
[vss-governance]: https://covesa.github.io/vehicle_signal_specification/governance/
[prost-derive]: https://github.com/tokio-rs/prost/blob/v0.14.4/prost-derive/src/lib.rs#L158-L182
[prost-skip]: https://github.com/tokio-rs/prost/blob/v0.14.4/prost/src/encoding.rs#L152-L183
