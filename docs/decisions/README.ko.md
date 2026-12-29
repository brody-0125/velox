# 아키텍처 결정 기록 관리

[English](README.md) / 한국어

[설계 기준](../design/README.ko.md)은 현재 보장하는 동작을 설명합니다. ADR은 그 동작을 선택한 이유와 변경 비용을 남깁니다.

| 기록 | 상태 |
| --- | --- |
| [0006 채점 재생 완료](0006-scored-evidence.ko.md) | Proposed |
| [0001 패키지 배치](0001-workspace-groups.ko.md) | Accepted, 병합 후 작성 |
| [0002 측정 근거 보존](0002-measurement.ko.md) | P0 범위 확정 |
| [0003 표본 선택 책임](0003-sampling.ko.md) | Proposed |
| [0004 수집 후 품질 판정](0004-ingestion-quality.ko.md) | Proposed |
| [0005 HTTP 스풀 전용 스레드](0005-spool-writer.ko.md) | Proposed |

## 언제 작성하는가

패키지 내부에서 파일만 옮기면 PR에 이유를 쓰고 경로를 갱신합니다. 실험 중인 대안은 [기술 노트](../engineering-notes.ko.md)에 남깁니다. 패키지 책임, 의존 방향, 기본 기능, 손실 정책, 유효 시간, 영수증 해석이나 저장 형식을 바꾸면 ADR을 작성합니다.

## 제안부터 교체까지

1. [영문 양식](template.md)을 다음 미사용 네 자리 번호의 `NNNN-short-title.md`로 복사하고 색인에 추가합니다. 번호는 재사용하지 않습니다.
2. Proposed 단계에서 결정 담당자, 제약, 현상 유지 비용, 대안, 영향받는 불변 조건 ID와 근거를 기록합니다.
3. 관리자가 검토에서 동의하면 Accepted로 바꾸고 PR을 연결합니다. 거절하면 Rejected로 표시하고 근거를 보존합니다.
4. 구현을 반영할 때 설계 기준과 테스트, 소스 위치를 함께 갱신합니다. 보장이 바뀌면 기존 ID를 폐기 상태로 남기고 대체 ID와 ADR을 연결합니다. 문구만 고칠 때는 ID를 유지합니다.
5. 기존 결정을 뒤집을 때는 새 ADR을 작성합니다. 새 결정을 승인한 뒤에 이전 기록을 Superseded로 바꾸고 양쪽에 링크를 남깁니다.
