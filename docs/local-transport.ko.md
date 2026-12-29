# 로컬 전송 검사

[English](local-transport.md) / 한국어

메모리 방식은 수신 슬롯 수를 제한합니다. UDP 방식은 `127.0.0.1`의 0이 아닌 포트를 사용합니다. 두 방식 모두 검사한 이벤트에 전체가 0이 아닌 16바이트 트레이스 ID를 붙입니다. 키는 최대 256바이트, 인코딩한 이벤트는 최대 1,200바이트입니다.

1. 단조 시계의 밀리초 값을 `submit`에 전달해 등록합니다.
2. 같은 시계로 `poll`을 호출합니다. 한 번에 최대 한 건을 확인하며 같은 등급 안에서는 먼저 넣은 순서대로 처리합니다.
3. `take_memory_event` 또는 `LoopbackObserver::try_receive`로 실제 수신을 확인합니다. 트레이스 ID는 요청과 영수증을 연결하는 용도로만 씁니다.

```sh
cargo test --locked --offline -p velox-bridge --test local_transport
```
