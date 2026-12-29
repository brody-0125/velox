# Velox 설계 기준

[English](README.md) / 한국어

[PR #72 병합 시점](https://github.com/brody-0125/velox/tree/da71a57da102f1a28f49189c5bc79f633795793a)의 합성 Linux 재생과 라이브러리 테스트를 리팩터링의 비교 기준으로 삼습니다. 파일은 [패키지 배치](../package-layout.ko.md)에서 찾고 실행 흐름은 [아키텍처](../architecture.ko.md)에서 확인합니다.

| 영역 | 변경 전에 확인할 질문 |
| --- | --- |
| [신호](signals.ko.md) | 만료된 값이 정상적인 0으로 보일 수 있습니까? |
| [런타임](runtime.ko.md) | 독자가 늦거나 규칙 실행에 실패하면 누가 영향을 받습니까? |
| [관측성](observability.ko.md) | 기록을 놓친 횟수와 재시도할 구간이 남습니까? |
| [전송](delivery.ko.md) | 응답이 사라지면 같은 배치를 다시 보낼 수 있습니까? |
| [플랫폼](platform.ko.md) | 시계, 통신망, 정책을 언제 신뢰할 수 있습니까? |

## 직접 의존 관계

| 패키지 | 일반 의존성 | 개발 전용 |
| --- | --- | --- |
| [canonical-validate](../../crates/signals/velox-canonical-validate/Cargo.toml) | — | — |
| [contracts](../../crates/signals/velox-contracts/Cargo.toml) | — | — |
| [vss-adapter](../../crates/signals/velox-vss-adapter/Cargo.toml) | canonical-validate, shm-ipc, os-adapters | — |
| [runtime](../../crates/runtime/velox-runtime/Cargo.toml) | canonical-validate, shm-ipc, os-adapters, wasm-host, metrics-ns, spool | contracts, ota-audit |
| [shm-ipc](../../crates/runtime/velox-shm-ipc/Cargo.toml) | metrics-ns | — |
| [wasm-host](../../crates/runtime/velox-wasm-host/Cargo.toml) | — | — |
| [metrics-ns](../../crates/observability/velox-metrics-ns/Cargo.toml) | — | — |
| [metrics-exporter](../../crates/observability/velox-metrics-exporter/Cargo.toml) | metrics-ns, os-adapters, bridge, contracts, spool | — |
| [bridge](../../crates/delivery/velox-bridge/Cargo.toml) | egress-guard, os-adapters, spool | — |
| [spool](../../crates/delivery/velox-spool/Cargo.toml) | — | — |
| [egress-guard](../../crates/delivery/velox-egress-guard/Cargo.toml) | contracts | — |
| [zenoh-sys](../../crates/delivery/velox-zenoh-sys/Cargo.toml) | bridge | — |
| [os-adapters](../../crates/platform/velox-os-adapters/Cargo.toml) | bearer-arbiter | — |
| [bearer-arbiter](../../crates/platform/velox-bearer-arbiter/Cargo.toml) | — | — |
| [ota-audit](../../crates/platform/velox-ota-audit/Cargo.toml) | — | — |

15개 패키지 사이에 일반 의존 관계 21개와 개발 전용 관계 2개가 있습니다. 표에서는 공통 접두사 `velox-`를 생략했습니다. 런타임은 VSS 실행 파일을 자식 프로세스로 호출합니다. 런타임과 exporter가 metrics-ns의 표본 선택 코드를 공유하면서 일반 의존 관계가 22개에서 21개로 줄었습니다. [ADR 0003](../decisions/0003-sampling.ko.md)에 변경 근거를 정리했습니다. Zenoh 구현체가 bridge의 인터페이스를 사용하므로 bridge만 빌드할 때는 네이티브 라이브러리가 필요하지 않습니다.

## 변경 전후 비교

잠금 파일에 지정된 의존성을 준비한 뒤 새 경로에 기준 버전을 엽니다.

```bash
git worktree add --detach ../velox-baseline da71a57da102f1a28f49189c5bc79f633795793a
for checkout in ../velox-baseline .; do
  (cd "$checkout" && cargo tree --locked --offline --workspace -e normal --prefix depth)
done
```

[기준 CI](https://github.com/brody-0125/velox/actions/runs/52469743131/job/162318250836)에서 통과한 30개 테스트 중 변경한 ID에 해당하는 테스트를 두 버전에서 실행합니다. 필터에 맞는 테스트가 실제로 실행됐는지 확인합니다. 상태, 개수, 순서를 비교하고 리비전, 기능, 플랫폼과 생략한 검사를 PR에 적습니다. 실행마다 바뀌는 시간과 nonce는 별도로 해석합니다. 보장을 바꿀 때는 [ADR 절차](../decisions/README.ko.md)를 따릅니다.
