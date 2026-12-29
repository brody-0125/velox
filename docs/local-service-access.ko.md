# 로컬 서비스 접근 정책

[English](local-service-access.md) / 한국어

프로세스 내부 테스트에서는 0이 아닌 합성 ID마다 역할 하나를 미리 지정합니다. 빈 정책은 모든 요청을 거부합니다. 실제 Linux 자식 프로세스의 신원은 [커널 기반 검사](software-boundaries.ko.md)를 사용합니다.

| 작업 | 허용 역할 |
| --- | --- |
| 등록 | 해당 인터페이스의 수신자 |
| 조회 | 해당 인터페이스의 생산자 또는 관측자 |
| 게시 | 해당 인터페이스의 생산자 |

Telemetry와 Audit은 서로 다른 인터페이스입니다. 신원이나 역할이 맞지 않으면 서비스나 대기열에 접근하기 전에 요청을 거부합니다. 최근 128건의 감사 기록은 메모리에만 남습니다.

```sh
cargo test --locked -p velox-bridge --test local_access
```
