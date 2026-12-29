# 시간 검증과 트레이스 보존

[English](time-retention.md) / 한국어

Linux 예제에서는 전송 직전까지 chrony의 선택 서버와 기여 서버를 확인합니다. NTS 인증 외에도 표본의 나이와 오차를 검사합니다.

| 항목 | 허용 상한 |
| --- | --- |
| 표본과 기준 시각의 나이 | 300초 |
| 조회 시간 | 100 ms |
| 완료한 측정의 유효 기간 | 250 ms |
| 총 오차 | 50 ms |
| 시계 간 경과 시간 차이 | 2 ms |

전송 전에 시각 근거가 만료되면 `clock-expired` 상태로 배치를 남깁니다. 다음 세 시험은 수신자와 확인 방법이 다릅니다.

1. Rust exporter는 상호 TLS에서 `commit-v1` 영수증을 확인합니다. 수신 측 백업과 송신 저널을 독립적으로 대조합니다.
2. OpenTelemetry Collector를 중단하고 다시 시작한 뒤 복구한 스팬을 입력 전체와 비교합니다. HTTP 200 횟수만으로 유실 여부를 판단할 수 없습니다.
3. Jaeger에서는 만료와 재시작 전후에 두 트레이스 집합을 조회합니다.

장시간 시험은 실제 경과 시간과 합성 이벤트에 부여한 시각을 구분해 보고합니다. 영문 절차에서 각 시험의 격리 조건과 실행 시간을 확인합니다.

## 영문 세부 절차와 자료

- [영수증 검증](time-retention.md#verify-a-commit-receipt)
- [장애 시험](time-retention.md#run-the-linux-fault-tests)
- [Collector 복구](time-retention.md#restart-a-real-collector-during-an-outage)
