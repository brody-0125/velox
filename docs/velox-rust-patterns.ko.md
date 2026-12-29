# Velox 설계로 배우는 Rust

[English](velox-rust-patterns.md)

[Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021

Velox는 어떤 기준으로 측정값의 공개 여부를 결정할까요? 왼쪽 앞바퀴의 속도가 측정된 순간부터 값이 만료될 때까지 세 타입을 따라가 봅니다. `Sample`은 측정값이나 측정값이 없는 이유를 담습니다. `Ingest`는 구독자가 방금 받은 입력을 어떻게 처리했는지, `Latest`는 지금 읽을 수 있는 값이 있는지 알려 줍니다.

[바퀴 속도 공개 API 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92)에서는 출처 ID가 7이고 세대 번호가 1인 공급자의 왼쪽 앞바퀴 신호 105를 사용합니다. 이 테스트에서는 복구에 필요한 정상 표본 수를 한 개로 설정합니다. 현재 시각의 불확실성은 0입니다. 아래 시각은 모두 부팅 시점부터 잰 시간입니다.

| 단계 | 예시에서 확인할 값 | Rust에서 볼 부분 |
| --- | --- | --- |
| 1. 채널 연결 | front_left → 105, 단위 m/s | [Binding과 BoundSource](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L108-L170) |
| 2. 표본 변환 | 12,500 → 12.5 m/s, 편차 3 → 0.3 m/s | [RawResult와 match](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) |
| 3. 수신 | 최대 지연 80ms, 수신 시각 80ms | [Captured의 소유권 이전](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L208-L230) |
| 4. 100ms에 읽기 | 측정 후 20~100ms, Fresh | [경과 시간 상한](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L62-L94) |
| 5. 1ns 뒤에 읽기 | 상한 100,000,001ns, Expired | [유효 시간(TTL) 비교와 상태 변경](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L177) |

[측정 공급자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.ko.md) 경로는 측정 시각을 정확히 모를 때도 게이트웨이까지의 최대 지연 시간을 보존할 수 있습니다. 반면 [v1 재생](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.ko.md) 경로는 프레임을 수집한 시각부터 경과 시간을 계산합니다. 06절에서 차량 속도 신호 101을 사용하는 이유는 이 버전의 차량 신호 규격(VSS) 매핑에 01~05절의 바퀴 속도 신호 105가 없기 때문입니다.

[기본 재생](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.ko.md)은 어떤 표본을 선택했는지 로컬에 기록합니다. 원격으로 전송하지 않습니다. 12~14절에서는 전송 라이브러리와 선택적으로 사용할 수 있는 HTTP 쓰기 작업 스레드를 살펴봅니다.

## 설계 영역별 읽기 순서

| 설계 문서 | 관련 패턴 | 먼저 확인할 질문 |
| --- | --- | --- |
| [신호](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.ko.md) | 02, 06, 07, 08 | 잘못된 값도 순번을 소비하는가? |
| [런타임](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) | 01~05, 07, 10, 15 | 지연된 표본의 원래 세대는 어디에 남는가? |
| [관측성](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.ko.md) | 11, 14, 17 | 호출자가 사라져도 어떤 작업이 남는가? |
| [전송](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.ko.md) | 08, 09, 12~14 | 응답이 없어도 재전송을 막는 기록은 무엇인가? |
| [플랫폼](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.ko.md) | 01, 04, 16 | 시각을 모르는 상황과 호환성 실패를 어떻게 표현하는가? |

## 함수 시그니처 읽기

| 표기 | 코드를 읽을 때 확인할 내용 |
| --- | --- |
| `x: T` | 값을 인자로 전달합니다. 변수에 담긴 값을 넘길 때 `T`가 `Copy`를 구현하면 값이 복사됩니다. 그렇지 않으면 일반적으로 소유권이 함수로 이동합니다. |
| `x: &T` / `x: &mut T` | 각각 공유 참조와 가변 참조입니다. 참조를 마지막으로 사용하는 지점을 찾으면 원래 값에 대한 접근이 언제까지 제한되는지 알 수 있습니다. |
| `'a` / `'_` | 명시적으로 이름을 붙인 수명은 여러 참조의 유효 기간 사이의 관계를 나타냅니다. 밑줄은 수명을 컴파일러가 추론하도록 지정합니다. |
| `Option<T>` / `Result<T, E>` | 값의 부재와 실패 사유를 구분합니다. `?`의 동작은 현재 함수의 반환 타입을 보고 읽습니다. |
| `impl Trait` / `dyn Trait` | 함수 매개변수에서 전자는 컴파일 시점에 구체적인 타입이 정해집니다. 후자는 포인터를 통해 사용하는 트레이트 객체로, 실행 중에 호출할 메서드 구현을 선택합니다. |
| `pub(crate)` / `pub(super)` | 현재 크레이트 안에서만 쓸 수 있는지, 상위 모듈과 그 하위 범위까지만 공개하는지 확인합니다. |

## 패턴별 찾아보기

| 번호 | 분류 | 문법과 개념 |
| --- | --- | --- |
| 01 | 기초 | 참조와 수명 |
| 02 | 기초 | 열거형과 패턴 매칭 |
| 03 | 기초 | 소유권 이동과 가시성 |
| 04 | 기초 | 산술 오류와 전파 |
| 05 | 기초 | 상태와 처리 결과 |
| 06 | 기초 | 중첩 반환 타입 |
| 07 | 입력과 인터페이스 | 반복자와 클로저 |
| 08 | 입력과 인터페이스 | Serde 역직렬화 |
| 09 | 입력과 인터페이스 | 트레이트와 정적 디스패치 |
| 10 | 동시성과 자원 | 자원 수명 관리 |
| 11 | 동시성과 자원 | 상수 제네릭과 배타적 대여 |
| 12 | 동시성과 자원 | 값 동등성과 공유 상태 |
| 13 | 동시성과 자원 | 소유권을 넘기는 API |
| 14 | 동시성과 자원 | 비동기 작업과 타입 소거 |
| 15 | 타입과 경계 | 검증된 타입과 조건부 컴파일 |
| 16 | 타입과 경계 | 구조화된 오류 |
| 17 | 타입과 경계 | 오류 전파와 상태 변경 순서 |

각 절의 코드는 기준 커밋에서 발췌한 함수나 타입의 일부입니다. 원문 링크에서 앞뒤 코드를 확인할 수 있습니다. 17개 절마다 대표 테스트와 관련된 Apollo 권고를 연결했습니다. 마지막에는 일부 테스트를 직접 실행하는 방법이 있습니다.

## 01. 채널 이름을 언제까지 빌릴 수 있을까

런타임 / 참조와 수명 / `&str, &'a, &'static, Copy`

바퀴 속도 공급자를 만드는 동안에는 설정에서 채널 이름과 단위를 빌릴 수 있습니다. 공급자를 만든 뒤 호출자가 설정 문자열을 버려도 공급자가 계속 동작하려면 어떤 정보를 저장해야 할까요?

[원문 발췌 / crates/runtime/velox-runtime/src/measurement.rs 9-16](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L9-L16)

```rust
/// A descriptor is checked once, before reading any source records.
#[derive(Debug, Clone, Copy)]
pub struct Binding<'a> {
    pub channel: &'a str,
    pub signal_id: u32,
    pub unit: &'a str,
    pub scale: i8,
}
```

`'a`는 두 문자열 참조가 모두 유효해야 하는 기간을 나타냅니다. `Binding`은 `Copy`를 구현하므로 복사할 때 참조와 숫자만 복사합니다. 문자열 내용은 복사하지 않습니다. `BoundSource::new`는 입력한 이름을 확인한 뒤 코드에 미리 정의된 문자열 리터럴을 키로 저장합니다. 따라서 반환한 공급자의 수명은 입력 문자열의 수명에 묶이지 않습니다.

`BearerArbiter::step`은 관측값에서 `billing_cycle_id: &str`을 빌립니다. 시각을 신뢰할 수 있고 유효한 과금 주기 ID가 기존 ID와 다르면 새 ID를 `String`으로 복사해 보관합니다. 다음 호출에서도 이전 ID와 비교해야 하기 때문입니다.

[신호 공급자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.ko.md) / [BoundSource의 저장 형식](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L103-L122) / [채널 대조](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L138-L169) / [빌린 문자열과 저장할 문자열](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L43-L66) / [과금 주기 소유](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L113-L141)

테스트 / [bindings_check_identity_version_and_representation_before_capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L107-L149)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§1.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L57) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### 설정 파일에서 임의의 채널 이름을 허용하면 지금처럼 `&'static str`을 저장할 수 있을까요?

