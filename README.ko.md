# Velox

[English](README.md) / 한국어

Velox는 차량과 임베디드 Linux 기기를 위해 Rust로 만든 읽기 전용 엣지 관측성 런타임입니다. 차량 신호의 품질을 추적하고 자원 사용량을 제한합니다. 텔레메트리 데이터는 로컬에 저장해 실행이 중단된 뒤에도 복구할 수 있습니다.

차량이나 텔레메트리 서버 없이도 Linux에서 합성 차량 신호를 재생할 수 있습니다. [빠른 시작](#빠른-시작)에서 실행 방법을 확인하세요.

## Velox가 필요한 이유

유효한 속도 측정값 `0 m/s`는 차량이 멈춰 있음을 나타냅니다. 측정값이 만료되거나 허용 범위를 벗어났을 때도 0을 반환하면 정차와 측정 오류를 구분할 수 없습니다. Velox는 값을 사용할 수 없는 이유를 `quality`에 기록하고 값은 `null`로 표시합니다.

소프트웨어 정의 차량(SDV)이나 IoT 기기에서 데이터를 수집할 때는 처리 지연으로 측정값의 유효 시간이 지날 수 있습니다. `metrics.json`에서 수집 후 경과 시간의 분포를 확인하고 [신호 레지스트리](canonical_model/signals.yaml)의 유효 시간과 비교해 보세요.

## 빠른 시작

Linux x86-64에서 Rust 1.100.1, C 컴파일러, Bash, OpenSSL 3, Python 3.11 이상을 준비합니다. 저장소 루트에서 실행합니다. 스크립트가 출력 디렉터리를 만들므로 재실행할 때는 모든 명령에서 새 경로를 사용합니다.

```bash
cargo fetch --locked
scripts/run-local-replay.sh ./replay-output
python3 scripts/verify_replay_outputs.py --example ./replay-output
cat ./replay-output/sentinel.jsonl
```

[예제 입력](examples/replay.jsonl)의 네 프레임을 관측 프로세스 다섯 개가 같은 스냅샷에서 순서대로 읽습니다. 검증기는 JSONL 파일 네 개의 프레임 순서와 메트릭 집계를 대조합니다. 센티널과 COVESA 차량 신호 명세(VSS) 어댑터가 만료되거나 범위를 벗어난 값을 `null`로 표시하는지도 확인합니다.

| 프레임 | 입력 | `sentinel.jsonl`에서 확인할 결과 |
| --- | --- | --- |
| 1 | 속도 10 m/s | 수집 후 100 ms까지 유효합니다. |
| 2 | 조향각 0.25 rad | 첫 프레임과 같은 시간 기준을 적용합니다. |
| 3 | 속도 1,000 m/s | 범위를 벗어나 `INVALID`로 기록합니다. |
| 4 | 이미 만료된 속도 8 m/s | `STALE` 상태를 유지합니다. |

`sentinel.jsonl`에서 3번과 4번 프레임을 비교해 보세요. 두 프레임 모두 `value`와 `score`가 `null`이지만 `quality`는 각각 `INVALID`와 `STALE`입니다. 유효 시간은 로컬에서 신호를 수집한 시점부터 계산하므로, 처음 두 프레임도 읽는 시점에 따라 만료될 수 있습니다.

## 설계 원칙

| 원칙 | Velox의 동작 |
| --- | --- |
| 읽기 전용 관측 | 차량에 제어 명령을 보내지 않고 신호를 읽습니다. |
| 신호 품질 판정 | 신호별 단위, 허용 범위, 유효 시간을 레지스트리에 정의합니다. |
| 독립적인 읽기 | 각 관측자는 읽기 위치를 따로 관리합니다. 공유 메모리 링을 사용하면 처리가 늦은 관측자가 놓친 프레임 수를 확인할 수 있습니다. |
| 자원 사용 제한 | WebAssembly(Wasm) 호스트는 규칙별 연산량과 메모리 사용량, 실행 시간을 제한하고, 로컬 스풀은 저장 용량을 제한합니다. |
| 로컬 데이터 보존 | 실행이 중단되면 스풀에 남은 세그먼트를 복구할 수 있습니다. 전송에 성공했다는 이유만으로 세그먼트를 삭제하지 않습니다. |
| 전송 방식과 독립된 신호 정의 | 로컬 진단과 읽기 전용 VSS 어댑터가 같은 신호 정의를 사용합니다. [VSS 매핑](adapters/vss/canonical_to_vss.yaml)은 차량 속도를 m/s에서 km/h로 변환해 `Vehicle.Speed`로 제공합니다. |

## 아키텍처

[재생 프로세스](crates/runtime/velox-runtime/src/cli/sealed_replay.rs)는 입력을 검증한 뒤 Linux `memfd`에 프레임을 기록하고 내용을 변경할 수 없도록 봉인합니다. 각 관측자는 이 스냅샷을 차례로 읽습니다.

기본 재생은 네트워크로 데이터를 전송하지 않습니다. 여러 관측자가 동시에 신호를 읽는 방식은 [POSIX 공유 메모리 링](docs/architecture.ko.md#병행-실행)을 참고하세요.

### 선택적 전송 기능

- [메트릭 내보내기 모듈](docs/architecture.md#optional-transport-path)은 OpenTelemetry 프로토콜(OTLP)의 JSON 데이터를 HTTP로 전송합니다. 로컬 테스트에서는 수신 측이 일부 데이터만 거부하는 상황도 검증합니다.
- [네이티브 Zenoh-pico 빌드](docs/validation.md#native-zenoh-pico)에서는 별도의 배치 형식으로 TCP 루프백을 테스트합니다. 기본 빌드에는 네이티브 Zenoh 라이브러리가 필요하지 않습니다.

## 개발 현황

현재는 합성 데이터를 사용합니다. 실시간 CAN 디코딩, ECU 연동, 대상 기기에서의 성능 검증은 향후 과제입니다. Velox는 차량 제어, 안전 등급을 보장하는 실행 환경, 운영용 업데이트 설치 기능을 제공하지 않습니다. 실제 차량에 배포하려면 별도의 검증과 승인이 필요합니다.

## 한국어 문서 찾기

영문 문서를 기준으로 명령과 계약을 관리합니다. 한국어판은 실행 순서와 결과 해석을 중심으로 설명합니다. 긴 실험의 전체 옵션과 과거 측정표는 각 문서에서 영문 해당 절로 연결합니다.

### 시작과 구조

- [아키텍처와 데이터 흐름](docs/architecture.ko.md)
- [구현 과정에서 확인한 세 가지 질문](docs/engineering-notes.ko.md)
- [Velox 설계로 배우는 Rust](docs/velox-rust-patterns.ko.md)
- [패키지 배치와 책임](docs/package-layout.ko.md)
- [Velox 설계 기준](docs/design/README.ko.md)
- [신호 설계 기준](docs/design/signals.ko.md)
- [런타임 설계 기준](docs/design/runtime.ko.md)
- [관측성 설계 기준](docs/design/observability.ko.md)
- [전송 설계 기준](docs/design/delivery.ko.md)
- [플랫폼 설계 기준](docs/design/platform.ko.md)
- [아키텍처 결정 기록 관리](docs/decisions/README.ko.md)
- [0001 패키지를 책임에 따라 배치하고 Cargo 이름 유지](docs/decisions/0001-workspace-groups.ko.md)
- [NNNN 결정 제목](docs/decisions/template.ko.md)

### 신호와 데이터 계약

- [관측 데이터와 검증 자료의 계약](docs/contracts.ko.md)
- [네 바퀴의 선속도](docs/local-wheel-signal-catalog.ko.md)
- [측정 시각과 시계 오차](docs/clock-evidence.ko.md)
- [읽기 전용 구독의 유효 시간](docs/subscription-freshness.ko.md)
- [진단 JSONL 호환성](docs/diag-compatibility.ko.md)
- [SDV 관측 기능 프로필](docs/sdv-observation-profile.ko.md)
- [타입이 있는 관측값 계약](docs/typed-observation-contract.ko.md)
- [관측 인터페이스 정의 언어 검토](docs/observation-idl-review.ko.md)

### 프로세스와 전송

- [관측 프로세스의 수명 주기](docs/observer-lifecycle.ko.md)
- [POSIX 공유 메모리 권한과 복구](docs/posix-payload-permissions.ko.md)
- [Linux 프로세스 경계와 중단 후 복구](docs/software-boundaries.ko.md)
- [로컬 서비스 접근 정책](docs/local-service-access.ko.md)
- [로컬 전송 검사](docs/local-transport.ko.md)
- [외부 전송과 영수증 판정](docs/guarded-egress.ko.md)
- [로컬 스풀의 쓰기 한도](docs/local-spool-write-budgets.ko.md)
- [시간 검증과 트레이스 보존](docs/time-retention.ko.md)
- [보안 경계와 남은 제약](docs/security.ko.md)

### 실행과 검증

- [로컬 실행 환경 선택](docs/deployment.ko.md)
- [런타임 CI 결과 읽기](docs/ci-verification.ko.md)
- [검증과 벤치마크 해석](docs/validation.ko.md)
- [오프라인 재생 결과 검토](docs/runtime-acceptance-review.ko.md)
- [참고용 검증 CI](docs/evidence-ci.ko.md)
- [요구 사항과 검증 결과 추적](docs/requirement-traceability.ko.md)
- [로컬 검증 자료 묶음](docs/evidence-bundles.ko.md)
- [G1–G7 검토 기록](docs/offline-evidence-gates.ko.md)
- [오프라인 이미지의 서명 자료 검증](docs/image-evidence.ko.md)
- [업데이트와 롤백 호환성 사전 검사](docs/dry-run-compatibility.ko.md)
- [로컬 감사 기록 검증](docs/local-audit-segments.ko.md)
- [오프라인 읽기 전용 정책](docs/local-read-only-policy.ko.md)
- [출시 검토 역할](release/examples/approval-roles.ko.md)
- [외부 HIL 시험 자료 작성법](release/examples/hil-report-template.ko.md)

### 차량 구성

- [오프라인 차량 구성 카탈로그](docs/vehicle-blueprint.ko.md)
- [차량 구성도 만들기](docs/vehicle-blueprint-renderer.ko.md)
- [차량 구성 버전 비교](docs/vehicle-blueprint-diff.ko.md)
- [차량 구성 검증 자료와 CI](docs/vehicle-blueprint-evidence.ko.md)

### 프로젝트 관리

- [변경 이력](CHANGELOG.ko.md)
- [외부 의존성과 라이선스](THIRD_PARTY.ko.md)
