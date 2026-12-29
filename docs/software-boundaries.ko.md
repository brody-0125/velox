# Linux 프로세스 경계와 중단 후 복구

[English](software-boundaries.md) / 한국어

유한 재생에서는 감독 프로세스가 최대 262,144개 프레임을 검사하고 파일의 쓰기와 크기 변경을 막습니다. 독자는 봉인 상태, 길이, 순서와 프레임을 검사합니다. 병행 쓰기와 복구는 [이름이 있는 링](posix-payload-permissions.ko.md)에서 별도로 시험합니다.

1. 실제 발신자를 검사할 때는 자식마다 UID, GID, 프로세스 핸들과 역할을 연결하고 커널이 전달한 자격 정보와 순번을 확인합니다.
2. 호스트 시계는 `/run/chrony/chronyd.sock`을 통해 동기화 출처와 오차를 확인합니다. [시간 판정 기준](time-retention.ko.md)을 적용합니다.
3. 전송 도중 중단되면 준비한 배치와 저장한 영수증 해시를 대조합니다. 상태가 모호하면 자동으로 다시 보내지 않습니다.

격리 시험은 영문 절차의 Linux 환경 요건을 먼저 확인합니다. 로컬 시험 결과는 해당 설정에만 적용합니다.

## 영문 세부 절차와 자료

- [격리 시험](software-boundaries.md#isolation-and-interruption-tests)
