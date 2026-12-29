# 외부 전송과 영수증 판정

[English](guarded-egress.md) / 한국어

이벤트가 로컬 대기열에 들어간 뒤에도 원격 수신과 저장 여부는 각각 확인해야 합니다.

| ID | 검사와 실패 시 동작 |
| --- | --- |
| EG-01 | 주제와 본문을 먼저 검사합니다. 거부한 입력이 기존 배치를 보내거나 감사 로그에 원문을 남기지 않게 합니다. |
| EG-02 | 주제, 우선순위와 등록된 역할이 다르면 서비스 조회 전에 거부합니다. |
| EG-03 | 압축한 배치의 모든 관측 시각을 확인합니다. Zenoh는 현재 세션의 신뢰 상태도 확인합니다. |
| EG-04 | 압축한 요청이 원본 배치와 다르면 HTTP 전송 전에 중단합니다. |
| EG-05 | 부분 거부나 불분명한 응답이 오면 배치를 보존하고 자동 재전송을 막습니다. |
| EG-06 | 커밋 모드에서는 전체 요청에 대응하는 영수증을 요구합니다. 일반 응답만 오면 원래 저널을 유지합니다. |

키는 `telemetry` 또는 `audit`로 시작하며 최대 256바이트입니다. 본문은 최대 256 KiB입니다. [전송 상태 전이](design/delivery.ko.md)와 실제 저장 결과를 함께 확인합니다.

```sh
cargo test --locked --offline -p velox-contracts -p velox-egress-guard -p velox-bridge -p velox-metrics-exporter -p velox-zenoh-sys
```

## 영문 세부 절차와 자료

- [경계별 세부 조건](guarded-egress.md#decisions-at-each-boundary)
