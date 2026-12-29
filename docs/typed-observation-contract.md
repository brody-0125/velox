# Offline typed observation contract

English / [한국어](typed-observation-contract.ko.md)

The typed fixture contract demonstrates value and presence semantics that
numeric v1 replay cannot represent losslessly. It uses independent
synthetic keys and a versioned schema. It is not a runtime transport,
device interface, or decision to adopt JSON as an IDL.

Use the [fixture schema](../contracts/typed-observation.v2.json)
and [sample records](../examples/typed-observations.v2.jsonl) to reproduce
the contract. No numeric registry ID or v1 frame layout changes.

## Record model

Each JSON Lines record contains exactly four fields:

| Field | Meaning |
| --- | --- |
| `schema_version` | Contract format version, currently `2.0` |
| `key` | Stable synthetic semantic key declared in the fixture schema |
| `state` | Present, missing, invalid, stale or unsupported |
| `value` | A schema-typed value when present, otherwise JSON null |

The key resolves a value type and unit from the schema. Example keys model
source availability, a categorical quality, an exact counter, a signed
quantity and a finite measurement. They do not correspond to physical
signals. The schema and record validator reject undeclared keys.

The state describes whether a consumer may treat the record as an eligible
measurement. `present` requires a valid value, including false or zero when
appropriate. `missing` indicates that no value was supplied. `invalid`
indicates an unusable value. `stale` indicates a value that is no longer
fresh; the record carries no eligible value. `unsupported` indicates a
capability or representation the producer cannot provide. All four
non-present states require null rather than a placeholder.

The fixture validator accepts the explicit state; it does not measure
time, infer freshness or authenticate a producer.

## Value types

| Type | JSON representation | Validation |
| --- | --- | --- |
| `bool` | Boolean | Only true or false; no numeric or string coercion |
| `enum` | String | Exact declared token; unfamiliar token rejects as present |
| `uint64` | Decimal string | 0 through 18446744073709551615 |
| `int64` | Decimal string | -9223372036854775808 through 9223372036854775807 |
| `float64` | Number | Finite; an integer token must fit the interoperable safe integer range; optional inclusive declared range |

Integer strings are canonical: no leading zeros, exponent, whitespace,
plus sign or negative zero. This avoids a binary64 round-trip error for
integers larger than 2^53 - 1. The JSON number interoperability boundary is
discussed in [RFC 8259, section 6][rfc8259]; decimal strings are a deliberate
fixture contract convention, not a general JSON requirement.

An unfamiliar enum cannot become a known default. A producer that cannot
represent the value may emit an explicit unsupported record. The strict
fixture validator does not preserve unfamiliar fields or enum tokens.
Forwarding an opaque newer record without loss is a different compatibility
requirement for the future IDL decision.

## Run and verify

From the repository root:

```sh
python3 scripts/validate_typed_observation.py
python3 -m unittest discover -s scripts/tests -p 'test_typed_observation.py' -v
```

The first command checks the 11 synthetic records before encoding and
decoding each one again. The second checks presence, type/range,
precision boundaries, unfamiliar categories, input errors and version
separation. To validate a different synthetic fixture, pass
`--input path.jsonl`; to specify a separate matching fixture schema,
pass `--schema path.json`.

No comparison against a live source, multiprocess transport, Rust decoder,
spool, VSS projection or external interface is part of this verification.
A v1 record is not accepted as a v2 record. The existing v1 parser,
registry and diagnostics remain unchanged.

## Migration boundary

The v2 fixture is a semantic baseline for comparison, not a replacement
format for production communication. Before implementing a new transport,
choose and test an IDL with independent schema versions and stable keys,
presence, unknown fields and lossless integer handling. Compare terminal
decode against forwarding through an older decoder separately.
See the [IDL selection review](observation-idl-review.md) for the comparative
experiment and selection gates.
Any runtime implementation must independently demonstrate old and new
reader compatibility across the actual consumer paths.

[rfc8259]: https://www.rfc-editor.org/rfc/rfc8259#section-6
