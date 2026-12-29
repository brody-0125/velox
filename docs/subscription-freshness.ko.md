# 읽기 전용 구독의 유효 시간

[English](subscription-freshness.md) / 한국어

출처와 신호 조합마다 `Subscription`을 만듭니다. 단위, 범위, 양수인 TTL과 복구에 필요한 연속 정상 표본 수를 지정합니다. `observe`에 세대, 순번, 측정 시각과 오차를 전달합니다. 오차를 모르면 `None`으로 둡니다.

호출자가 주기적으로, 그리고 값을 읽기 직전에 `advance`를 호출합니다. 그래야 입력이 끊겨도 만료를 감지합니다.

| 상태 | 반환 조건 |
| --- | --- |
| NoData | 아직 판정할 관측값이 없습니다. |
| Unavailable | 프레임 또는 시계 검사에 실패했거나 만료됐습니다. |
| Recovering | 연속 정상 표본이 부족합니다. |
| Fresh | 측정 후 경과 시간의 상한이 TTL 이내이고 복구 조건을 충족해 값을 제공합니다. |

`recovery_samples=3`이면 새 정상 표본 세 개가 연속으로 필요합니다. 이미 처리한 순번을 반복해서 보내도 복구 횟수가 늘지 않습니다.

```sh
cargo test --locked --offline -p velox-runtime --test subscription
```
