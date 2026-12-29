# Velox

[English](README.md) / 한국어

Rust로 차량과 엣지 기기를 위한 관측성 도구를 직접 만듭니다.

속도가 0이면 차량이 멈췄을 수 있습니다. 마지막 측정값이 만료됐거나 센서가 범위를 벗어난 값을 보냈을 때도 0을 돌려주면, 소비자는 정차와 측정 실패를 구분할 수 없습니다. Velox는 신호의 값과 품질을 함께 전달하고 처리 과정에서 생기는 지연과 손실을 기록합니다.

## 빠른 시작

Linux x86-64에서 Rust 1.100.1, C 컴파일러, Bash, OpenSSL 3, Python 3.11 이상을 준비합니다. 저장소 루트에서 실행합니다. 스크립트가 출력 디렉터리를 만들므로 재실행할 때는 모든 명령에서 새 경로를 사용합니다.

```bash
cargo fetch --locked
scripts/run-local-replay.sh ./replay-output
python3 scripts/verify_replay_outputs.py --example ./replay-output
cat ./replay-output/sentinel.jsonl
```

[예제 입력](examples/replay.jsonl)의 네 프레임을 관측 프로세스 다섯 개가 같은 스냅샷에서 순서대로 읽습니다. 검증기는 JSONL 파일 네 개의 프레임 순서와 메트릭 집계를 대조합니다.

| 프레임 | 입력 | 확인할 결과 |
| --- | --- | --- |
| 1 | 속도 10 m/s | 수집 후 100 ms까지 유효합니다. |
| 2 | 조향각 0.25 rad | 첫 프레임과 같은 시간 기준을 적용합니다. |
| 3 | 속도 1,000 m/s | 범위를 벗어나 `INVALID`로 기록합니다. |
| 4 | 이미 만료된 속도 8 m/s | `STALE` 상태를 유지합니다. |

실행이 늦어지면 처음 두 값도 만료될 수 있습니다. `sentinel.jsonl`에서 만료되거나 유효하지 않은 프레임의 값과 점수가 모두 `null`인지 확인합니다. `metrics.json`은 수집 후 경과 시간의 분포를 보여 줍니다. 기본 재생은 네트워크로 데이터를 전송하거나 차량을 제어하지 않습니다.

## 한국어 문서 찾기

영문 문서를 기준으로 명령과 계약을 관리합니다. 한국어판은 실행 순서와 결과 해석을 중심으로 설명합니다. 긴 실험의 전체 옵션과 과거 측정표는 각 문서에서 영문 해당 절로 연결합니다.

### 시작과 구조

- [아키텍처와 데이터 흐름](docs/architecture.ko.md)
- [구현 과정에서 확인한 세 가지 질문](docs/engineering-notes.ko.md)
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