파일에서 읽은 문자열은 보통 설정 객체가 소멸할 때 함께 해제됩니다. 공급자가 이름을 소유하도록 만들거나, 공급자가 이름을 빌려 쓰는 동안 원본 문자열이 유효하도록 수명을 명시해야 합니다.

## 02. 잘못된 채널과 잘못된 측정값을 구분하는 법

런타임 / 열거형과 패턴 매칭 / `enum, match, Result`

왼쪽 앞바퀴의 속도가 0이면 유효한 측정값이 있습니다. 센서가 비활성 상태라면 측정값이 없습니다. `Sample` 열거형에서 `Reading`만 숫자와 정확도 정보를 담습니다.

[원문 발췌 / crates/runtime/velox-runtime/src/measurement.rs 73-79](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L73-L79)

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum Sample {
    Reading { value: f64, accuracy: Accuracy },
    TemporarilyUnavailable,
    Disabled,
    Invalid(Fault),
}
```

등록되지 않은 채널을 넘기면 `capture`는 `Err(RouteError::UnknownChannel)`을 반환합니다. 등록된 채널에 유효한 순번과 잘못된 단위를 넘기면 `Ok(Captured)` 안에 `Sample::Invalid(Fault::Unit)`이 남습니다. 구독자는 이 순번으로 새 이벤트인지 판단한 후 이전 정상값의 제공을 중단할 수 있습니다.

`RawResult::Reading`에서 측정값과 오차 정보의 소수점 위치는 서로 독립적입니다. 예제의 속도는 `12500 × 10⁻³`으로 12.5 m/s이고, 편차는 `3 × 10⁻¹`로 0.3 m/s입니다. 측정값의 지수가 채널 설정과 다르면 직접 호출한 API는 `Fault::Scale`로 오류를 표시합니다. 파일 재생기는 변환 전에 입력을 검사하고 재생을 거부합니다.

[RUN-07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L173-L205) / [convert](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) / [파일 입력 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/replay.rs#L243-L252) / [철회 처리](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/stream.rs#L92-L106)

테스트 / [missing_measurements_survive_routing_but_abort_v1_before_framing](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L178-L206)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### 측정값이 없는 모든 경우에 `None`만 반환하면 어떤 정보를 잃을까요?

일시적으로 측정할 수 없는 상태와 센서가 비활성화된 상태, 단위 오류를 구분할 수 없습니다. 이벤트까지 버리면 구독자가 이전 정상값을 계속 제공할 수도 있습니다.

## 03. 큐에서 기다린 표본의 출처를 보존하는 법

런타임 / 소유권 이동과 가시성 / `move, Clone, private`

공급자는 표본을 만들 때 출처, 세대, 순번, 측정 시각에 관한 정보를 `Captured`의 비공개 필드에 저장합니다. 외부 호출자는 큐에서 늦게 꺼낸 표본에 새 세대 번호를 덮어쓸 수 없습니다.

[원문 발췌 / crates/runtime/velox-runtime/src/measurement.rs 208-218](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L208-L218)

```rust
/// Supply the first gateway receipt stamp, before downstream queuing.
pub fn receive(&self, item: Captured, ingest: BootStamp) -> Result<Measurement, RouteError> {
    if item.source_id != self.source_id {
        return Err(RouteError::WrongSource);
    }
    if item.position.generation != self.generation {
        return Err(RouteError::WrongGeneration);
    }
    if !self.channels.contains_key(item.channel) {
        return Err(RouteError::UnknownChannel);
    }
```

`receive`는 `&self`로 공급자를 빌리고 `item: Captured`로 표본의 소유권을 넘겨받습니다. 출처와 세대, 채널을 확인한 뒤 `item.sample`을 반환값으로 옮깁니다. 호출자는 함수에 넘긴 원래 변수를 다시 사용할 수 없습니다.

`Captured`는 `Clone`을 구현하므로 호출 전에 복제한 표본이 다시 도착할 수 있습니다. 장치가 같은 표본을 재전송할 수도 있습니다. `Subscription`은 같은 스트림에서 마지막으로 처리한 세대와 순번을 새 입력과 비교해 중복을 판정합니다.

[신호 공급자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.ko.md) / [Captured 정의](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L81-L102) / [결과 조립](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L219-L230) / [순번 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L243-L256)

테스트 / [capture_identity_survives_delay_and_wrong_sessions_cannot_retag_it](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L209-L246)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200)

### 세대 1에서 만든 표본을 세대 2의 공급자에게 넘기면 컴파일러가 거부할까요?

컴파일러는 두 공급자를 같은 타입으로 봅니다. 출처가 같고 세대만 다르면 수신 시점에 `WrongGeneration` 오류가 발생합니다.

## 04. 수신한 지 20ms밖에 안 된 값이 곧 만료되는 이유

플랫폼 / 산술 오류와 전파 / `checked_add, ok_or, ?, map_err`

게이트웨이가 80ms에 받은 값을 구독자가 100ms에 읽으면 수신 후 20ms가 지났습니다. 측정부터 수신까지 최대 80ms가 걸릴 수 있으므로 측정 후 경과 시간은 20~100ms입니다. 구독자는 이 범위의 상한을 유효 시간(TTL)과 비교합니다.

[원문 발췌 / crates/platform/velox-os-adapters/src/clock.rs 62-73](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L62-L73)

```rust
let ingest_age = now
    .ns
    .checked_sub(self.ingest.ns)
    .ok_or(AgeError::FutureTimestamp)?;
let (min_age, max_age) = match self.capture {
    CaptureTime::Unknown => return Err(AgeError::UnknownCapture),
    CaptureTime::BoundedGatewayDelay { max_delay_ns } => {
        let max_age = ingest_age
            .checked_add(max_delay_ns)
            .ok_or(AgeError::Overflow)?;
        (ingest_age, max_age)
    }
```

현재 시각이 수신 시각보다 이르면 부호 없는 정수의 뺄셈에서 `checked_sub`가 `None`을 반환합니다. `ok_or`는 해당 원인을 `AgeError`로 표현합니다. `?`는 오류가 발생하면 즉시 호출자에게 반환하고, 구독자는 `map_err`로 원인을 보존하면서 구독 오류로 변환합니다.

현재 시각의 불확실성을 뺀 하한이 음수라면 하한을 0으로 제한합니다. 상한을 계산할 때 정수 범위를 넘으면 `Overflow`가 발생합니다. 측정 시각 정보가 `Unknown`이면 `AgeError::UnknownCapture`를 반환합니다. 수신 시각만으로는 측정 시각을 알 수 없기 때문입니다.

[PLT-01 / 02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.ko.md) / [측정 시각과 범위](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L19-L50) / [불확실성 계산](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L74-L94) / [구독 TTL](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L142)

테스트 / [wheel_reference_preserves_error_and_queue_delay_through_the_quality_boundary](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### 다른 조건이 같고 현재 시각의 불확실성만 1ns로 늘어나면 어떻게 될까요?

경과 시간의 상한이 100,000,001ns로 늘어나 TTL인 100ms를 넘습니다. 구독 API는 `Latest::Unavailable(Unavailable::Expired)`를 반환합니다. 불확실성을 모르는 `None`과 불확실성이 0인 `Some(0)`도 구분합니다. 전자는 `UnknownClockUncertainty`로 처리합니다.

## 05. 수락한 표본을 곧바로 공개하지 않는 이유

런타임 / 상태와 처리 결과 / `&mut self, Option, Ord, let-else`

`observe`는 새 입력을 처리한 결과를 `Ingest`로 반환합니다. `advance`는 조회 시각에 구독자가 제공할 수 있는 값이 있는지를 `Latest`로 반환합니다.

[원문 발췌 / crates/runtime/velox-runtime/src/subscription.rs 166-177](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L166-L177)

```rust
if self.good < self.policy.recovery_samples {
    Latest::Recovering {
        good: self.good,
        required: self.policy.recovery_samples,
    }
} else {
    Latest::Fresh {
        value: sample.value,
        position: sample.position,
        age,
    }
}
```

`advance(&mut self, …)`는 조회할 때도 만료 여부를 갱신하므로 가변 참조를 받습니다. 복구에 정상 표본 3개가 필요하다면 첫 정상 표본을 받았을 때 입력 처리 결과는 `Accepted`이고 조회 결과는 `Recovering { good: 1, required: 3 }`입니다. `Fresh` 상태에서만 측정값을 읽을 수 있습니다.

`Position`에서 자동으로 구현한 `Ord`는 필드 선언 순서에 따라 세대를 먼저 비교하고, 세대가 같으면 순번을 비교합니다. 필드 순서를 바꾸면 정렬 기준도 달라집니다. `begin`은 중복 검사를 하기 전에 현재 시각을 기준으로 만료 여부부터 갱신합니다. 같은 표본을 다시 받아도 TTL은 늘어나지 않습니다.

[RUN-08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [Position](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L21-L26) / [두 결과 타입](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L52-L74) / [입력 순서](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L225-L256) / [복구 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/subscription.rs#L55-L95)

테스트 / [a_duplicate_can_arrive_after_expiry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/measurement_replay.rs#L30-L40)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### 한 입력에 대해 `Duplicate`와 `Expired`가 함께 나타날 수 있을까요?

그렇습니다. 구독자는 중복 입력을 무시합니다. 그 시점에 이전 값은 이미 만료됐을 수 있습니다. 재생 테스트에서는 같은 출력 행에서 입력 처리 사유가 `duplicate`이고 조회 결과의 사유가 `expired`이며 값은 `null`인지 확인합니다.

## 06. 신호에 매핑이 없는 경우와 값이 만료된 경우를 어떻게 구분할까

신호 / 중첩 반환 타입 / `Result<Option<T>, E>`

VSS 어댑터가 반환하는 바깥쪽 결과는 변환의 성공 여부를 나타냅니다. 성공한 경우에도 매핑이 있어야 데이터 포인트가 생깁니다. 데이터 포인트에 실제 측정값이 있는지는 별도로 확인합니다.

[원문 발췌 / crates/signals/velox-vss-adapter/src/lib.rs 149-158](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L149-L158)

```rust
pub fn project(
    &self,
    frame: &TracedCanonicalFrame,
    now_boot_ns: u64,
    overruns: u64,
) -> Result<Option<Datapoint>, Error> {
    frame.validate().map_err(|_| Error::InvalidFrame)?;
    let Some(e) = self.by_id.get(&frame.signal_id) else {
        return Ok(None);
    };
```

프레임 검증이 실패하면 `Err(Error::InvalidFrame)`을 반환합니다. 검증을 통과했지만 매핑이 없으면 `Ok(None)`으로 끝납니다. 매핑이 있을 때만 시각을 검사하므로 현재 시각이 수집 시각보다 이르면 `Err(Error::ClockRegression)`이 됩니다. 값이 만료되면 `Ok(Some(point))`를 반환하며 품질 정보는 남고 `point.value`는 `None`입니다.

v1 프레임은 수집 시각부터 경과 시간을 계산합니다. 신호 101의 값이 100 m/s이면 정확히 100ms가 지났을 때도 360 km/h로 표시합니다. 1ns 더 지나면 `STALE`입니다. 원래 값이 101 m/s라면 허용 범위를 벗어나므로 만료 여부와 관계없이 `INVALID`입니다. 바퀴 속도 신호 105에는 매핑이 없습니다.

[SIG-03 / 04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.ko.md) / [공통 판정](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-canonical-validate/src/quality.rs#L63-L81) / [출력 변환](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L159-L188) / [미매핑 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L288-L315)

테스트 / [projection_checks_the_canonical_range_before_scaling](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L218-L232)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### `project(...).ok().flatten()`으로 반환값을 단순화해도 될까요?

`ok()`가 오류를 `None`으로 바꾸고 `flatten()`이 중첩된 선택값을 하나로 합치므로, 매핑이 없는 경우와 검증 실패를 구분할 수 없습니다. 시계 역행을 보고하거나 잘못된 입력을 거부해야 한다면 오류를 보존해야 합니다.

## 07. 마지막 줄이 깨지면 첫 줄도 게시하지 않는 법

런타임 / 반복자와 클로저 / `impl Iterator, IntoIterator, FnMut`

JSONL 파일에서는 한 줄이 하나의 JSON 레코드입니다. `jsonl`은 입력 바이트를 빌려 길이가 0인 줄만 건너뛰고 나머지를 한 줄씩 파싱합니다. 공백만 있는 줄도 파싱 대상입니다.

[원문 발췌 / crates/runtime/velox-runtime/src/provider.rs 5-11](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/provider.rs#L5-L11)

```rust
/// Keep the existing strict schema and skip only zero-length lines.
pub(crate) fn jsonl(bytes: &[u8]) -> impl Iterator<Item = io::Result<ReplayRecord>> + '_ {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| Ok(serde_json::from_slice(line)?))
}
```

`+ '_`는 반환한 반복자의 수명을 입력과 연결합니다. `next()`의 결과가 `None`이면 입력이 끝난 것이고, `Some(Err(e))`이면 해당 줄을 파싱하지 못한 것입니다. `prepare_v1`은 `record?`로 오류를 즉시 반환합니다. 여기서 `filter_map(Result::ok)`를 쓰면 잘못된 줄을 알리지 않고 건너뜁니다.

먼저 모든 레코드를 검증하고 정규화한 결과를 벡터에 저장합니다. 그다음 `into_iter()`로 이 벡터의 원소를 하나씩 꺼내 시각을 기록합니다. 시계를 `FnMut` 클로저로 받으므로 테스트에서 시각을 순서대로 제공하거나 호출 횟수를 셀 수 있습니다. 입력 오류는 게시 전에 발견하지만, 게시 도중 입출력 오류가 나면 이미 게시한 프레임은 남을 수 있습니다.

[SIG-02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.ko.md) / [준비 과정](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L6-L38) / [링 생성 전 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli.rs#L17-L42) / [봉인 전 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli/sealed_replay.rs#L25-L34) / [두 발행기 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/wheel_speed_replay.rs#L154-L204)

테스트 / [no_clock_reads_until_the_whole_batch_passes](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L48-L59)

Apollo / [§1.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L281) / [§3.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L195) / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23)

### 각 줄을 파싱할 때 바로 시각을 기록하고 마지막에 한꺼번에 게시해도 될까요?

마지막 줄이 잘못됐다면 두 방식 모두 아무것도 게시하지 않습니다. 하지만 각 줄에 바로 시각을 기록하면 앞선 줄을 처리할 때 이미 시계를 읽습니다. 전체 입력이 검증될 때까지 시계를 읽지 않아야 한다는 테스트 조건을 어깁니다.

## 08. JSON 객체의 중복 키는 언제 잡아야 할까

신호 / Serde 역직렬화 / `derive`, `Visitor`, 연관 타입

측정 입력은 `#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]`로 이벤트 종류와 필드 처리 규칙을 선언합니다. 전송 경로에서 임의의 JSON 객체를 읽을 때는 각 객체를 구성하면서 중복 키를 검사합니다. 알 수 없는 필드와 이미 등장한 필드는 서로 다른 문제입니다.

[원문 발췌 / crates/signals/velox-contracts/src/unique_json.rs 28-37](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L28-L37)

```rust
fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
    let mut object = Map::new();
    while let Some(name) = input.next_key::<String>()? {
        if object.contains_key(&name) {
            return Err(de::Error::custom("duplicate object member"));
        }
        object.insert(name, input.next_value::<UniqueValue>()?.0);
    }
    Ok(Value::Object(object))
}
```

`UniqueValue`는 JSON `Value`를 감싸는 타입입니다. `Deserialize<'de>` 구현은 파싱을 `UniqueVisitor`에 맡깁니다. `type Value = Value`에서 왼쪽은 방문자의 연관 타입이고 오른쪽은 반환할 JSON 타입입니다. 이미 읽은 키가 다시 나오면 값을 삽입하기 전에 `A::Error`를 반환합니다. 배열 원소와 중첩 객체도 재귀적으로 검사합니다.

같은 키의 이전 값을 새 값으로 덮어쓴 맵만 보면 키가 여러 번 나왔는지 알 수 없습니다. 이 중복 검사는 전송 경로에서 사용하는 파서에 적용됩니다. 측정 파일도 같은 방식으로 검사하는지는 해당 파일을 읽는 코드를 따로 확인해야 합니다.

[측정 DTO](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/wire.rs#L7-L38) / [역직렬화](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L5-L45) / [전송 정책](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L100-L109) / [영수증 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/receipt.rs#L85-L98) / [전송 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/tests/remote_policy.rs#L82-L103)

테스트 / [preserves_json_values_and_checks_each_object_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L79-L89)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### 배열의 서로 다른 두 객체에 `a`라는 키가 하나씩 있어도 될까요?

허용합니다. 객체마다 새 맵을 만듭니다. 같은 객체 안에서 두 키를 디코딩한 결과가 같을 때만 중복으로 거부합니다.

## 09. 전송 구현을 테스트에서 바꾸는 법

전송 / 트레이트와 정적 디스패치 / `trait, &mut impl Trait`

`TelemetrySink`는 개별 이벤트와 압축한 배치를 보내는 메서드를 정의합니다. 실제 전송 구현과 테스트에서 대신 사용하는 객체가 같은 트레이트를 구현합니다.

[원문 발췌 / crates/delivery/velox-bridge/src/lib.rs 279-284](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L279-L284)

```rust
/// A successful return acknowledges the sink's documented acceptance boundary,
/// not end-to-end delivery. A failed write can have an unknown outcome.
pub trait TelemetrySink {
    fn send_plain(&mut self, event: &GuardedEvent) -> io::Result<()>;
    fn send_batch(&mut self, batch: &CompressedBatch) -> io::Result<()>;
}
```

`forward_to_remote`의 `sink: &mut impl TelemetrySink`는 호출 지점에서 컴파일러가 구체적인 타입을 결정하는 제네릭 매개변수입니다. 테스트 대역은 `&mut`를 통해 호출 횟수를 갱신합니다. 소유권은 호출자에게 남아 있으므로 함수가 반환한 뒤 테스트 코드에서 횟수를 확인할 수 있습니다.

`velox-zenoh-sys`의 `Session`이 이 트레이트를 구현하므로 `velox-bridge`는 네이티브 라이브러리에 직접 의존하지 않습니다. `send_plain`이 성공하면 해당 구현이 약속한 단계까지 요청을 수락했다는 뜻입니다. 최종 수신자에게 도착했는지는 별도로 확인해야 합니다.

[DEL-01 / 07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.ko.md) / [발신자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L309-L327) / [네이티브 구현](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L318-L328) / [전송 조건](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L17-L28)

테스트 / [rejected_key_never_reaches_sink_and_timeout_spools](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L431-L472)

Apollo / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### 서로 다른 구현을 하나의 벡터에 넣고 순회하려면 어떻게 해야 할까요?

새 구현을 자유롭게 추가해야 한다면 `Vec<Box<dyn TelemetrySink>>`에 트레이트 객체를 담아 동적 디스패치를 사용할 수 있습니다. 구현 종류가 고정돼 있다면 열거형으로 묶을 수도 있습니다. 현재 함수는 호출할 때마다 구현 하나만 전달받으므로 정적 디스패치로 충분합니다.

## 10. 두 소비자가 같은 슬롯을 요청하면 어떻게 될까

런타임 / 자원 수명 관리 / `RAII, Drop, compare_exchange`

프로세스 안에서 사용하는 `SpmrRing`은 생산자 하나와 여러 소비자를 지원합니다. 각 소비자 슬롯에는 다음에 읽을 위치가 있습니다. 두 소비자가 같은 슬롯을 사용하면 서로의 읽기 위치를 바꾸게 됩니다.

[원문 발췌 / crates/runtime/velox-shm-ipc/src/spmr_ring.rs 229-236](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L229-L236)

```rust
pub fn consumer(&self, slot: ConsumerSlot) -> Result<Consumer<'_>, RingError> {
    let id = slot.index();
    if self.header.mode == 0 && id != 0 {
        return Err(RingError::WrongRole);
    }
    self.consumers[id]
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .map_err(|_| RingError::LeaseHeld)?;
```

`Consumer<'_>`는 링을 빌리므로 링보다 오래 사용할 수 없습니다. 하지만 `consumer(&self, slot)`은 공유 참조를 받으므로 여러 호출이 같은 슬롯을 요청할 수 있습니다. 허용되지 않은 역할이면 `WrongRole`을 반환합니다. 허용된 슬롯은 `compare_exchange`로 사용 여부를 확인하는 동시에 확보합니다. 이미 사용 중이면 `LeaseHeld`를 반환합니다.

핸들을 획득할 때 슬롯을 확보하고 핸들이 소멸할 때 `Drop` 구현이 슬롯을 반납합니다. 이처럼 자원의 사용 기간을 객체의 수명에 연결하는 방식을 RAII라고 합니다. `pop_frame(&mut self)`는 해당 핸들이 확인한 손실 건수를 갱신합니다. 프로세스 간 통신에 사용하는 POSIX 매핑에는 별도의 종료 및 복구 절차가 있습니다.

[RUN-02 / 03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [핸들 정의](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L191-L204) / [반납과 읽기](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L249-L276) / [POSIX 매핑](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/posix_spmr.rs#L136-L196)

테스트 / [independent_consumers_and_overrun](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L284-L299)

Apollo / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### `&self`만 받는데 내부 상태를 바꿀 수 있는 이유는 무엇일까요?

원자 타입은 공유 참조를 통해 상태를 변경하는 연산을 제공합니다. 이를 내부 가변성이라고 합니다. 공유 참조로 일반 필드까지 임의로 변경할 수 있는 것은 아닙니다.

## 11. 생산자와 소비자 핸들을 한 번에 만드는 이유

관측성 / 상수 제네릭과 배타적 대여 / `const N, split, Acquire, Release`

트레이스 링 버퍼는 생산자 하나와 소비자 하나만 허용합니다. 상수 제네릭 매개변수 `N`은 버퍼의 용량과 내부 배열의 길이를 정합니다. 용량이 다르면 타입도 다릅니다.

[원문 발췌 / crates/observability/velox-metrics-ns/src/trace_ring.rs 39-41](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L39-L41)

```rust
pub fn split(&mut self) -> (TraceProducer<'_, N>, TraceConsumer<'_, N>) {
    (TraceProducer { ring: self }, TraceConsumer { ring: self })
}
```

`split(&mut self)`은 링 버퍼를 배타적으로 빌려 두 핸들을 만듭니다. 첫 호출에서 받은 핸들 중 하나라도 나중에 다시 사용한다면 그 전에 두 번째 `split`을 호출할 수 없습니다. 두 핸들을 모두 마지막으로 사용한 뒤에는 다시 분할할 수 있습니다. `SpmrRing`이 실행 중에 슬롯 중복을 검사하는 것과 달리 여기서는 컴파일러가 대여 기간이 겹치는지 검사합니다.

생산자는 슬롯에 데이터를 쓴 뒤 `Release` 순서로 `head`를 갱신합니다. 소비자는 `Acquire` 순서로 그 위치를 읽고, 확인한 범위 안에서만 데이터를 꺼냅니다. 링이 가득 찼거나 시간 차이가 48비트에 들어가지 않으면 생산자는 새 기록을 거부합니다. 어느 경우든 같은 손실 카운터가 증가합니다.

[OBS-01](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.ko.md) / [배열과 생성자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L10-L38) / [생산과 소비](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L43-L74) / [스레드 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L93-L117)

테스트 / [full_and_wrap](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L80-L91)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§5.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L179)

### `SpscTraceRing::<0>` 자체가 허용되지 않는 타입일까요?

타입 자체는 유효합니다. `new()` 안에서 `assert!(N > 0)`을 검사하므로 실행 중에 생성하면 패닉이 발생합니다. 상수 평가가 필요한 위치에서 생성하면 컴파일에 실패합니다.

## 12. 복제한 배치가 전송 기회도 하나 더 얻을까

전송 / 값 동등성과 공유 상태 / `Clone, PartialEq, Arc, AtomicBool`

서로 다른 시점에 만든 배치가 같은 바이트를 담을 수 있습니다. 반대로 한 배치에서 나온 원본과 복제본, 압축본은 표현이 달라도 전송 시도 여부를 함께 관리해야 합니다.

[원문 발췌 / crates/delivery/velox-bridge/src/lib.rs 125-132](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L125-L132)

```rust
#[derive(Debug, Clone)]
pub struct GuardedBatch {
    // Each flush has a distinct allocation. Clones and frames share only this
    // marker, so retaining a frame cannot extend the plaintext's lifetime.
    origin: Arc<AtomicBool>,
    payload: Vec<u8>,
    events: Vec<GuardedEvent>,
}
```

`#[derive(Clone)]`은 각 필드의 복제 방식을 따릅니다. `Vec`은 원소를 복제하고, `Arc`는 같은 메모리를 가리키는 소유자를 하나 더 만듭니다. `AtomicBool::swap`으로 공유 플래그를 참으로 바꾸면 이전 값이 거짓이었던 최초 호출만 전송을 시도할 수 있습니다.

`PartialEq`는 페이로드와 이벤트를 비교합니다. `matches_batch`는 압축 전 길이가 일치하는지 확인하고 `Arc::ptr_eq`로 같은 배치의 플래그를 공유하는지 검사합니다. 이 플래그는 프로세스가 끝나면 사라집니다. 재시작 후에는 디스크에 저장한 전송 원장으로 중복을 차단합니다.

[전송 경로](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.ko.md) / [동등성과 전송 시도](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L133-L145) / [압축본의 출처](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L41-L56) / [다른 배치 거부](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/tests/preflight.rs#L356-L384)

테스트 / [origin_survives_cloning_but_distinguishes_repeated_observations](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L160-L197)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§3.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L71) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### 복제 비용을 줄이려고 `origin`을 일반 `bool`로 바꾸면 무엇이 달라질까요?

전송 전에 복제하면 복제본마다 독립된 플래그가 생겨 같은 배치를 여러 번 전송할 수 있습니다. 복제 비용을 줄이려면 공유 플래그를 유지하면서 페이로드를 얼마나 복사하는지 먼저 측정합니다.

## 13. 전송 결과를 확정하는 핸들은 어떻게 사용해야 할까

전송 / 소유권을 넘기는 API / 비공개 필드와 값을 소비하는 매개변수

송신 측은 HTTP 요청을 보내기 전에 `stage_http`를 호출합니다. 이 함수는 배치를 저장하고, 호출자가 다음 단계로 진행할 수 있는 경우에만 전송 핸들을 반환합니다.

[원문 발췌 / crates/delivery/velox-spool/src/delivery.rs 125-131](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L125-L131)

```rust
pub fn stage_http(
    &mut self,
    class: SpoolClass,
    events: &[Value],
    endpoint: &[u8],
    wire: &[u8],
) -> io::Result<Option<PendingDelivery>> {
```

`Err`이면 전송을 중단합니다. `Ok(None)`이면 대체 저장소에 미전송 상태로 보관했으므로 요청을 보내지 않습니다. `Ok(Some(pending))`이면 기본 저장소의 전송 원장에 결과가 미확정인 배치가 등록된 상태입니다. 송신 측은 전송 정책에 따라 시각을 다시 확인합니다. 요청을 보낸 뒤에는 응답도 검증해야 합니다.

`PendingDelivery`의 필드는 비공개이며 이 타입은 `Clone`을 구현하지 않습니다. 응답을 검증한 뒤에는 `acknowledge_http`에, 요청을 보내기 전에 시각 증명이 만료되면 `expire_http_before_send`에 핸들을 넘깁니다. 두 함수 모두 핸들을 값으로 받아 소비합니다. 두 함수 중 어느 쪽도 호출하지 않고 핸들을 버리면 미확정 기록이 남습니다. 핸들을 한 번만 사용할 수 있어도 응답의 유효성과 수신 측의 영구 저장 여부는 별도로 확인해야 합니다.

[DEL-04 / 05 / 08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.ko.md) / [핸들 정의](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L41-L60) / [두 종료 경로](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L198-L235) / [실제 HTTP 순서](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L247-L307) / [전송 전 만료](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L112-L152)

테스트 / [lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L71-L110)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### 응답을 받지 못해 `?`로 오류를 반환했다면 다음 호출에서 같은 배치를 다시 보내도 될까요?

수신 측이 이미 배치를 수락했을 수 있습니다. 원장에 해당 배치의 기록이 남아 있는 동안에는 같은 전송 ID로 다시 등록할 수 없습니다. 송신 측의 미확정 기록과 수신 측의 저장 기록을 대조해야 합니다.

## 14. 호출자가 대기를 취소해도 쓰기 작업이 끝나는 이유

관측성 / 비동기 작업과 타입 소거 / `FnOnce, Send, dyn, mpsc, oneshot`

선택적으로 사용하는 `SpoolWriter`는 디스크에 저장할 데이터를 관리하는 큐의 소유권을 전용 스레드로 옮깁니다. 호출자는 별도의 명령 채널을 통해 저장, 만료 처리, 전송 확정을 요청합니다. 각 작업의 반환 타입은 달라도 모두 같은 채널을 사용합니다.

[원문 발췌 / crates/observability/velox-metrics-exporter/src/http_sink/writer.rs 114-119](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L114-L119)

```rust
/// An admitted operation runs even if the calling future is dropped.
/// Only the operation result can authorize the next HTTP transition.
async fn apply<R: Send + 'static>(
    &self,
    work: impl FnOnce(&mut PersistentTelemetryQueue) -> io::Result<R> + Send + 'static,
) -> io::Result<R> {
```

`impl FnOnce`로 받은 작업은 한 번만 호출할 수 있고, `R`은 작업이 성공했을 때의 결과 타입입니다. 명령 채널에는 `Box<dyn FnOnce(&mut PersistentTelemetryQueue) + Send>`를 넣습니다. 각 클로저가 자신의 `oneshot` 채널로 결과를 보내므로 명령 채널의 타입에는 `R`이 나타나지 않습니다. 이것이 이 예제에서 타입을 소거하는 방식입니다. `'static` 제약은 작업이 수명이 짧은 참조를 보관하지 못하게 합니다.

명령 채널에 자리가 나기를 기다리는 동안 호출자가 요청을 취소하면 작업은 접수되지 않습니다. `permit.send`가 끝난 뒤에는 호출자가 응답 대기를 취소해도 작업이 실행됩니다. `shutdown(self)`은 새 명령 접수를 중단하고 이미 접수한 작업을 마친 뒤 저장 큐를 반환합니다. 채널 용량은 대기 중인 명령 수를 제한하지만 호출자들이 보유한 데이터의 전체 크기까지 제한하지는 않습니다.

[ADR 0005](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/decisions/0005-spool-writer.ko.md) / [명령 타입](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L15-L17) / [소유권 이전](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L60-L89) / [접수와 종료](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L120-L161) / [두 저장 방식](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L189-L203)

테스트 / [cancellation_on_either_side_of_admission_and_shutdown](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L216-L248)

Apollo / [§6.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L47) / [§6.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L104) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17)

### 실행 중인 작업은 1을, 접수된 다음 작업은 10을 더합니다. 두 응답을 포기하고 접수를 기다리던 세 번째 작업을 취소하면 최종값은 얼마일까요?

테스트의 초기값은 0입니다. 이미 접수된 두 작업이 모두 실행되므로 최종값은 11입니다. 응답을 전달하지 못한 작업은 2개입니다. 세 번째 작업은 실행되지 않습니다.

## 15. 검증을 거친 바이트만 로더에 전달하는 법

런타임 / 검증된 타입과 조건부 컴파일 / `pub(crate), cfg, unsafe`

`reload_aot`는 미리 컴파일한 WebAssembly(Wasm) 모듈을 교체하는 함수입니다. 매개변수 타입이 `&VerifiedAot`이므로 검증을 거치지 않은 바이트 배열을 직접 넘길 수 없습니다.

[원문 발췌 / crates/runtime/velox-wasm-host/src/aot.rs 38-48](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/aot.rs#L38-L48)

```rust
pub struct VerifiedAot {
    bytes: Vec<u8>,
    revision: u64,
}
impl VerifiedAot {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
```

`verify_aot`는 바이트 벡터의 소유권을 넘겨받습니다. 크기, 해시, 컴파일러 버전, 실행 대상과 설정, 리비전, 서명을 확인한 뒤 검증된 값을 반환합니다. 원본 바이트를 빌려주는 메서드는 크레이트 내부에서만 호출할 수 있습니다. 로더는 새 리비전이 현재 리비전보다 높은지 확인합니다. 어떤 컴파일러의 공개 키를 신뢰할지는 호출자가 결정합니다.

`#[cfg(feature = "aot")]`는 로더를 빌드에 포함할지 결정합니다. Wasm 호스트 크레이트는 기본적으로 실행 중 컴파일(JIT)과 사전 컴파일(AOT)을 모두 지원합니다. 네이티브 Zenoh 연동에는 별도의 `ffi` 기능이 필요합니다. 공유 메모리, Wasm, Zenoh 코드에서 `unsafe`를 읽을 때는 각 호출 전에 충족해야 하는 조건과 자원의 수명을 확인합니다.

[RUN-04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [검증 함수](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/aot.rs#L50-L75) / [로더의 전제](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L253-L266) / [기본 기능](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/Cargo.toml#L6-L9) / [네이티브 세션](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L128-L156) / [교체 실패 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L355-L365)

테스트 / [signed_native_artifact_and_tamper_rejection](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L423-L448)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§8.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_08.md#L14) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### 이 사례를 전형적인 제네릭 typestate 패턴이라고 불러도 될까요?

이 예제는 검증을 통과한 결과를 별도 타입으로 표현합니다. 제네릭 typestate 패턴은 같은 제네릭 구조체의 타입 매개변수로 상태를 구분합니다. 두 방식 모두 다음 함수가 요구하는 조건을 매개변수 타입으로 표현합니다.

## 16. 업데이트 후보와 롤백 후보 중 어느 쪽이 호환성 검사를 통과하지 못했을까

플랫폼 / 구조화된 오류 / `Result<T, E>, struct, enum, PartialEq`

호환성 검사에서 오류가 발생하면 호출자는 업데이트 후보와 롤백 후보 중 어느 쪽에서 문제가 생겼는지 알아야 합니다. 문제가 있는 구성 요소와 거부 사유도 구분할 수 있어야 합니다.

[원문 발췌 / crates/platform/velox-ota-audit/src/compatibility_report.rs 100-105](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L100-L105)

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rejected {
    pub side: Side,
    pub component: Option<Component>,
    pub reason: Reason,
}
```

`dry_run`은 두 `Candidate`를 값으로 받습니다. 각 후보는 예상 산출물 목록과 서명된 메타데이터 목록을 슬라이스로 빌립니다. 업데이트 후보가 검사를 통과해야 롤백 후보를 검사합니다. 각 검사에서 `?`는 첫 오류를 즉시 반환합니다. 두 후보가 모두 통과하면 구성 요소별로 버전을 비교합니다.

`Rejected`는 검사 대상과 거부 사유를 각각 `Side`와 `Reason`으로 구분합니다. 특정 구성 요소를 지목할 수 없으면 `component: None`입니다. `PartialEq`를 구현했으므로 테스트에서 오류 전체를 비교할 수 있습니다. 이 방식과 기준 커밋에서 거부 사유를 문자열로 저장하는 `SinkError::Rejected(String)`을 비교해 보세요. 호환성 검사를 통과해도 보고서의 외부 검증 상태는 `Hold`입니다. 설치를 승인하려면 별도 판단이 필요합니다.

[PLT-06](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.ko.md) / [원인 목록](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L69-L98) / [양방향 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L127-L170) / [비교할 HTTP 오류](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L27-L34)

테스트 / [rejects_incompatible_target_and_rollback_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report/tests.rs#L100-L131)

Apollo / [§4.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L54) / [§4.6](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L130) / [§5.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L279)

### `is_err()`만 검사하면 어떤 회귀를 놓칠 수 있을까요?

롤백 후보의 의존성 오류를 업데이트 후보의 오류로 잘못 보고해도 테스트가 통과합니다. 검사 대상, 구성 요소, 호환되지 않는 의존성까지 비교해야 이런 오류를 발견할 수 있습니다.

## 17. 저장하지 못한 관측 구간의 데이터는 어디에 남을까

관측성 / 오류 전파와 상태 변경 순서 / `if let`, 대여, `?`

`MetricsExporter::tick`은 이전 관측 구간의 저장에 실패했다면 해당 레코드부터 다시 저장합니다. 재시도에 실패하면 새 히스토그램을 가져오거나 링 버퍼에서 트레이스 표본을 꺼내기 전에 반환합니다.

[원문 발췌 / crates/observability/velox-metrics-exporter/src/lib.rs 47-51](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L47-L51)

```rust
if let Some((class, event, sync)) = &self.pending {
    spool.append_record(*class, event, Some(*sync))?;
    self.pending = None;
}
let snap = hist.take_snapshot("rt_decode");
```

`&self.pending`에 패턴 매칭을 적용하면 저장할 이벤트를 빌릴 수 있습니다. 쓰기가 실패하면 `?`가 즉시 오류를 반환하므로 `pending = None`은 실행되지 않습니다. 같은 인스턴스에서 다음에 호출할 때 해당 이벤트의 저장을 다시 시도할 수 있습니다.

새 구간의 레코드도 저장을 시도하기 전에 `Some`에 담아 메모리에 보관합니다. 이 대기 상태는 프로세스가 종료되면 사라집니다. HTTP 전송 결과를 대조할 때 사용하는 디스크 원장과 달리 재시작 후 복구를 보장하지 않습니다.

[OBS-03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.ko.md) / [저장 순서](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L39-L71) / [HTTP 기록과 비교](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L191-L215)

테스트 / [failed_spool_write_retains_interval_for_retry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L79-L106)

Apollo / [§1.8](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L568) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### 처음에 `self.pending.take()`로 값을 꺼낸 뒤 바로 `append_record(...)?`를 호출하면 어떻게 될까요?

오류를 반환하는 시점에는 필드가 이미 비어 있습니다. 꺼낸 값을 다시 넣지 않으면 다음에 재시도할 레코드를 잃습니다. 쓰는 동안에는 레코드를 빌리고 성공한 뒤에만 필드를 비우면 이 문제를 피할 수 있습니다.

## 직접 실행할 테스트

저장소에 지정된 Rust 도구 버전을 사용해 저장소 루트에서 [영문판의 테스트 명령](velox-rust-patterns.md#run-selected-tests)을 실행합니다. 기준 CI와 같은 환경에서 실행하려면 64비트 원자 연산을 지원하는 Linux가 필요합니다. 먼저 정상 입력의 결과를 확인하고 같은 모듈의 실패 사례를 읽어 보세요.

테스트 이름으로 필터링한 경우 결과에 해당 이름과 `ok`가 있는지 봅니다. 다른 타깃에 `0 tests`가 나와도 선택한 테스트가 실제로 실행됐는지 확인해야 합니다.

## 더 읽을 자료

[참조와 대여](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html) / [Cargo 워크스페이스](https://doc.rust-lang.org/cargo/reference/workspaces.html) / [rustdoc 문서 테스트](https://doc.rust-lang.org/rustdoc/write-documentation/documentation-tests.html) / [Rust의 lint 속성](https://doc.rust-lang.org/reference/attributes/diagnostics.html)

## 분석 범위

분석 기준은 [Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021입니다. 워크스페이스의 [15개 패키지](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/Cargo.toml) 아래 Rust 파일 109개에서 사용 패턴을 찾고, 대표 구현과 호출자, 테스트를 대조했습니다. `src` 76개에는 인라인 테스트와 테스트 모듈도 있습니다. 나머지는 통합 테스트 파일 20개, 예제 11개, 벤치마크 1개, 빌드 스크립트 1개입니다. 워크스페이스 밖 실험 및 도우미 Rust 파일 7개는 집계에서 뺐습니다.

[기준 커밋의 GitHub Actions](https://github.com/brody-0125/velox/actions/runs/52494613238)에서 4개 작업이 성공했습니다. [workspace 로그](https://github.com/brody-0125/velox/actions/runs/52494613238/job/162401061682)의 기본 `cargo test` 단계에는 통과 210건, 실패 0건, 실행 제외 8건이 있습니다. AOT 전용 프로세스 검사는 이후 별도 단계에서 통과했습니다. 15개 라이브러리에서 실행된 문서 테스트는 총 0건입니다. 학습 가이드의 대표 테스트 17건은 모두 기본 실행에서 통과했습니다. 이 수치는 위 기준 커밋의 실행 결과입니다.
