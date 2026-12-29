# Velox 설계로 배우는 Rust

[English](velox-rust-patterns.md)

[Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021

설계 문서에서 ‘유효한 값만 공개한다’는 문장을 읽었다면, 코드에서는 값을 담을 수 있는 타입부터 찾습니다. `Sample`은 측정값이 있는지, `Ingest`는 방금 입력을 어떻게 처리했는지, `Latest`는 지금 공개할 값이 있는지 나타냅니다.

먼저 [바퀴 속도 공개 API 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92)를 읽습니다. 여기서는 왼쪽 앞바퀴의 속도를 측정합니다. 출처 ID는 7, 세대는 1, 신호 ID는 105입니다. 정상 표본을 한 개 받으면 복구할 수 있고 현재 시각의 불확실성은 0입니다.

| 단계 | 예시에서 확인할 값 | Rust에서 볼 부분 |
| --- | --- | --- |
| 1. 채널 연결 | front_left → 105, 단위 m/s | [Binding과 BoundSource](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L108-L170) |
| 2. 표본 변환 | 12,500 → 12.5 m/s, 편차 3 → 0.3 m/s | [RawResult와 match](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) |
| 3. 수신 | 최대 지연 80ms, 수신 시각 80ms | [Captured의 소유권 이전](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L208-L230) |
| 4. 100ms에 읽기 | 측정 후 20~100ms, Fresh | [경과 시간 상한](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L62-L94) |
| 5. 1ns 뒤에 읽기 | 상한 100,000,001ns, Expired | [TTL 비교와 상태 변경](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L177) |

[측정 공급자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.ko.md)는 측정 시각의 근거를 유지합니다. [v1 재생](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.ko.md)은 프레임을 수집한 때부터 경과 시간을 셉니다. 아래 06의 신호 101은 차량 속도입니다. 01~05에서 다룬 바퀴 속도 105는 현재 VSS 매핑에 없습니다.

전송 예제 역시 기본 재생과 구분합니다. [기본 재생](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.ko.md)은 원격 전송 없이 표본 선택 결과를 기록합니다. 12~14는 라이브러리와 선택형 HTTP Writer에서 확인할 수 있는 별도 동작입니다.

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
| `x: T` | 값을 넘깁니다. T가 Copy이면 복사하고, 일반적인 비 Copy 값은 소유권을 옮깁니다. |
| `x: &T` / `x: &mut T` | 공유 대여와 배타적 대여입니다. 호출 후 원래 소유자가 값을 계속 쓸 수 있는지 살펴봅니다. |
| `'a` / `'_` | 참조가 유효해야 하는 범위의 관계를 이름으로 표시하거나 컴파일러에게 추론을 맡깁니다. |
| `Option<T>` / `Result<T, E>` | 값의 부재와 실패 사유를 구분합니다. `?`의 동작은 현재 함수의 반환 타입을 보고 읽습니다. |
| `impl Trait` / `dyn Trait` | 호출 시 구체 타입을 정할 수 있는지, 실행 중 서로 다른 구현을 같은 컨테이너에 넣어야 하는지 확인합니다. |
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

코드는 기준 커밋에서 발췌했습니다. 각 블록은 원래 함수나 모듈 안에서 읽는 예시입니다. 17개 패턴에 연결한 대표 테스트는 모두 기준 커밋의 CI 통과 목록에서 확인했습니다. 독립 실행은 아래 테스트 명령을 사용합니다.

## 01. 채널 이름을 언제까지 빌릴 수 있을까

런타임 / 참조와 수명 / `&str, &'a, &'static, Copy`

바퀴 속도 공급자는 설정을 읽을 때만 채널 이름과 단위를 빌립니다. 설정을 만든 쪽에서 문자열을 버린 후에도 공급자는 동작해야 합니다.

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

`'a`는 두 문자열 참조를 사용할 수 있어야 하는 범위를 표시합니다. `Copy`로 `Binding`을 복사하면 문자열 본문은 원래 자리에 있고 참조와 숫자만 복사됩니다. `BoundSource::new`는 입력을 대조한 뒤 미리 선언된 문자열 리터럴을 키로 저장합니다. 그래서 반환 타입에 `'a`가 남지 않습니다.

비교할 곳은 `BearerArbiter::step`입니다. 관측 중에는 `billing_cycle_id: &str`을 빌립니다. 시각을 신뢰할 수 있고 과금 주기가 바뀔 때만 `String`으로 소유해 다음 호출에도 사용합니다.

[신호 공급자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.ko.md) / [BoundSource의 저장 형식](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L103-L122) / [채널 대조](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L138-L169) / [빌린 문자열과 저장할 문자열](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L43-L66) / [과금 주기 소유](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L113-L141)

테스트 / [bindings_check_identity_version_and_representation_before_capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L107-L149)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§1.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L57) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### 설정 파일에서 임의의 채널 이름을 허용하면 지금처럼 `&'static str`을 저장할 수 있을까요?

