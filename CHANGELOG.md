# Changelog

The format is based on [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- Canonical signal validation, deterministic artifact generation and finite offline replay.
- Bounded SPSC/SPMR shared-memory transport, distinct local consumers and Wasm observation rules.
- Guarded telemetry transport, Zstd dictionary training, local spool and OpenTelemetry support.
- Native Zenoh-pico loopback FFI, VSS read-only projection and offline release-evidence verification.
- Reproducible local tests, benchmarks, deployment examples and offline evidence packaging.

### Security

- Reject unsafe envelope fields, untrusted-clock remote sessions, unauthorized native paths, replayed audit evidence and mismatched signed artifacts.
- Keep synthetic fixture keys, local observation and regulatory or safety qualification outside production trust and control boundaries.
