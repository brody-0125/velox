# 오프라인 읽기 전용 정책

[English](local-read-only-policy.md) / 한국어

`velox_ota_audit::local_policy`는 감사 화면 표시 방식인 `summary`와 `detailed`를 서명된 메타데이터로 저장합니다. 이 라이브러리는 표시 방식을 직접 적용하거나 소프트웨어를 설치하지 않습니다.

1. 소유자가 관리하는 디렉터리에서 수신 대상을 정해 한 번 초기화합니다. 이후에는 `Store::open`을 사용합니다.
2. `local_policy::signed_bytes`가 만든 바이트에 서명합니다. 신뢰할 수 있는 현재 시각의 오차 구간 전체가 시작 시각 이상, 종료 시각 미만이어야 합니다.
3. 기존 리비전과 같거나 작은 값은 거부합니다. 교체 중인 이전 키는 기존 기록을 읽을 때만 사용합니다.
4. `DurabilityUnknown`이 발생하면 저장소를 다시 열어 실제 리비전을 확인한 뒤 재시도 여부를 정합니다.

```sh
cargo test --locked -p velox-ota-audit local_policy::
```