일반적으로 파일을 읽어 만든 문자열은 프로그램이 끝날 때까지 유효하지 않습니다. 이름을 소유하거나, 원본이 공급자보다 오래 유지되도록 수명을 연결해야 합니다.

## 02. 잘못된 채널과 잘못된 측정값을 구분하는 법

런타임 / 열거형과 패턴 매칭 / `enum, match, Result`

왼쪽 앞바퀴의 속도가 0이어도 유효한 측정입니다. 센서가 비활성 상태이면 값 자체가 없습니다. `Sample`은 숫자를 실을 수 있는 경우를 타입으로 제한합니다.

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

`capture`에서 미등록 채널은 `Err(RouteError::UnknownChannel)`입니다. 등록된 채널의 잘못된 단위는 `Ok(Captured)` 안에 `Sample::Invalid(Fault::Unit)`으로 남습니다. 수신자가 그 위치의 이전 값을 철회하려면 순번이 필요하기 때문입니다.

`RawResult::Reading`의 값과 오차는 각각 다른 지수를 씁니다. `12500 × 10⁻³`은 12.5 m/s이고 편차 `3 × 10⁻¹`은 0.3 m/s입니다. 직접 호출하는 API에서 지수가 틀리면 `Fault::Scale`이 되지만, 파일 재생기는 그 전에 입력 형식을 검사해 재생을 거부합니다.

[RUN-07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L173-L205) / [convert](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) / [파일 입력 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/replay.rs#L243-L252) / [철회 처리](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/stream.rs#L92-L106)

테스트 / [missing_measurements_survive_routing_but_abort_v1_before_framing](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L178-L206)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### 값이 없는 사건을 전부 `None`으로 반환하면 무엇을 잃을까요?

일시 불가, 비활성, 단위 오류를 구별할 수 없습니다. 사건 자체를 버리면 구독자가 이전 정상값을 계속 내보낼 수도 있습니다.

## 03. 큐에서 기다린 표본의 출처를 보존하는 법

런타임 / 소유권 이동과 가시성 / `move, Clone, private`

수집할 때 출처, 세대, 순번과 측정 시각을 `Captured`의 비공개 필드에 담습니다. 늦게 도착한 표본을 현재 세대의 새 표본으로 다시 표시할 수 없게 합니다.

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

`&self`는 공급자를 빌립니다. `item: Captured`는 표본의 소유권을 함수로 옮깁니다. `receive`는 출처와 세대, 채널을 대조하고 `item.sample`을 결과에 옮깁니다. 원본 변수는 이후 다시 쓸 수 없습니다.

`Captured`에는 `Clone` 구현이 있습니다. 호출 전에 복제한 표본이나 장치가 재전송한 표본은 다시 도착할 수 있습니다. 중복 여부는 `Subscription`이 마지막으로 처리한 위치와 비교해서 결정합니다.

[신호 공급자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.ko.md) / [Captured 정의](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L81-L102) / [결과 조립](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L219-L230) / [순번 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L243-L256)

테스트 / [capture_identity_survives_delay_and_wrong_sessions_cannot_retag_it](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L209-L246)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200)

### 세대 1에서 만든 표본을 세대 2의 공급자에게 옮기면 컴파일 단계에서 거절할까요?

세대 값은 실행 중에 결정됩니다. 두 공급자의 타입은 같으므로 컴파일할 수 있고, 수신 시 `WrongGeneration`으로 거절합니다.

## 04. 수신 후 20ms인 값이 왜 곧 만료될까

플랫폼 / 산술 오류와 전파 / `checked_add, ok_or, ?, map_err`

수신 시각은 80ms, 읽기 시각은 100ms입니다. 측정부터 수신까지 최대 80ms가 걸렸다면 측정 후 경과 시간은 20~100ms입니다. 구독자는 이 구간의 상한으로 만료를 판단합니다.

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

`checked_sub`는 부호 없는 정수에서 뺄 수 없으면 `None`을 반환합니다. `ok_or`가 원인을 `AgeError`로 붙이고, `?`가 실패 시 현재 함수의 실행을 끝내고 호출자에게 오류를 돌려줍니다. 구독자는 `map_err`로 원인을 감싸 보존합니다.

