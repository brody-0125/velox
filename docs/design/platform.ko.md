# 플랫폼 설계 기준

[English](platform.md) / 한국어

[설계 기준](README.ko.md) / [패키지 배치](../package-layout.ko.md)

os-adapters는 시각과 통신 상태를 측정합니다. bearer-arbiter는 통신망 검증 상태와 전환 조건, 사용량 한도를 평가합니다. 신호 세기만으로 전송을 허용하면 검증되지 않은 망을 사용할 수 있습니다.

ota-audit은 서명한 [로컬 정책](../local-read-only-policy.ko.md)을 검증하고 [업데이트와 롤백](../dry-run-compatibility.ko.md)의 호환성을 각각 확인합니다. 실제 설치와 차량 제어는 범위에서 제외합니다.

## 불변 조건과 회귀 테스트

| ID | 보장할 동작 | 테스트 |
| --- | --- | --- |
| PLT-01 | 측정 시각을 모르면 수집 후 경과 시간으로 대체하지 않습니다. | [`capture_age_is_not_ingest_age_and_unknown_stays_unknown`](../../crates/platform/velox-os-adapters/src/clock.rs) |
| PLT-02 | 시계 기준이 다르거나 시각이 미래이거나 계산이 넘치면 경과 시간을 반환하지 않습니다. | [`age_rejects_other_domains_future_events_and_overflow`](../../crates/platform/velox-os-adapters/src/clock.rs) |
| PLT-03 | 신호가 강해도 검증하지 않은 Wi-Fi로 전송하지 않습니다. | [`unverified_wifi_cannot_forward`](../../crates/platform/velox-bearer-arbiter/src/lib.rs) |
| PLT-04 | 신뢰할 수 있는 과금 주기 변경을 확인하면 사용량 상한에 따른 제한을 풀고 셀룰러 대기 시간을 다시 잽니다. 기본 설정에서 접속 조건이 유지되면 9,999 ms에는 `Offline`, 10,000 ms에는 `CellularActive`입니다. | [`hard_cap_latched_until_trusted_cycle`](../../crates/platform/velox-bearer-arbiter/src/lib.rs), [`cellular_dwell_includes_the_exact_threshold`](../../crates/platform/velox-bearer-arbiter/src/lib.rs) |
| PLT-05 | 정책 저장소를 다시 열어도 같거나 더 오래된 리비전을 거부합니다. | [`revision_survives_reopen_and_cannot_be_replayed_or_rolled_back`](../../crates/platform/velox-ota-audit/src/local_policy/tests.rs) |
| PLT-06 | 업데이트와 롤백 중 한쪽이라도 호환되지 않으면 검사를 통과할 수 없습니다. | [`rejects_incompatible_target_and_rollback_independently`](../../crates/platform/velox-ota-audit/src/compatibility_report/tests.rs) |
