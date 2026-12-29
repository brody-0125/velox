# 관측 프로세스의 수명 주기

[English](observer-lifecycle.md) / 한국어

`sentinel`, `spool`, `metrics`, `diag`는 상태 변경을 표준 오류에 JSON으로 기록합니다. 표준 출력에는 관측 결과를 씁니다.

| 상태 | 의미 |
| --- | --- |
| STARTING | 설정을 검사하고 입력을 엽니다. |
| READY | 이름이 있는 링에서는 슬롯을 임대하고 봉인된 입력에서는 전용 읽기 위치를 준비했습니다. 첫 프레임은 아직 없을 수 있습니다. |
| DEGRADED | 선택적 점수 계산 규칙을 격리했습니다. 유효한 로컬 관측은 계속할 수 있습니다. |
| FAILED | 시작이나 관측에 실패해 오류로 종료합니다. |

시작할 때 이름이 있는 공유 메모리가 아직 없으면 100, 200, 400 ms 간격에 최대 10%의 변동을 두고 세 번까지 재시도합니다. 권한, 레이아웃, 중복 임대 오류는 즉시 실패합니다. CLI는 프로세스를 자동으로 재시작하거나 새 세대에 다시 연결하지 않습니다.

`cargo test --locked --offline -p velox-runtime --test lifecycle_cli`로 시작 실패를 확인합니다. 데이터의 유효성은 [구독 상태](subscription-freshness.ko.md)에서 확인합니다.
