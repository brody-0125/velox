# 전송 설계 기준

[English](delivery.md) / 한국어

[설계 기준](README.ko.md) / [패키지 배치](../package-layout.ko.md)

guard가 주제와 본문을 검사한 뒤 bridge가 일반 이벤트를 묶고 긴급 이벤트를 따로 처리합니다. HTTP 응답은 metrics-exporter가 해석하고 spool이 상태를 영속화합니다.

```mermaid
flowchart TD
    A[Complete batch] --> B{Staging succeeds?}
    B -->|No| C[No send]
    B -->|Yes| D[delivery-unknown]
    D -->|Clock expires before send| E[clock-expired]
    D -->|Response missing or ambiguous| F[Keep unknown record]
    D -->|Valid receipt and atomic replacement| G[http-accepted]
```

전송에 앞서 배치를 `delivery-unknown`으로 기록합니다. 전송 전에 시계 근거가 만료되면 `clock-expired`로 남깁니다. 유효한 영수증을 확인하고 기록을 원자적으로 교체해야 `http-accepted`가 됩니다. 일반 HTTP 수락만으로 하위 저장소의 영속성을 판단할 수 없습니다. [영수증 정책](../guarded-egress.ko.md)과 [쓰기 한도](../local-spool-write-budgets.ko.md)를 함께 확인합니다.

## 저장 한도 검사

[HTTP 전송 전 저장](../../crates/delivery/velox-spool/src/delivery.rs)은 모든 등급에서 중복 ID를 검사합니다. 디렉터리 잠금을 유지한 상태로 [한 번 순회](../../crates/delivery/velox-spool/src/write_budget.rs)해 같은 등급의 저널 개수와 크기를 합산합니다. 쓰기 예산이 켜져 있으면 같은 순회에서 저널과 일반 세그먼트, 교체 중인 임시 파일을 함께 집계합니다. 이미 저장된 파일을 교체할 때도 새 파일 크기를 예산에 포함합니다.

집계 결과는 잠금을 해제하면 폐기합니다. 재시작이나 다른 작성자의 변경이 다음 검사에 반영되며, 순회 비용은 여전히 파일 수에 비례합니다. [회귀 테스트](../../crates/delivery/velox-spool/tests/delivery.rs)에서 한도 경계, 미완료 파일, 링크, 권한 변경을 확인합니다.

## 불변 조건과 회귀 테스트

| ID | 보장할 동작 | 테스트 |
| --- | --- | --- |
| DEL-01 | 나중에 시계를 신뢰해도 원래 관측 시각을 신뢰하지 못하면 전송하지 않습니다. | [`remote_approval_requires_the_observations_own_time_trust`](../../crates/delivery/velox-egress-guard/tests/remote_policy.rs) |
| DEL-02 | 입력을 거부하면 대기 배치를 보내거나 진행 상태를 바꾸지 않습니다. | [`denied_event_cannot_flush_or_advance_the_pending_batch`](../../crates/delivery/velox-bridge/tests/egress_boundary.rs) |
| DEL-03 | 긴급 이벤트를 즉시 보내도 일반 배치를 유지합니다. | [`critical_immediate_does_not_drop_normal_batch`](../../crates/delivery/velox-bridge/src/lib.rs) |
| DEL-04 | 영수증이 모호하면 배치를 보존하고 자동 재시도를 차단합니다. | [`lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send`](../../crates/delivery/velox-spool/tests/delivery.rs) |
| DEL-05 | 전송 전 만료된 데이터는 보관하며 재시작 후에도 자동으로 보내지 않습니다. | [`expired_before_send_preserves_payload_and_blocks_replay_across_restart`](../../crates/delivery/velox-spool/tests/delivery.rs) |
| DEL-06 | 쓰기에 실패해도 해당 구간이 끝날 때까지 시도한 바이트 수를 예산에 포함합니다. | [`window_resets_without_refunding_failed_attempts`](../../crates/delivery/velox-spool/src/write_budget.rs) |
| DEL-07 | 네이티브 구현이 없는 빌드는 네이티브 전송에 성공했다고 보고하지 않습니다. | [`no_native_means_no_success`](../../crates/delivery/velox-zenoh-sys/src/lib.rs) |
| DEL-08 | 커밋 영수증은 준비한 배치 전체와 일치해야 합니다. | [`commit_profile_requires_one_canonical_receipt_bound_to_the_staged_batch`](../../crates/observability/velox-metrics-exporter/src/http_sink/tests/preflight.rs) |
