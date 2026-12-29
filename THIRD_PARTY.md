# Third-party dependencies

English / [한국어](THIRD_PARTY.ko.md)

The Rust dependency graph is defined by Cargo.lock. The following notices cover the major direct components; they do not replace the license inventory for a distributed build.

| Component | Version | Declared license |
|---|---|---|
| Wasmtime | 51.0.2 | Apache-2.0 WITH LLVM-exception |
| ed25519-dalek | 3.0.0 | BSD-3-Clause |
| Zstd Rust bindings | 0.13.6 | BSD-3-Clause |
| Serde and serde_json | 1.0.230 / 1.0.157 | MIT OR Apache-2.0 |
| serde-saphyr (deserialize) | 3.2.0 | MIT OR Apache-2.0 |
| sha2 | 0.10.9 | MIT OR Apache-2.0 |
| reqwest | 0.12.28 | MIT OR Apache-2.0 |
| Tokio | 1.55.0 | MIT |
| Eclipse Zenoh-pico | 1.10.2 | EPL-2.0 OR Apache-2.0 |
| COVESA VSS | 4.2 | Referenced catalog definitions only; not vendored |

Rust dependency metadata can be obtained with `cargo metadata --locked --offline --format-version 1`. The [lock inventory script](scripts/cargo-lock-inventory.py) exports package names, versions and checksums. It does not establish binary composition or license compliance.

The lockfile selects curve25519-dalek 5.1.0 through ed25519-dalek 3.0.0 for [RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620.html). The YAML reader uses serde-saphyr with only deserialization enabled, removing the unmaintained unsafe-libyaml dependency identified by [RUSTSEC-2024-0449](https://rustsec.org/advisories/RUSTSEC-2024-0449.html). Recheck the locked graph through [Evidence CI](docs/evidence-ci.md) when updating either dependency.

Zenoh-pico source is fetched by the native build script from the pinned upstream commit. It is not copied into this repository. See its [license](https://github.com/eclipse-zenoh/zenoh-pico/blob/1.10.2/LICENSE) and [notice](https://github.com/eclipse-zenoh/zenoh-pico/blob/1.10.2/NOTICE.md) before redistributing linked binaries.

The canonical model, replay samples, dictionary training inputs and fixture signing key are synthetic. No project-wide license has been selected for this private project. Review all dependency and container image obligations before distributing a resulting binary.