현재 시각의 불확실성을 빼다가 하한이 음수가 되면 0으로 제한합니다. 상한을 계산할 때 정수 오버플로가 발생하면 `Overflow`로 실패합니다. 측정 시각이 `Unknown`이면 `AgeError::UnknownCapture`를 반환합니다. 수신 시각이 있다고 측정 시각을 추정하지 않습니다.

[PLT-01 / 02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.ko.md) / [측정 시각과 범위](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L19-L50) / [불확실성 계산](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L74-L94) / [구독 TTL](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L142)

테스트 / [wheel_reference_preserves_error_and_queue_delay_through_the_quality_boundary](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### 다른 조건이 같고 현재 시각의 불확실성만 1ns로 늘어나면 어떻게 될까요?

상한이 100,000,001ns가 되어 100ms의 TTL을 넘습니다. 이때는 `Expired`입니다. 불확실성을 모르는 `None`과 0을 뜻하는 `Some(0)`도 다릅니다.

## 05. 수락한 표본을 곧바로 공개하지 않는 이유

런타임 / 상태와 처리 결과 / `&mut self, Option, Ord, let-else`

`observe`는 이번 입력을 어떻게 처리했는지 `Ingest`로 답합니다. `advance`는 지금 독자에게 어떤 값을 보여 줄 수 있는지 `Latest`로 답합니다.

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

`advance(&mut self, …)`는 값을 읽을 때도 만료 상태를 갱신합니다. 정상 표본을 3개 받아야 복구하는 정책이면 첫 수락 결과는 `Accepted`이고 현재 상태는 `Recovering { good: 1, required: 3 }`입니다. `Fresh`에만 값이 있습니다.

`Position`의 `Ord` 파생 구현은 선언 순서대로 세대, 순번을 비교합니다. `begin`은 중복을 판정하기 전에 시간을 먼저 진행합니다. 같은 표본을 다시 받아도 TTL은 연장되지 않습니다. 필드 순서도 이 계약의 일부입니다.

[RUN-08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [Position](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L21-L26) / [두 결과 타입](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L52-L74) / [입력 순서](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L225-L256) / [복구 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/subscription.rs#L55-L95)

테스트 / [a_duplicate_can_arrive_after_expiry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/measurement_replay.rs#L30-L40)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### `Duplicate`와 `Expired`가 한 줄에 함께 나와도 될까요?

가능합니다. 입력은 중복으로 무시했지만 조회 시각에는 이전 값이 이미 만료됐습니다. 재생 테스트가 두 결과를 한꺼번에 확인합니다.

## 06. 미매핑과 만료를 같은 null로 처리해도 될까

신호 / 중첩 반환 타입 / `Result<Option<T>, E>`

VSS 어댑터에 매핑이 없는 신호와, 매핑은 있지만 값이 만료된 신호는 호출자가 취할 조치가 다릅니다.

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

`Err(Error::InvalidFrame)`은 프레임 검사 실패입니다. 검사에 통과해도 매핑이 없으면 `Ok(None)`입니다. 매핑이 있고 시계가 역행하면 `Err(Error::ClockRegression)`입니다. 만료된 값은 `Ok(Some(point))`이고 `point.value`만 `None`입니다.

여기서는 v1 프레임의 수집 후 경과 시간을 사용합니다. 신호 101은 100 m/s에서 정확히 100ms까지 360 km/h로 표시됩니다. 1ns가 지나면 `STALE`입니다. 101 m/s이면 TTL도 넘었더라도 `INVALID`가 우선입니다. 바퀴 속도 105는 현 매핑에서 빠져 있습니다.

[SIG-03 / 04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.ko.md) / [공통 판정](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-canonical-validate/src/quality.rs#L63-L81) / [출력 변환](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L159-L188) / [미매핑 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L288-L315)

테스트 / [projection_checks_the_canonical_range_before_scaling](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L218-L232)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### `project(...).ok().flatten()`으로 반환값을 단순화해도 될까요?

미매핑과 검사 실패가 같은 `None`이 됩니다. 호출자가 시계 역행을 보고하거나 잘못된 입력을 거부해야 한다면 오류를 보존해야 합니다.

## 07. 마지막 줄이 깨지면 첫 줄도 게시하지 않는 법

런타임 / 반복자와 클로저 / `impl Iterator, IntoIterator, FnMut`

유한 JSONL 입력은 끝까지 읽어야 유효성을 알 수 있습니다. `jsonl`은 바이트를 빌려 한 행씩 해석하고, 읽기 실패를 항목의 오류로 돌려줍니다.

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

반환 타입의 `+ '_`는 반복자가 입력을 빌린다는 뜻입니다. `next()`의 `None`은 끝, `Some(Err(e))`는 해석 실패입니다. `prepare_v1`의 `record?`가 잘못된 입력을 즉시 거부합니다. `filter_map(Result::ok)`를 쓰면 그 줄을 조용히 버리게 됩니다.

첫 순회에서 전부 검사하고, 두 번째 순회에서 `into_iter()`로 레코드를 소비하며 시각을 붙입니다. `FnMut`를 받으므로 테스트에서 다음 시각을 하나씩 꺼내거나 호출 자체를 감시할 수 있습니다. 이 두 단계는 입력 오류가 게시 전까지 드러나게 합니다. 게시가 시작된 뒤의 I/O 실패까지 되돌리지는 않습니다.

[SIG-02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.ko.md) / [준비 과정](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L6-L38) / [링 생성 전 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli.rs#L17-L42) / [봉인 전 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli/sealed_replay.rs#L25-L34) / [두 발행기 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/wheel_speed_replay.rs#L154-L204)

테스트 / [no_clock_reads_until_the_whole_batch_passes](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L48-L59)

Apollo / [§1.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L281) / [§3.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L195) / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23)

### 한 행씩 파싱하고 바로 시각을 부여한 뒤 마지막에 한꺼번에 게시하면 기존 동작을 유지할까요?

게시 결과는 같아도 잘못된 뒷줄을 읽기 전에 시계를 호출합니다. 전체 검증 전에는 시계를 읽지 않는다는 테스트가 실패합니다.

## 08. JSON 객체의 중복 키는 언제 잡아야 할까

신호 / Serde 역직렬화 / `derive, Visitor, 연관 타입`

측정 입력에서는 `#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]`처럼 알려진 구조를 선언합니다. 임의의 JSON 객체까지 포함하는 전송 계약은 각 객체를 만드는 중에 키 중복을 검사합니다.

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

`UniqueValue`는 `Value`를 감싼 타입입니다. `Deserialize<'de>`는 `UniqueVisitor`에 해석을 맡기고, `type Value = Value`로 결과 타입을 정합니다. 새 항목을 맵에 넣기 전에 중복을 발견하면 `A::Error`를 반환합니다. 배열과 중첩 객체도 같은 규칙을 거칩니다.

이미 완성된 맵만 받으면 덮어쓴 키의 존재를 복원할 수 없습니다. 중복 판정은 한 객체 안에서만 유효합니다. 전송 정책은 이 파서를 호출하며, 별도의 측정 파일 경로에서 같은 파서를 쓴다고 가정해서는 안 됩니다.

[측정 DTO](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/wire.rs#L7-L38) / [역직렬화](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L5-L45) / [전송 정책](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L100-L109) / [영수증 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/receipt.rs#L85-L98) / [전송 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/tests/remote_policy.rs#L82-L103)

테스트 / [preserves_json_values_and_checks_each_object_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L79-L89)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### 배열의 첫 객체와 둘째 객체가 모두 `a`라는 키를 가지면 거부될까요?

객체마다 새 맵을 만들므로 허용합니다. 같은 객체 안에서 디코딩한 두 이름이 같을 때 거부합니다.

## 09. 전송 구현을 테스트에서 바꾸는 법

전송 / 트레이트와 정적 디스패치 / `trait, &mut impl Trait`

`TelemetrySink`는 개별 이벤트와 압축 배치의 전송 인터페이스를 정의합니다. 네이티브 구현과 테스트 대역이 모두 이 트레이트를 구현합니다.

[원문 발췌 / crates/delivery/velox-bridge/src/lib.rs 279-284](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L279-L284)

```rust
/// A successful return acknowledges the sink's documented acceptance boundary,
/// not end-to-end delivery. A failed write can have an unknown outcome.
pub trait TelemetrySink {
    fn send_plain(&mut self, event: &GuardedEvent) -> io::Result<()>;
    fn send_batch(&mut self, batch: &CompressedBatch) -> io::Result<()>;
}
```

`forward_to_remote`의 `sink: &mut impl TelemetrySink`는 호출 지점에서 컴파일러가 구체적인 타입을 결정하는 제네릭 매개변수입니다. `&mut` 덕분에 테스트 대역은 전송 호출 횟수를 기록할 수 있습니다. 호출자는 여전히 대역을 소유하므로 호출 후 카운터를 읽을 수 있습니다.

실제 `Session`은 `velox-zenoh-sys`에서 이 트레이트를 구현합니다. `bridge`에서 네이티브 라이브러리를 직접 참조할 필요가 없습니다. `send_plain`의 성공 범위는 해당 구현이 약속한 수락 단계까지입니다.

[DEL-01 / 07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.ko.md) / [발신자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L309-L327) / [네이티브 구현](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L318-L328) / [전송 조건](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L17-L28)

테스트 / [rejected_key_never_reaches_sink_and_timeout_spools](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L431-L472)

Apollo / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### 여러 종류의 구현을 한 벡터에 넣어 실행 중에 순회해야 한다면 어떤 선택지가 있을까요?

구현 목록이 열려 있으면 `Vec<Box<dyn TelemetrySink>>`를 검토합니다. 종류가 고정적이면 열거형도 가능합니다. 현재처럼 호출마다 하나를 넘기는 함수는 정적 디스패치로 충분합니다.

## 10. 같은 소비자 슬롯을 두 번 빌리면 어떻게 될까

런타임 / 자원 수명 관리 / `RAII, Drop, compare_exchange`

프로세스 내부 `SpmrRing`에서 소비자는 각자 읽기 위치를 가집니다. 같은 슬롯에 동시에 두 소비자가 연결되면 같은 위치를 수정하게 됩니다.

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

반환 타입 `Consumer<'_>`는 링을 빌리므로 링보다 오래 사용할 수 없습니다. 하지만 `consumer(&self, slot)`는 공유 참조를 받습니다. 실행 중에 한 번의 원자 연산으로 사용 여부를 확인하고 슬롯을 확보합니다. 이미 사용 중이면 `LeaseHeld`를 반환합니다.

`Drop`은 소비자 핸들이 소멸할 때 슬롯을 해제합니다. 이런 자원 관리를 RAII라고 합니다. `pop_frame(&mut self)`는 핸들별 손실 카운터를 갱신합니다. 프로세스 간 POSIX 매핑의 종료와 복구 동작은 별도 구현에서 확인합니다.

[RUN-02 / 03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [핸들 정의](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L191-L204) / [반납과 읽기](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L249-L276) / [POSIX 매핑](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/posix_spmr.rs#L136-L196)

테스트 / [independent_consumers_and_overrun](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L284-L299)

Apollo / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### `&self`만 받는데 내부 상태를 바꿀 수 있는 이유는 무엇일까요?

원자 타입은 공유 참조를 통해 특정 연산을 안전하게 수행하도록 설계됐습니다. 일반 필드를 임의로 변경할 수 있는 권한까지 생기지는 않습니다.

## 11. 생산자와 소비자를 왜 한 번에 나눌까

관측성 / 상수 제네릭과 배타적 대여 / `const N, split, Acquire, Release`

트레이스 링은 생산자 하나와 소비자 하나를 전제로 합니다. 용량 `N`은 타입의 일부이고 내부 배열의 길이도 `N`입니다.

[원문 발췌 / crates/observability/velox-metrics-ns/src/trace_ring.rs 39-41](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L39-L41)

```rust
pub fn split(&mut self) -> (TraceProducer<'_, N>, TraceConsumer<'_, N>) {
    (TraceProducer { ring: self }, TraceConsumer { ring: self })
}
```

`split(&mut self)`가 반환한 핸들을 나중에 다시 쓴다면 그 사이에 두 번째 `split`을 호출할 수 없습니다. 앞의 `SpmrRing`은 같은 슬롯의 중복 획득을 실행 중에 거부했습니다. 여기서는 대여 규칙이 겹치는 분할을 컴파일 단계에서 막습니다.

생산자가 데이터를 쓴 뒤 `head`를 `Release`로 공개합니다. 소비자는 `Acquire`로 읽은 범위만 비웁니다. 꽉 찼거나 시간 차이를 48비트로 표현할 수 없으면 새 기록을 거부합니다. 두 경우 모두 같은 손실 카운터가 늘어납니다.

[OBS-01](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.ko.md) / [배열과 생성자](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L10-L38) / [생산과 소비](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L43-L74) / [스레드 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L93-L117)

테스트 / [full_and_wrap](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L80-L91)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§5.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L179)

### `SpscTraceRing::<0>`라는 타입 자체가 금지될까요?

타입 자체는 유효합니다. `new()`의 `assert!(N > 0)`이 생성 시 검사합니다. 일반 실행에서는 패닉이 발생하고 상수 평가가 필요한 곳에서는 컴파일 오류가 됩니다.

## 12. 복제한 배치가 전송 기회도 하나 더 얻을까

전송 / 값 동등성과 공유 상태 / `Clone, PartialEq, Arc, AtomicBool`

같은 바이트를 가진 두 배치가 서로 다른 시점에 생성될 수 있습니다. 한 배치에서 만든 원본, 복제본, 압축본은 한 번의 전송 시도를 공유해야 합니다.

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

`#[derive(Clone)]`은 필드별로 복제합니다. `Vec`은 원소를 복제하고, `Arc`는 같은 할당을 가리키는 소유자를 늘립니다. `Arc`는 수명을 공유합니다. 동시 시도 중 누가 먼저였는지는 `AtomicBool::swap`이 판정합니다.

`PartialEq`는 내용을 비교하고 `matches_batch`는 `Arc::ptr_eq`로 같은 생성 작업의 결과인지 확인합니다. 이 표식은 프로세스 메모리에만 있습니다. 재시작 뒤의 중복 차단은 디스크 기록의 책임입니다.

[전송 경로](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.ko.md) / [동등성과 전송 시도](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L133-L145) / [압축본의 출처](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L41-L56) / [다른 배치 거부](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/tests/preflight.rs#L356-L384)

테스트 / [origin_survives_cloning_but_distinguishes_repeated_observations](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L160-L197)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§3.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L71) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### 복제 비용을 줄이려고 `origin`을 일반 `bool`로 바꾸면 무엇이 달라질까요?

각 복제본이 독립된 상태를 가져 여러 번 시도할 수 있습니다. 비용을 조사할 대상은 먼저 페이로드 복사량입니다. 공유 표식은 유지해야 합니다.

## 13. 전송 결과를 확정할 핸들은 누가 갖는가

전송 / 소유권을 넘기는 API / `비공개 필드, 소비하는 매개변수`

전송할 배치를 먼저 디스크에 기록하고 미확정 상태로 둡니다. 저장 결과에 따라 호출자가 HTTP 요청을 시작할 수 있는지가 달라집니다.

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

`Err`이면 요청을 시작할 수 없습니다. `Ok(None)`이면 미전송 상태로 로컬에 보관했습니다. `Ok(Some(pending))`이면 기본 저장소에 미확정 기록이 생겼습니다. 이후 전송 정책에 따라 시각을 재확인합니다. 전송했다면 응답도 검사해야 합니다.

`PendingDelivery`는 외부에서 필드를 만들 수 없고 `Clone`도 구현하지 않습니다. `acknowledge_http`와 `expire_http_before_send`는 핸들을 값으로 받아 소비합니다. 둘 다 호출하지 않고 버릴 수는 있습니다. 이 경우 미확정 기록은 남습니다. 타입만으로 영수증의 유효성이나 하위 저장소의 영속성까지 증명하지는 못합니다.

[DEL-04 / 05 / 08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.ko.md) / [핸들 정의](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L41-L60) / [두 종료 경로](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L198-L235) / [실제 HTTP 순서](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L247-L307) / [전송 전 만료](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L112-L152)

테스트 / [lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L71-L110)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### 응답이 사라져 함수가 `?`로 끝나면 다음 호출에서 그대로 다시 보내도 될까요?

자동 재전송은 차단합니다. 원격 수락 여부는 여전히 알 수 없으므로 원장의 미확정 배치를 대조해야 합니다. 핸들 한 개를 두 번 쓸 수 없다는 보장과 네트워크의 중복 전송 방지는 범위가 다릅니다.

## 14. 요청을 취소했는데도 쓰기가 끝나는 이유

관측성 / 비동기 작업과 타입 소거 / `FnOnce, Send, dyn, mpsc, oneshot`

선택형 `SpoolWriter`는 스풀 큐를 전용 스레드로 옮깁니다. 호출자는 저장, 만료, 확정 등 서로 다른 작업을 보냅니다. 작업마다 결과 타입이 달라도 명령 큐는 하나입니다.

[원문 발췌 / crates/observability/velox-metrics-exporter/src/http_sink/writer.rs 114-119](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L114-L119)

```rust
/// An admitted operation runs even if the calling future is dropped.
/// Only the operation result can authorize the next HTTP transition.
async fn apply<R: Send + 'static>(
    &self,
    work: impl FnOnce(&mut PersistentTelemetryQueue) -> io::Result<R> + Send + 'static,
) -> io::Result<R> {
```

호출 경계의 `impl FnOnce`는 한 번 소비할 작업이고 `R`은 결과 타입입니다. 채널에는 `Box<dyn FnOnce(&mut PersistentTelemetryQueue) + Send>`를 담습니다. 클로저가 결과를 각자의 `oneshot`으로 보내므로 큐에서 구체적인 `R`을 몰라도 됩니다. `'static`은 작업이 짧게 사는 참조를 빌려 두지 못하게 합니다.

슬롯을 기다리다 취소되면 작업은 접수되지 않습니다. `permit.send`가 끝나면 호출자가 응답 대기를 취소해도 작업은 남습니다. `shutdown(self)`은 새 접수를 닫고 대기 중인 명령을 처리한 뒤 큐를 돌려줍니다. 큐 용량으로 호출자가 보유한 전체 바이트 수를 제한할 수는 없습니다.

[ADR 0005](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/decisions/0005-spool-writer.ko.md) / [명령 타입](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L15-L17) / [소유권 이전](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L60-L89) / [접수와 종료](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L120-L161) / [두 저장 방식](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L189-L203)

테스트 / [cancellation_on_either_side_of_admission_and_shutdown](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L216-L248)

Apollo / [§6.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L47) / [§6.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L104) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17)

### 테스트에서 1, 10을 더하는 작업과 접수 전 대기 중인 세 번째 작업의 응답을 모두 포기합니다. 최종값은 얼마일까요?

먼저 실행 중인 작업과 이미 접수된 두 번째 작업이 남아 최종값은 11입니다. 응답을 받지 않은 작업은 2개입니다. 세 번째 작업은 실행되지 않습니다.

## 15. 검증을 거친 바이트만 로더에 전달하는 법

런타임 / 검증된 타입과 조건부 컴파일 / `pub(crate), cfg, unsafe`

미리 컴파일한 Wasm 모듈을 로드하는 `reload_aot`는 `&VerifiedAot`를 받습니다. 일반 바이트 배열을 그대로 넘길 수 없습니다.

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

검증 함수가 바이트를 소유하고 검사를 통과한 결과를 만듭니다. 원본 바이트를 꺼내는 메서드는 크레이트 안에서만 보입니다. 로더는 활성 리비전보다 새 버전인지 다시 검사합니다. 신뢰할 컴파일러의 키 선택은 호출 환경에 남은 책임입니다.

`#[cfg(feature = "aot")]`가 로더의 빌드 여부를 결정합니다. 기본 설정은 JIT와 AOT를 모두 켭니다. 네이티브 Zenoh는 별도 `ffi` 기능을 켜야 합니다. 공유 메모리, Wasm, Zenoh는 제한된 범위에 `unsafe`를 둡니다. 호출 전제와 자원 수명을 각 경계에서 검토합니다.

[RUN-04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.ko.md) / [검증 함수](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/aot.rs#L50-L75) / [로더의 전제](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L253-L266) / [기본 기능](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/Cargo.toml#L6-L9) / [네이티브 세션](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L128-L156) / [교체 실패 테스트](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L355-L365)

테스트 / [signed_native_artifact_and_tamper_rejection](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L423-L448)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§8.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_08.md#L14) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### 이 사례를 전형적인 제네릭 typestate 패턴이라고 불러도 될까요?

여기서는 검증 결과를 별도 타입으로 반환합니다. 같은 구조체의 상태 매개변수를 바꾸는 제네릭 typestate와 구현이 다릅니다. 공통점은 다음 함수가 요구하는 전제를 타입으로 표현한다는 점입니다.

## 16. 업데이트와 롤백 중 어느 쪽이 실패했을까

플랫폼 / 구조화된 오류 / `Result<T, E>, 구조체, enum, PartialEq`

호환성 검사는 업데이트 대상과 롤백 대상을 모두 확인합니다. 호출자는 실패한 방향과 구성 요소, 이유를 따로 읽을 수 있어야 합니다.

[원문 발췌 / crates/platform/velox-ota-audit/src/compatibility_report.rs 100-105](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L100-L105)

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rejected {
    pub side: Side,
    pub component: Option<Component>,
    pub reason: Reason,
}
```

`dry_run`은 두 후보를 슬라이스로 빌려 검사하고 `?`로 첫 실패를 반환합니다. `Rejected`는 방향을 `Side`, 원인을 `Reason`으로 보존합니다. 특정 구성 요소를 지목할 수 없는 경우에는 `component: None`입니다.

`PartialEq` 덕분에 테스트는 실패 이유와 방향을 한 번에 비교합니다. HTTP 전송의 `SinkError::Rejected(String)`과 비교해 보면 오류 사유를 타입으로 구분할 때의 장점을 알 수 있습니다. 호환성 검사 성공은 실제 설치 허가까지 뜻하지 않습니다. 보고서의 외부 검증 상태는 `Hold`입니다.

[PLT-06](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.ko.md) / [원인 목록](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L69-L98) / [양방향 검사](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L127-L170) / [비교할 HTTP 오류](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L27-L34)

테스트 / [rejects_incompatible_target_and_rollback_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report/tests.rs#L100-L131)

Apollo / [§4.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L54) / [§4.6](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L130) / [§5.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L279)

### `is_err()`만 검사하면 어떤 회귀를 놓칠 수 있을까요?

롤백 쪽 호환성이 잘못됐는데 업데이트 쪽 실패를 돌려줘도 통과합니다. 방향과 구성 요소, 의존성까지 비교하면 잘못된 보고를 잡을 수 있습니다.

## 17. 저장 실패 후 재시도할 구간은 어디에 남을까

관측성 / 오류 전파와 상태 변경 순서 / `if let, 참조 패턴, ?`

`MetricsExporter::tick`은 이전에 쓰지 못한 구간을 먼저 처리합니다. 성공할 때까지 새 히스토그램과 트레이스를 꺼내지 않습니다.

[원문 발췌 / crates/observability/velox-metrics-exporter/src/lib.rs 47-51](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L47-L51)

```rust
if let Some((class, event, sync)) = &self.pending {
    spool.append_record(*class, event, Some(*sync))?;
    self.pending = None;
}
let snap = hist.take_snapshot("rt_decode");
```

`&self.pending`에 패턴 매칭을 적용해 이벤트를 빌립니다. 저장에 실패하면 `?`가 곧바로 반환하므로 `pending = None`은 실행되지 않습니다. 다음 호출이 같은 이벤트를 다시 시도할 수 있습니다.

새로 만든 구간도 저장 전에 `Some`에 넣습니다. 실패한 구간을 보관하는 곳은 같은 인스턴스의 메모리입니다. 영수증을 대조하는 HTTP 스풀 원장과 달리 프로세스가 종료되면 복구를 보장하지 않습니다.

[OBS-03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.ko.md) / [저장 순서](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L39-L71) / [HTTP 기록과 비교](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L191-L215)

테스트 / [failed_spool_write_retains_interval_for_retry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L79-L106)

Apollo / [§1.8](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L568) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### 처음에 `self.pending.take()`로 값을 꺼낸 뒤 바로 `append_record(...)?`를 호출하면 어떻게 될까요?

오류를 반환할 때 이미 필드가 비어 있어 다시 시도할 값을 잃습니다. 쓰기 전에는 빌리기만 하고 성공한 다음 필드를 비워야 합니다.

## 직접 실행할 테스트

저장소 루트에서 [영문판의 테스트 명령](velox-rust-patterns.md#run-selected-tests)을 실행합니다. 기준 CI 환경은 64비트 원자 연산을 지원하는 Linux입니다. 먼저 정상 입력의 결과를 확인하고 같은 모듈에서 실패 사례를 읽어 보세요.

테스트 이름으로 필터링한 경우 결과에 해당 이름과 `ok`가 있는지 봅니다. 다른 타깃에 `0 tests`가 나와도 선택한 테스트가 실제로 실행됐는지 확인해야 합니다.

## 더 읽을 자료

[참조와 대여](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html) / [Cargo 워크스페이스](https://doc.rust-lang.org/cargo/reference/workspaces.html) / [rustdoc 문서 테스트](https://doc.rust-lang.org/rustdoc/write-documentation/documentation-tests.html) / [Rust의 lint 속성](https://doc.rust-lang.org/reference/attributes/diagnostics.html)

## 분석 범위

분석 기준은 [Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021입니다. 워크스페이스의 [15개 패키지](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/Cargo.toml) 아래 Rust 파일 109개를 대상으로 구조와 사용 패턴을 검색하고, 대표 구현과 호출자, 테스트를 대조했습니다. `src` 76개에는 인라인 테스트와 테스트 모듈도 있습니다. 나머지는 통합 테스트 20개, 예제 11개, 벤치마크와 빌드 스크립트 각 1개입니다. 워크스페이스 밖 실험 및 도우미 Rust 파일 7개는 집계에서 뺐습니다.

[기준 커밋의 GitHub Actions](https://github.com/brody-0125/velox/actions/runs/52494613238)에서 4개 작업이 성공했습니다. [workspace 로그](https://github.com/brody-0125/velox/actions/runs/52494613238/job/162401061682)의 기본 `cargo test` 단계에는 통과 210건, 실패 0건, 실행 제외 8건이 있습니다. AOT 전용 프로세스 검사는 이후 별도 단계에서 통과했습니다. 15개 라이브러리에서 실행된 문서 테스트는 총 0건입니다. 학습 가이드의 대표 테스트 17건은 모두 기본 실행에서 통과했습니다. 이 수치는 위 기준 커밋의 실행 결과입니다.
