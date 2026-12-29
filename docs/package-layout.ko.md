# 패키지 배치와 책임

[English](package-layout.md) / 한국어

`crates/` 하위 디렉터리는 책임별로 패키지를 묶습니다. 각 행의 패키지 이름을 누르면 영문 문서의 소스 파일과 테스트 위치를 확인할 수 있습니다. 의존 관계는 [설계 기준](design/README.ko.md)에 정리했습니다.

| 영역 | 패키지 | 책임 |
| --- | --- | --- |
| signals | [velox-canonical-validate](package-layout.md#velox-canonical-validate) | 신호 정의 검사, 기준 모델 생성, 수집 후 품질 판정 |
| signals | [velox-contracts](package-layout.md#velox-contracts) | 이벤트와 산출물 계약 검사 |
| signals | [velox-vss-adapter](package-layout.md#velox-vss-adapter) | VSS 경로와 단위 변환 |
| runtime | [velox-runtime](package-layout.md#velox-runtime) | 입력 검사와 관측 프로세스 실행 |
| runtime | [velox-shm-ipc](package-layout.md#velox-shm-ipc) | 스냅샷, 링과 읽기 위치 관리 |
| runtime | [velox-wasm-host](package-layout.md#velox-wasm-host) | Wasm 규칙 실행과 격리 |
| observability | [velox-metrics-ns](package-layout.md#velox-metrics-ns) | 히스토그램, 트레이스 링과 표본 선택 |
| observability | [velox-metrics-exporter](package-layout.md#velox-metrics-exporter) | 구간 집계, 전송 처리와 HTTP 응답 판정 |
| delivery | [velox-bridge](package-layout.md#velox-bridge) | 이벤트 분류와 배치 전송 |
| delivery | [velox-spool](package-layout.md#velox-spool) | 로컬 저장, 쓰기 한도와 전송 저널 |
| delivery | [velox-egress-guard](package-layout.md#velox-egress-guard) | 이벤트 형식과 전송 자격 검사 |
| delivery | [velox-zenoh-sys](package-layout.md#velox-zenoh-sys) | 네이티브 Zenoh 연결 |
| platform | [velox-os-adapters](package-layout.md#velox-os-adapters) | 운영체제 시계와 통신 상태 수집 |
| platform | [velox-bearer-arbiter](package-layout.md#velox-bearer-arbiter) | 통신망 선택과 사용량 한도 |
| platform | [velox-ota-audit](package-layout.md#velox-ota-audit) | 오프라인 정책과 호환성 검토 |

런타임의 `catalog.rs`는 입력 정규화와 공통 품질 규칙 적용을, `observation.rs`는 Wasm 점수 계산을 담당합니다. `cli.rs`에서 입력을 준비한 뒤 [관측 루프](../crates/runtime/velox-runtime/src/cli/observer.rs)가 연결, 손실 집계, 진단 출력과 스풀 기록을 처리합니다. 격리 기록은 `observer/sentinel.rs`에서, 표본 선택과 집계는 `observer/metrics.rs`에서 확인합니다.

신호를 추가할 때는 레지스트리, 런타임의 품질 판정, VSS 매핑 순서로 살펴봅니다. 업로드 문제는 HTTP 응답을 해석하는 exporter와 영속 상태를 관리하는 spool을 함께 확인합니다.

HTTP 전용 스레드와 메트릭은 [writer.rs](../crates/observability/velox-metrics-exporter/src/http_sink/writer.rs)에서 관리합니다.

[유한 입력 공급자](signal-providers.ko.md)의 JSONL 해석은 `provider.rs`, 일괄 검증은 `ingest.rs`, 채널 바인딩은 `measurement.rs`에서 확인합니다.

```bash
cargo test --locked --offline -p velox-spool
cargo tree --locked --offline -e normal -i velox-spool --workspace
cargo tree --locked --offline -p velox-runtime -e normal
```

[측정 재생 계약](measurement-replay.ko.md)과 [소스 위치](package-layout.md#measurement-replay-source-map)에서
입력 해석, 세션 관리, 구독과 상태 출력의 책임을 확인할 수 있습니다.
