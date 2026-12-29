# POSIX 공유 메모리 권한과 복구

[English](posix-payload-permissions.md) / 한국어

레이아웃 버전 5는 버전 3과 4를 거부합니다. 모든 참여 프로세스를 멈추고 정확한 객체 이름으로 정리한 뒤 다시 만듭니다. 실행 중인 객체의 크기를 바꾸지 않습니다. 기본 재생의 봉인된 파일에는 이 절차가 필요하지 않습니다.

## 생산자 종료 후 복구

기존 세대를 이어가려면 `open_producer`를 사용합니다. `open_producer_new_generation`으로 새 세대를 시작하면 독자는 `RebindRequired`를 받은 뒤 임대한 슬롯에 다시 연결합니다. 이전 세대의 미처리량인 `generation_discards`와 덮어쓰기로 인한 손실을 분리해서 집계합니다.

```sh
cargo test --locked --offline -p velox-shm-ipc
cargo test --locked --offline -p velox-shm-ipc --test posix_process \
  process_restart_fences_old_frames_for_live_and_reopened_consumers -- --nocapture
```

참여자는 같은 소유자 아래에서 협력한다고 가정합니다. 읽기 전용 매핑만으로 같은 계정의 모든 프로세스를 격리할 수 없습니다.
