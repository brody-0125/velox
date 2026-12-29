# 외부 의존성과 라이선스

[English](THIRD_PARTY.md) / 한국어

Rust 의존성의 정확한 버전은 [Cargo.lock](Cargo.lock)에서 확인합니다. 아래 표는 주요 구성 요소가 명시한 라이선스를 보여 줍니다.

| 구성 요소 | 버전 | 명시한 라이선스 |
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

네이티브 빌드는 지정된 커밋에서 Zenoh-pico 소스를 가져옵니다. 연결한 바이너리를 배포하기 전에 영문 문서의 라이선스와 고지 파일을 확인합니다. 의존성을 갱신할 때는 [검증 결과](docs/evidence-ci.ko.md)에서 잠금 파일과 권고 데이터베이스 버전을 함께 확인합니다.

프로젝트 전체에 적용할 라이선스는 아직 정하지 않았습니다. 배포 전에는 실제 바이너리와 컨테이너 이미지에 포함한 모든 구성 요소를 별도로 검토해야 합니다.
