# SDV observation capability profile

English / [한국어](sdv-observation-profile.ko.md)

Velox defines its own minimum observation profile for the offline replay.
The profile identifies useful data families and records which observations
the existing runtime implements. It does not prescribe mandatory equipment
for a production vehicle or certify any safety function.

The [machine-readable profile](../canonical_model/observation-profile.v1.json)
is independent of the [numeric registry](../canonical_model/signals.yaml).
It adds no runtime IDs, vehicle bindings, network interfaces, or producer
behavior.

## Reference models

| Reference | Role in this profile |
| --- | --- |
| [COVESA VSS 4.2][vss] | Shared semantic vocabulary, units and declared data types; not proof of availability |
| [Eclipse Velocitas and KUKSA][val] | Separation of underlying semantic model, providers and consumer-facing data abstraction |
| [Eclipse uProtocol][uprotocol] | Separate communication layer; not the signal vocabulary |
| [AUTOSAR Automotive API R25-11][autosar] | A separate standardized data model and interface abstraction |
| [Autoware architecture][autoware] | Distinguishes reported state from requested behavior; this profile does not include request interfaces |

Keep the VSS release pinned independently of the Velox profile and registry.
A standard-defined data entry can be absent from a particular implementation.
Do not infer availability from a released catalog or from a synthetic test.

## Coverage

The current profile contains 18 entries across six observation domains.

| Domain | Current local numeric examples | Standard-derived candidates | Platform candidates |
| --- | ---: | ---: | ---: |
| Trip and motion | 6 | 1 | 0 |
| Energy | 2 | 2 | 0 |
| Maintenance | 0 | 2 | 0 |
| Environment | 0 | 1 | 0 |
| Platform health | 0 | 0 | 2 |
| Observation quality | 0 | 0 | 2 |
| Total | 8 | 6 | 4 |

All eight existing entries refer to the v1 signal registry. Six new entries
are semantic candidates drawn from the pinned VSS sources. Examples include
lifetime distance, maintenance interval, ambient air temperature and energy
level. Traction battery charge refers to net capacity, not necessarily the
displayed value. The fuel-level candidate applies only where the corresponding
propulsion technology is available. A negative remaining service interval
can represent overdue maintenance. The profile does not invent operating
ranges or update rates.

The remaining four candidates describe platform operation and observation
quality, not vehicle signals. They remain unimplemented in this profile.
Three additional domains (occupant details, precise location and identity,
and safety-related data) require separate policy and evidence review.
No individual items or runtime mappings are declared for those domains.

## Interpret an entry

- `key`, `domain`, `value_type`, and `unit` describe the proposed observation.
  The `source` records the originating definition. For VSS entries
  `float32` denotes the standard's `float`; units are retained from VSS.
- `applicability` is a Velox design classification: `common` is a
  cross-platform capability goal, `conditional` requires an appropriate
  provider, and `platform` describes the collector rather than the vehicle.
  The classification does not guarantee provider support.
- `implementation` and `verification` distinguish existing numeric replay
  behavior from candidates with no runtime implementation or verification.
- `vehicle_availability` remains `unknown` for vehicle observations,
  including the already implemented synthetic examples. A platform
  candidate has `not_applicable` vehicle availability.

The numeric registry remains at version 1.1 and its VSS projection remains
at two mappings. Candidate entries do not occupy IDs in that registry.
This document makes no claim that the existing numeric transport supports
typed Boolean, enum, or exact wide-integer values.

## Validate the profile

Run the dependency-free static validator and tests from the repository root:

```sh
python3 scripts/validate_observation_profile.py
python3 -m unittest discover -s scripts/tests -p 'test_observation_profile.py' -v
```

The default validation checks the profile format, evidence states, unique
keys and domain coverage. To check the inventory against actual repository
definitions, supply equivalent JSON documents using
`--registry-json` and `--projection-json`. For example, the canonical
validator's normalized JSON artifact can be used as the registry input.
The optional checks compare version, names, types, units and projection
count. They do not validate live collection or communication behavior.
Ordinary workspace CI performs the cross-check on both committed YAML
inputs, independent of the profile. The canonical validator produces
normalized registry JSON; the fixture normalization example parses the
read-only projection YAML into JSON. To reproduce the same check locally,
use a fresh output directory:

```sh
work=$(mktemp -d)
cargo run --locked --offline -p velox-canonical-validate --bin canonical_validate -- \
  canonical_model/signals.yaml "$work/registry"
cargo run --locked --offline -p velox-canonical-validate --example normalize_fixture_yaml -- \
  adapters/vss/canonical_to_vss.yaml > "$work/projection.json"
python3 scripts/check_observation_profile_artifacts.py \
  --registry-json "$work/registry/canonical-model.json" \
  --projection-json "$work/projection.json"
```

The checker requires the committed inventory to pass. It also checks
that temporary synthetic changes to the declared registry version, unit,
or projection count are rejected. Those controls do not alter the committed
fixtures or establish any runtime or vehicle capability.

## Extend the profile

Add source evidence and classify applicability before implementing a
candidate. Add the runtime ID and change verification status only after
the relevant implementation and offline regression tests exist.
Change this profile's format version if its interpretation changes.
Update the inventory when the registry version changes; preserve existing
numeric identifiers and bindings unless an explicit migration is planned.
Keep the future typed observation format separate.

[vss]: https://github.com/COVESA/vehicle_signal_specification/tree/v4.2/spec
[val]: https://eclipse.dev/velocitas/docs/concepts/development_model/val/
[uprotocol]: https://github.com/eclipse-uprotocol/up-spec
[autosar]: https://www.autosar.org/fileadmin/standards/R25-11/AP/AUTOSAR_AP_EXP_AutomotiveAPI.pdf
[autoware]: https://github.com/autowarefoundation/autoware-documentation/tree/main/docs/design/autoware-architecture-v1/components/vehicle
