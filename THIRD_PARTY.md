# Third-party dependencies

The Rust dependency graph is defined by Cargo.lock. The following notices cover the major direct components; they do not replace the license inventory for a distributed build.

| Component | Version | Declared license |
|---|---|---|
| Wasmtime | 51.0.2 | Apache-2.0 WITH LLVM-exception |
| ed25519-dalek | 2.2.0 | BSD-3-Clause |
| Zstd Rust bindings | 0.13.6 | BSD-3-Clause |
| Serde and serde_json | 1.0.230 / 1.0.157 | MIT OR Apache-2.0 |
| serde_yaml | 0.9.34+deprecated | MIT OR Apache-2.0 |
| sha2 | 0.10.9 | MIT OR Apache-2.0 |
| reqwest | 0.12.28 | MIT OR Apache-2.0 |
| Tokio | 1.55.0 | MIT |
| Eclipse Zenoh-pico | 1.10.2 | EPL-2.0 OR Apache-2.0 |
| COVESA VSS | 4.2 | Referenced catalog definitions only; not vendored |

Rust dependency metadata can be obtained with `cargo metadata --locked --offline --format-version 1`. The [lock inventory script](scripts/cargo-lock-inventory.py) exports package names, versions and checksums. It does not establish binary composition or license compliance.

Zenoh-pico source is fetched by the native build script from the pinned upstream commit. It is not copied into this repository. See its [license](https://github.com/eclipse-zenoh/zenoh-pico/blob/1.10.2/LICENSE) and [notice](https://github.com/eclipse-zenoh/zenoh-pico/blob/1.10.2/NOTICE.md) before redistributing linked binaries.

The canonical model, replay samples, dictionary training inputs and fixture signing key are synthetic. No project-wide license has been selected for this private laboratory. Review all dependency and container image obligations before distributing a resulting binary.
