# 런타임 설계 기준

[English](runtime.md) / 한국어

[설계 기준](README.ko.md) / [패키지 배치](../package-layout.ko.md)

CLI는 최대 16 MiB의 입력 전체를 검사합니다. 파싱한 레코드나 Wasmtime이 사용하는 메모리는 이 한도에 포함되지 않습니다.

```mermaid
flowchart TD
    A[Validated input] --> B{Invocation}
    B -->|sealed| C[Seal memfd]
    C --> D[Launch one reader]
    D --> E{Child succeeded?}
    E -->|No| F[Stop replay]
    E -->|Yes| G{Readers left?}
    G -->|Yes| D
    G -->|No| H[Complete]
    B -->|rt_collector| I[Publish to named ring]
    I --> J[Independent reader cursors]
```

봉인한 스냅샷에서는 느린 자식 프로세스가 다음 독자를 지연시킵니다. 자식이 실패하면 감독 프로세스가 멈추며 앞서 만든 파일은 남을 수 있습니다. 이름이 있는 SPMR 링은 오래된 프레임을 덮어씁니다. 프로세스 내부 SPSC 링은 가득 차면 새 입력을 거절합니다.

Wasm 호스트의 기본 한도는 연료 1,000,000단위, 메모리 32페이지, 실행 제한 시간 25 ms입니다. 실제 완료 시각은 스케줄링에 따라 달라집니다. 규칙 격리와 [프로세스 실패](../observer-lifecycle.ko.md)를 구분합니다.

[유한 입력 공급자](../signal-providers.ko.md)는 두 발행기의 전체 검증 시점과 측정 근거의 전달 범위를 정의합니다.

## 불변 조건과 회귀 테스트

| ID | 보장할 동작 | 테스트 |
| --- | --- | --- |
| RUN-01 | 수정할 수 있거나 불완전하거나 내부 정보가 맞지 않는 스냅샷을 거부합니다. | [`rejects_mutable_partial_truncated_and_inconsistent_snapshots`](../../crates/runtime/velox-shm-ipc/src/sealed.rs) |
| RUN-02 | SPMR에서 한 독자가 프레임을 놓쳐도 다른 독자의 읽기 위치를 바꾸지 않습니다. | [`independent_consumers_and_overrun`](../../crates/runtime/velox-shm-ipc/src/spmr_ring.rs) |
| RUN-03 | 덮어쓰는 도중 서로 다른 버전의 데이터가 섞이면 읽기 성공으로 처리하지 않습니다. | [`concurrent_overwrite_never_torn`](../../crates/runtime/velox-shm-ipc/src/spmr_ring.rs) |
| RUN-04 | 다시 불러오기에 실패하면 활성 인스턴스를 유지합니다. | [`normal_pooled_and_failed_reload_preserves_instance`](../../crates/runtime/velox-wasm-host/src/pooled_host.rs) |
| RUN-05 | 실행 오류로 규칙을 격리하면 점수를 제공하지 않고 다른 소비자는 계속 실행합니다. | [`trap_quarantine_never_emits_score_and_other_consumer_continues`](../../crates/runtime/velox-runtime/tests/offline_runtime.rs) |
| RUN-06 | 필수 링을 열지 못하면 준비 완료를 보고하지 않습니다. | [`missing_required_ring_fails_without_reporting_ready`](../../crates/runtime/velox-runtime/tests/lifecycle_cli.rs) |

## 유한 측정 재생

[ADR 0002](../decisions/0002-measurement.ko.md)의 [호스트 재생](../measurement-replay.ko.md)은 기본 재생과 별도로 실행합니다.

- RUN-07 · [측정 불가 입력](../../crates/runtime/velox-runtime/tests/measurement_replay.rs)은 순번을 소비하고 복구할 때까지 값을 숨깁니다.
- RUN-08 · [E17과 E18](../../tests/embedded/test_measurement_replay.py)은 같은 출처의 무수신 채널도 재시작 시 무효화하고 중복으로 TTL을 연장하지 않는지 확인합니다.
