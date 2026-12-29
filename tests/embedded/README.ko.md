# 임베디드 통합 테스트 입력

[English](README.md) / 한국어

[실행기](../../scripts/embedded_contract.py)는 Signal Provider, Measurement Quality와 임베디드 테스트에서 공유할 출처와 전달 순서를 고정한다. 공급자는 채널과 단위를 변환하고 런타임은 순서·신선도·복구를 판정한다. 두 파일은 합성 입력이다. Ariel OS Native 프로세스 검증은 아래에서 별도로 실행한다. 실제 보드는 사용하지 않는다.

## 실행

저장소 루트에서 잠금 의존성을 준비한 뒤 실행한다.

```sh
python3 -m unittest discover -s scripts/tests -p test_embedded_contract.py -v
cargo test --locked --offline -p velox-runtime --test embedded_contract
```

기존 workspace CI에서 두 검사를 실행한다. Python은 두 파일을 다시 생성해 바이트 단위로 대조한다. [Rust 테스트](../../crates/runtime/velox-runtime/tests/embedded_contract.rs)는 바퀴 속도 입력을 실제 공개 구독 API에 전달한다. 값 없는 관측을 표현할 수 없는 기존 숫자 API에서는 GNSS의 측정 불가 전이를 검증하지 않는다.

## 공통 계약 v1

UTF-8 JSONL 첫 행의 measurement-replay/1 헤더에 레지스트리 1.1, 프로필, 양수인 복구 표본 수와 세션 목록을 선언한다. 함께 재시작하는 채널을 하나의 출처로 묶는다. 장애를 주입하기 전에 session_id에 양수인 source_id와 generation을 연결한다. 출처마다 세대를 증가시키고 단순 재접속 때는 유지한다. 세대와 채널마다 1부터 시작하는 순번으로 원본을 한 번씩 기록한다. 원본을 참조하는 전달 순서와 횟수를 조정해 유실·중복·역순을 재현한다. 지연된 원본의 출처·세대·순번·측정 근거는 바뀌지 않는다.

| 경계 | 지킬 동작 |
| --- | --- |
| eit-source/1 | 채널, 순번, 단위와 결과 하나를 담는다. 송신기가 신호 ID를 지정하지 않는다. reading에만 i32 원시값, 지수와 정확도를 둔다. 정확도 미상, 무오차, 대칭 오차를 구별한다. 편향과 편차에는 오차 지수를 적용한다. 비활성·일시 불가·오류에는 숫자를 넣지 않는다. |
| wheel-reference | front_left, front_right, rear_left, rear_right를 각각 105, 106, 107, 108에 연결한다. 단위는 m/s, 지수는 −3이다. |
| native-gnss-fixture | GroundSpeed는 m/s, 지수 −6을 사용한다. 이 프로필에서만 검증한다. 101 매핑, 레지스트리 변경과 VSS 게시를 금지한다. |
| eit-event/1 | 시계가 역행해도 event_index 순서로 처리한다. deliver는 승인된 세션, 원본, 측정 근거, 수신 시각과 시뮬레이션 표시를 포함한다. tick에는 표본이 없다. 큐에서 꺼낼 때 수신 시각을 덮어쓰지 않는다. |
| 시각 | 측정 시각과 시계 영역·오차, 지연 상한, 미상을 구별한다. 측정 시각을 모르면 수신 시각으로 대신하지 않는다. 현재 시계 오차 미상과 0은 다르다. 연령 상한이 TTL과 같으면 유효하다. |
| 판정 | 입력 판정과 현재 조회 상태를 분리한다. 최신 위치의 측정 불가는 그 위치를 소비하고 이전 값을 지운다. 확인한 새 세대의 첫 표본을 라우팅할 때 해당 출처의 모든 채널에서 이전 세대 값을 숨긴다. Fresh에서만 숫자를 공개한다. |
| 실패 | 유한 입력의 구조가 잘못되면 판정 출력 전에 거절한다. 식별된 개별 단위 오류와 미래 시각은 수신기의 거절 검증용으로 전달한다. 누락을 0으로 채우거나 숫자 v1으로 자동 변환하지 않는다. |

실행기의 시험 한도는 세션 32개, 원본 4,096개, 이벤트 4,096개, 인코딩한 이벤트당 4,096바이트다. 가상 시계 영역은 sim-a와 sim-b만 허용한다. 기본 재생, 64바이트 프레임, IPC는 유지한다.

## 기대 결과

- [재시작](restart.jsonl) E09·E18에서 A/3은 12.5 m/s를 공개한다. B/1부터 복구를 다시 시작한다. A/4가 늦게 도착해도 1/3을 유지한다. B/3에서 8 m/s를 공개한다. 220 ms의 tick은 TTL 100 ms 경계에 해당한다. 1 ns 뒤의 중복은 입력 판정이 중복이고 조회 결과는 만료다.
- [측정 불가](withdrawal.jsonl) E13에서 지면 속도는 12.5 m/s, 편차는 0.3 m/s다. 4번에서 기존 값을 지우고 7번에서 정상 표본 3개로 복구한다. 4~6번에는 숫자와 점수를 공개하지 않는다.

## Native 송신기

Linux x86-64에서 Rust 1.100.1, laze 0.1.39, Ninja를 준비한다.
ariel-os/ariel-os를 00b3173a5c2bdb04f1f416473c759adb948e1cf5로 체크아웃한다.
새 출력 경로로 `bash tests/embedded/build-native.sh /path/to/ariel-os /tmp/velox-eit`를
실행한 뒤 `python3 tests/embedded/smoke.py /tmp/velox-eit`를 실행한다.
Native 태스크가 표준 입력을 받아 합성 GroundSpeed를 생성한다. 실제 Ariel OS Sample의
측정 오차, 일시 불가, 채널 비활성을 검사한다. 물리 GNSS는 사용하지 않는다.
