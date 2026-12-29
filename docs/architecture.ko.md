# 아키텍처와 데이터 흐름

[English](architecture.md) / 한국어

## 기본 재생

감독 프로세스가 입력 전체를 검사하고 스냅샷을 만든 뒤 변경할 수 없도록 봉인합니다. `collector.json`에서 수집 결과를 확인합니다. 감독 프로세스는 관측자 다섯 개를 차례로 실행합니다. 각 관측자는 자기 읽기 위치를 관리합니다.

| 출력 | 확인할 내용 |
| --- | --- |
| `sentinel.jsonl` | 프레임 품질과 규칙 점수 |
| `spool.jsonl` | 로컬에 기록한 관측값 |
| `metrics.json` | 경과 시간 분포와 표본 선택 횟수 |
| `diag.jsonl` | 진단 레코드 |
| `vss.jsonl` | VSS 경로로 변환한 값과 상태 |

## 병행 실행

독립 실행한 `rt_collector`는 이름이 있는 POSIX 공유 메모리에 프레임을 씁니다. 여러 독자가 동시에 읽을 수 있으므로 늦은 독자는 덮어쓴 프레임을 놓칠 수 있습니다. 이 경로에서는 [세대와 손실 계수](posix-payload-permissions.ko.md)를 확인합니다.

기본 재생은 로컬에서 끝납니다. 원격 전송을 연동할 때는 [전송 정책](guarded-egress.ko.md)과 [영수증 처리](design/delivery.ko.md)를 따로 검토합니다.
