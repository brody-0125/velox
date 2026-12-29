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

전송 전에 시각 근거가 만료되면 `clock-expired` 상태로 배치를 남깁니다. 다음 네 시험은 수신자와 확인 방법이 다릅니다.

1. Rust exporter는 상호 TLS에서 `commit-v1` 영수증을 확인합니다. 수신 측 백업과 송신 저널을 독립적으로 대조합니다.
2. OpenTelemetry Collector를 중단하고 다시 시작한 뒤 복구한 스팬을 입력 전체와 비교합니다. HTTP 200 횟수만으로 유실 여부를 판단할 수 없습니다.
3. Jaeger에서는 만료와 재시작 전후에 두 트레이스 집합을 조회합니다.
4. Collector 큐를 60초간 중단하고 새 볼륨에 복구합니다. Jaeger의 180초 TTL을 기준으로 이벤트 발생 시각과 복구 시각에 따른 조회 결과를 구분하고 재시작 후에도 확인합니다.

## 시각 장애와 보존 이력 검증

`--pause-sources`는 전송에 사용한 측정값에 기여한 서버가 두 대 이상인지 확인합니다. `--recover-sources wait`와 `--recover-sources restart`로 장기 중단 후 자연 복구와 클라이언트 재시작을 각각 시험합니다. `--delay-ms 5 request`는 시간 요청에만 지연을 주며, `reply`를 지정하면 응답만 지연됩니다. 전송 전 검증 중 시각 근거가 만료되면 UTC를 제외한 로컬 기록을 남깁니다. 저장 이후 만료된 경우 기존 배치를 자동으로 재전송하지 않습니다.

시험 종료 후 `scripts/verify_retention_history.py`에 실행 당시의 초 단위 기간과 정책을 지정합니다. `--capture`로 얻은 해시를 별도 보관한 뒤 `--sha256`으로 백업, 영수증, 송신 저널 전체를 다시 대조합니다. [실행 예시](time-retention.md#verify-the-complete-history-offline)와 [Collector 복구 후 조회](time-retention.md#query-traces-after-a-delayed-queue-restore)를 참고하세요.

장시간 시험은 실제 경과 시간과 합성 이벤트에 부여한 시각을 구분해 보고합니다. 영문 절차에서 각 시험의 격리 조건과 실행 시간을 확인합니다.

## 영문 세부 절차와 자료

- [영수증 검증](time-retention.md#verify-a-commit-receipt)
- [장애 시험](time-retention.md#run-the-linux-fault-tests)
- [Collector 복구](time-retention.md#restart-a-real-collector-during-an-outage)
