# 변경 이력

[English](CHANGELOG.md) / 한국어

## 출시 전 변경 사항

기존 실행 환경을 옮길 때는 다음 순서를 따릅니다.

1. 실행 스크립트와 이미지 이름을 [빠른 시작](README.ko.md)과 [배포 안내](docs/deployment.ko.md)에 맞춥니다. 기존 볼륨의 데이터는 자동으로 이동하지 않습니다.
2. 파일 경로를 직접 사용하는 빌드와 테스트는 [패키지 배치](docs/package-layout.ko.md)를 확인합니다. Cargo 패키지 이름은 유지합니다. AOT와 Wasm 빌드에서는 각각 `build_replay_aot`와 `build_replay_wasm`을 확인합니다.
3. 보존 저널을 읽는 도구가 `clock-expired`를 처리할 수 있도록 먼저 업데이트합니다. 이후 새 상태를 쓰는 프로그램을 배포합니다.

설정 API는 `read_config_yaml`, `parse_config_yaml`을 사용합니다. Rust 필드 `Metadata.env_id`와 서명 대상의 직렬화 형식을 구분합니다. 과거 서명 자료를 새 명칭에 맞춰 다시 쓰면 원본 서명을 검증할 수 없습니다.

검증 결과는 `runtime_contract_coverage`의 `VELOX-EV` ID와 [요구 사항](docs/requirement-traceability.ko.md)의 `VELOX-REQ` ID로 대조합니다. 전체 변경 내역과 이전 이름은 영문 변경 이력에 있습니다.
