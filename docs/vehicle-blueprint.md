# Offline vehicle blueprint catalog

English / [한국어](vehicle-blueprint.ko.md)

A blueprint describes a synthetic vehicle configuration and its logical
observation capabilities. It references the existing semantic profile rather
than extending the numeric registry. It is not an OEM wiring description,
a diagnostic protocol, or an executable device configuration.

## Data model

The [JSON Schema](../blueprints/blueprint.v1.schema.json) defines the structural
format. The standard-library validator additionally checks reference integrity,
profile revisions, uniqueness, applicability, and evidence consistency.

| Section | Purpose |
| --- | --- |
| Schema version, profile ID, revision | Stable identity and independent format and profile revisions |
| Scope | Synthetic classification, optional make/model/year range/market/configuration labels, declared catalog coverage |
| Catalog | Exact observation profile, numeric registry, and VSS revisions |
| Evidence | Source type, reference, version, scope and declared evidence status |
| Components and networks | Abstract observation roles and logical connectivity categories |
| Relationships | References between logical components and networks |
| Capabilities | Semantic key, component, declared availability, and independent evidence state |

Unknown applicability is represented by null. Unknown capability is not
unsupported or absent. The scope's coverage value describes the declared
inventory, not coverage of a physical vehicle. A supported declaration refers
only to the synthetic profile. The schema does not authenticate a source.
A public reference cannot establish observation or verification, and every
non-unknown evidence state must match a referenced record. No physical
addresses, raw frames, command fields or operational vehicle bindings belong
in this catalog.

## Validate

From the repository root:

```sh
python3 scripts/validate_blueprint.py blueprints/examples/reference-v1.json blueprints/examples/reference-v2.json
python3 -m unittest discover -s scripts/tests -p 'test_blueprint.py' -v
```

The examples model a neutral environment observation source and an optional
maintenance observation capability. They are synthetic revisions, not actual
model years. The tool exits nonzero on invalid structure or cross-reference
errors. It checks the current committed capability profile by default; use
`--profile` for a corresponding versioned profile. The original numeric
registry, VSS projection, typed fixture and runtime are unchanged.

## Design references

- [AUTOSAR System Template, R22-11](https://www.autosar.org/fileadmin/standards/R22-11/CP/AUTOSAR_TPS_SystemTemplate.pdf): separates topology and mappings.
- [COVESA VSS extensions](https://covesa.github.io/vehicle_signal_specification/extensions/): separates common meaning and adaptations.
- [Eclipse Velocitas vehicle abstraction](https://eclipse.dev/velocitas/docs/concepts/development_model/val/): separates capability from device integration.
- [W3C PROV-DM](https://www.w3.org/TR/prov-dm/): separates source and derivation claims.

These references motivate the model boundaries, not claims of compliance.
