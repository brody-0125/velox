# 신호 설계 기준

[English](signals.md) / 한국어

[설계 기준](README.ko.md) / [패키지 배치](../package-layout.ko.md)

레지스트리는 ID, 단위와 허용 범위를 정의합니다. 런타임이 입력을 검사하고 독자가 읽는 시점에 유효 시간을 확인합니다. VSS 어댑터는 공유 메모리와 부팅 기준 시계를 사용해 값을 단방향으로 변환합니다. 전송 이벤트 검사는 별도 계약을 따릅니다.

두 독자는 [공통 판정 코드](../../crates/signals/velox-canonical-validate/src/quality.rs)를 사용합니다. 런타임은 전체 신호의 한도를 읽고 VSS는 매핑에 필요한 한도만 읽습니다. 각 독자는 자신의 읽기 시각을 전달합니다. 시계가 역행하면 오류를 반환하고 범위 위반과 만료가 겹치면 범위 위반을 우선합니다. 단위 변환 후 표현할 수 없는 값은 VSS에서 다시 거부합니다. [ADR 0004](../decisions/0004-ingestion-quality.ko.md)에 판단 근거를 기록했습니다.

속도 신호 101의 범위는 0–100 m/s입니다. 처음에 유효했던 0 m/s는 수집 후 정확히 100 ms까지 정상 값입니다. 이후에는 `STALE`로 표시합니다. 범위를 벗어난 값은 `INVALID`로 유지합니다. 두 경우 모두 내부 저장값이 0이어도 독자에게는 `null`을 제공합니다.

[채널 바인딩](../signal-providers.ko.md)은 앞뒤·좌우 위치를 검사하고 GNSS 지면 속도와 차량 차속의 혼용을 거부합니다.

## 불변 조건과 회귀 테스트

| ID | 보장할 동작 | 테스트 |
| --- | --- | --- |
| SIG-01 | 신호 이름이 중복되거나 범위의 하한이 상한보다 크거나 같으면 레지스트리를 거부합니다. 두 오류가 겹치면 각각 한 번씩 보고합니다. | [`rejects_duplicate_name_alone`](../../crates/signals/velox-canonical-validate/src/lib.rs), [`rejects_equal_or_reversed_range`](../../crates/signals/velox-canonical-validate/src/lib.rs), [`rejects_duplicate_and_invalid_range`](../../crates/signals/velox-canonical-validate/src/lib.rs) |
| SIG-02 | 입력 행의 형식이 잘못되면 앞의 정상 행도 게시하지 않습니다. | [`replay_rejects_null_and_missing_without_publishing_the_valid_prefix`](../../crates/runtime/velox-runtime/tests/wheel_speed_replay.rs) |
| SIG-03 | 허용 범위의 양 끝과 유효 시간의 경계를 포함합니다. | [`replay_age_and_range_limits_are_inclusive`](../../crates/runtime/velox-runtime/tests/wheel_speed_replay.rs) |
| SIG-04 | 만료되거나 유효하지 않거나 미래 시각인 프레임을 정상 값으로 변환하지 않습니다. | [`stale_invalid_and_future_never_project_as_ok`](../../crates/signals/velox-vss-adapter/src/lib.rs) |
| SIG-05 | 시각을 신뢰하지 못하는 이벤트에 UTC 시각을 노출하지 않습니다. | [`valid_untrusted_time_has_no_utc`](../../crates/signals/velox-contracts/src/lib.rs) |
