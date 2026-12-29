# 네 바퀴의 선속도

[English](local-wheel-signal-catalog.md) / 한국어

레지스트리 1.1은 왼쪽 앞바퀴의 기존 ID를 유지하고 나머지 세 위치를 추가합니다.

| ID | 위치 | 이름 |
| --- | --- | --- |
| 105 | 왼쪽 앞 | `wheel_speed_fl_mps` |
| 106 | 오른쪽 앞 | `wheel_speed_fr_mps` |
| 107 | 왼쪽 뒤 | `wheel_speed_rl_mps` |
| 108 | 오른쪽 뒤 | `wheel_speed_rr_mps` |

네 값은 모두 선속도입니다. 재생 예제는 0–100 m/s 양 끝을 포함하고 수집 후 100 ms까지 허용합니다. 각속도 변환, CAN 해석과 VSS 매핑은 제공하지 않습니다. 이 범위와 시간은 실제 차량의 안전 기준으로 사용할 수 없습니다.

```sh
cargo test --locked -p velox-runtime --test wheel_speed_replay
cargo test --locked -p velox-vss-adapter
```
