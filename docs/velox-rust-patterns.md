# Learning Rust through the Velox design

[한국어](velox-rust-patterns.ko.md)

[Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021

What does it take to publish only valid readings? Start with three types. `Sample` tells you whether a measurement has a value. `Ingest` describes how the subscriber handled the latest input. `Latest` tells you whether a reader can use a value now.

Follow the [wheel speed API test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92) from capture to expiry. The front left wheel has source ID 7, generation 1 and signal ID 105. This test requires one good sample for recovery and assumes zero uncertainty in the current time.

| Step | What to check | Rust implementation |
| --- | --- | --- |
| 1. Bind a channel | front_left → 105, in m/s | [Binding and BoundSource](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L108-L170) |
| 2. Convert a sample | 12,500 → 12.5 m/s, deviation 3 → 0.3 m/s | [RawResult and match](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) |
| 3. Receive it | Delay bounded by 80 ms, received at 80 ms | [Moving Captured](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L208-L230) |
| 4. Read at 100 ms | Measurement age between 20 and 100 ms, Fresh | [Upper bound on age](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L62-L94) |
| 5. Read 1 ns later | Upper bound of 100,000,001 ns, Expired | [TTL check and state transition](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L177) |

[Measurement providers](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.md) preserve evidence about when a reading was taken. [v1 replay](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.md) counts elapsed time from frame ingestion. Section 06 uses signal 101 for vehicle speed. The VSS mapping in this revision omits wheel speed signal 105 from sections 01–05.

[Default replay](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.md) records sampling decisions locally and sends nothing remotely. Sections 12–14 examine separate delivery APIs in the library and the optional HTTP writer.

## Start with a design question

| Design | Sections | Question |
| --- | --- | --- |
| [Signals](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.md) | 02, 06, 07, 08 | Does an invalid reading consume a sequence number? |
| [Runtime](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) | 01–05, 07, 10, 15 | Where does a delayed reading keep its original generation? |
| [Observability](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.md) | 11, 14, 17 | Which operations survive cancellation by the caller? |
| [Delivery](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.md) | 08, 09, 12–14 | What prevents a retry when the response is lost? |
| [Platform](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.md) | 01, 04, 16 | How does the API report unknown time or a compatibility failure? |

## Reading function signatures

| Syntax | What to look for |
| --- | --- |
| `x: T` | A by-value argument copies a Copy value and generally moves a non-Copy value. |
| `x: &T` / `x: &mut T` | A shared or exclusive borrow. Check how long the borrow restricts the owner. |
| `'a` / `'_` | A named lifetime relates references. The placeholder lets the compiler infer a lifetime. |
| `Option<T>` / `Result<T, E>` | Distinguish absence from failure. Read `?` in the context of the enclosing return type. |
| `impl Trait` / `dyn Trait` | For parameters, compare a concrete type chosen at compile time with a trait object that supports dynamic dispatch. |
| `pub(crate)` / `pub(super)` | Visibility extends to the crate or to the parent module and its descendants, respectively. |

## Index by Rust concept

| Section | Area | Concept |
| --- | --- | --- |
| 01 | Foundations | References and lifetimes |
| 02 | Foundations | Enums and pattern matching |
| 03 | Foundations | Moves and visibility |
| 04 | Foundations | Checked arithmetic |
| 05 | Foundations | State and outcomes |
| 06 | Foundations | Nested return types |
| 07 | Input and interfaces | Iterators and closures |
| 08 | Input and interfaces | Serde deserialization |
| 09 | Input and interfaces | Traits and static dispatch |
| 10 | Concurrency and resources | Resource lifetimes |
| 11 | Concurrency and resources | Const generics and exclusive borrows |
| 12 | Concurrency and resources | Equality and shared state |
| 13 | Concurrency and resources | Consuming APIs |
| 14 | Concurrency and resources | Async work and type erasure |
| 15 | Types and boundaries | Validated types and feature flags |
| 16 | Types and boundaries | Structured errors |
| 17 | Types and boundaries | Error propagation and update order |

Read each excerpt inside its original function or module. The pinned CI run includes a representative passing test for each of the 17 sections. See the test commands at the end to run selected examples.

## 01. How long can a provider borrow a channel name?

Runtime / References and lifetimes / `&str, &'a, &'static, Copy`

The wheel speed provider needs the input names and units only during configuration. It must keep working after the caller drops the strings.

[Source / crates/runtime/velox-runtime/src/measurement.rs 9-16](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L9-L16)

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

`'a` describes how long both string references must remain valid. Copying a `Binding` copies references and numbers. The string contents stay in place. After validation, `BoundSource::new` stores predefined string literals as keys, so its return type has no dependency on `'a`.

Compare `BearerArbiter::step`. It borrows `billing_cycle_id: &str` for an observation and stores an owned `String` across calls only when time is trusted and the billing cycle changes.

[Signal providers](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.md) / [Stored representation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L103-L122) / [Channel checks](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L138-L169) / [Borrowed and owned strings](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L43-L66) / [Billing cycle ownership](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L113-L141)

Test / [bindings_check_identity_version_and_representation_before_capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L107-L149)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§1.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L57) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Could the provider store arbitrary names from a file as `&'static str`?

Strings read from a file usually live only as long as their owner. Own the names or tie the provider's lifetime to storage that outlives it.

## 02. Which errors belong to a channel and which to a reading?

Runtime / Enums and pattern matching / `enum, match, Result`

Zero is a valid speed for the front left wheel. A disabled sensor supplies no reading. Only certain variants of `Sample` can carry a number.

[Source / crates/runtime/velox-runtime/src/measurement.rs 73-79](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L73-L79)

```rust
#[derive(Debug, Clone, PartialEq)]
pub enum Sample {
    Reading { value: f64, accuracy: Accuracy },
    TemporarilyUnavailable,
    Disabled,
    Invalid(Fault),
}
```

An unknown channel makes `capture` return `Err(RouteError::UnknownChannel)`. A wrong unit on a registered channel produces `Ok(Captured)` containing `Sample::Invalid(Fault::Unit)`. The receiver needs the sequence number to withdraw a previous reading at that position.

The value and its deviation in `RawResult::Reading` use different exponents. `12500 × 10⁻³` gives 12.5 m/s and `3 × 10⁻¹` gives 0.3 m/s. The direct API reports `Fault::Scale` for a wrong exponent. File replay rejects that input during validation, before conversion.

[RUN-07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L173-L205) / [convert](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) / [File validation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/replay.rs#L243-L252) / [Withdrawal](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/stream.rs#L92-L106)

Test / [missing_measurements_survive_routing_but_abort_v1_before_framing](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L178-L206)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### What would a single `None` hide?

The caller could no longer distinguish a temporary outage from a disabled sensor or a unit error. Discarding the event entirely could leave the subscriber publishing a previous reading.

## 03. How does a queued reading keep its identity?

Runtime / Moves and visibility / `move, Clone, private`

Capture stores the source, generation, sequence number and measurement time in private fields of `Captured`. Callers cannot relabel a delayed sample with the current generation.

[Source / crates/runtime/velox-runtime/src/measurement.rs 208-218](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L208-L218)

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

`&self` borrows the provider. Passing `item: Captured` moves the sample into `receive`, which checks the source, generation and channel before moving `item.sample` into the result. The caller can no longer use the original variable.

Because `Captured` implements `Clone`, a caller could have copied the sample before the call. A device could also retransmit it. `Subscription` detects duplicates by comparing the incoming position with the last position it processed.

[Signal providers](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.md) / [Captured fields](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L81-L102) / [Building the result](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L219-L230) / [Sequence checks](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L243-L256)

Test / [capture_identity_survives_delay_and_wrong_sessions_cannot_retag_it](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L209-L246)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200)

### Will the compiler reject a generation 1 sample passed to a generation 2 provider?

Both providers have the same Rust type. The call compiles. The receiver checks the generation at runtime and returns `WrongGeneration`.

## 04. Why can a reading expire just 20 ms after arrival?

Platform / Checked arithmetic and error propagation / `checked_add, ok_or, ?, map_err`

The reading arrives at 80 ms and the subscriber reads it at 100 ms. With up to 80 ms of delay before arrival, its age could be anywhere from 20 to 100 ms. The subscriber checks the upper bound against the time to live (TTL).

[Source / crates/platform/velox-os-adapters/src/clock.rs 62-73](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L62-L73)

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

`checked_sub` returns `None` on unsigned underflow. `ok_or` supplies an `AgeError` and `?` returns the error to the caller. The subscriber wraps the cause with `map_err`.

The lower bound stops at zero when subtracting clock uncertainty would make it negative. An upper bound that cannot fit produces `Overflow`. An unknown measurement time has its own error path. The receiver cannot infer the measurement time from arrival alone.

[PLT-01 / 02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.md) / [Time bounds](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L19-L50) / [Uncertainty](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L74-L94) / [Subscription TTL](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L142)

Test / [wheel_reference_preserves_error_and_queue_delay_through_the_quality_boundary](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### What if only the uncertainty in the current time increases to 1 ns?

The upper bound reaches 100,000,001 ns, past the 100 ms TTL. The result is `Expired`. Unknown uncertainty (`None`) also differs from known zero uncertainty (`Some(0)`).

## 05. Why can an accepted reading still be unavailable?

Runtime / State and outcomes / `&mut self, Option, Ord, let-else`

`observe` returns an `Ingest` outcome for the incoming event. `advance` returns the `Latest` state a reader can see now.

[Source / crates/runtime/velox-runtime/src/subscription.rs 166-177](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L166-L177)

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

Reading through `advance(&mut self, …)` can update expiry. If recovery requires three good samples, the first can yield `Accepted` while the state is `Recovering { good: 1, required: 3 }`. Only `Fresh` carries a value.

Derived `Ord` on `Position` compares generation first and sequence second, in declaration order. Changing field order would change the ordering contract. `begin` advances time before checking duplicates. A duplicate cannot extend the TTL.

[RUN-08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [Position](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L21-L26) / [Result types](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L52-L74) / [Input order](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L225-L256) / [Recovery test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/subscription.rs#L55-L95)

Test / [a_duplicate_can_arrive_after_expiry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/measurement_replay.rs#L30-L40)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Can `Duplicate` and `Expired` appear on the same line?

Yes. The subscriber ignored a repeated input, and the previous value had already expired by the time of the read. The replay test checks both outcomes together.

## 06. Should an unmapped signal and an expired value both become null?

Signals / Nested return types / `Result<Option<T>, E>`

A caller of the Vehicle Signal Specification (VSS) adapter needs to distinguish a missing mapping from a mapped value that has expired.

[Source / crates/signals/velox-vss-adapter/src/lib.rs 149-158](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L149-L158)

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

`Err(Error::InvalidFrame)` signals failed frame validation. A valid frame without a mapping gives `Ok(None)`. With a mapping, a clock that moved backwards produces `Err(Error::ClockRegression)`. An expired reading still produces `Ok(Some(point))` with `point.value` set to `None`.

Here age starts at ingestion of the v1 frame. Signal 101 at 100 m/s projects to 360 km/h through exactly 100 ms. Another 1 ns makes it `STALE`. At 101 m/s, `INVALID` takes precedence even after expiry. Wheel speed signal 105 has no mapping in this revision.

[SIG-03 / 04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.md) / [Quality evaluation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-canonical-validate/src/quality.rs#L63-L81) / [Projection](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L159-L188) / [Unmapped signal test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L288-L315)

Test / [projection_checks_the_canonical_range_before_scaling](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L218-L232)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### Could the caller simplify this with `project(...).ok().flatten()`?

Both a missing mapping and a failed check would yield `None`. Keep the error if the caller must report a clock regression or reject bad input.

## 07. How can a bad last line prevent publication of the first?

Runtime / Iterators and closures / `impl Iterator, IntoIterator, FnMut`

A finite JSONL input is valid only if every line passes. `jsonl` borrows the bytes and parses each line, returning a per-item error on failure.

[Source / crates/runtime/velox-runtime/src/provider.rs 5-11](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/provider.rs#L5-L11)

```rust
/// Keep the existing strict schema and skip only zero-length lines.
pub(crate) fn jsonl(bytes: &[u8]) -> impl Iterator<Item = io::Result<ReplayRecord>> + '_ {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| Ok(serde_json::from_slice(line)?))
}
```

The `+ '_` bound ties this iterator to the input. `next()` yields `None` at the end and `Some(Err(e))` on a parse failure. In `prepare_v1`, `record?` propagates that failure immediately. `filter_map(Result::ok)` would silently skip the bad line.

The first pass validates every record. The second consumes records with `into_iter()` and assigns timestamps. A test can pass a `FnMut` closure to provide successive times or count calls. Input errors surface before publication. An I/O failure after publication starts can still leave partial output.

[SIG-02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.md) / [Preparation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L6-L38) / [Before ring creation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli.rs#L17-L42) / [Before sealing](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli/sealed_replay.rs#L25-L34) / [Both publishers](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/wheel_speed_replay.rs#L154-L204)

Test / [no_clock_reads_until_the_whole_batch_passes](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L48-L59)

Apollo / [§1.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L281) / [§3.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L195) / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23)

### Could we timestamp each line during parsing and publish the batch at the end?

The published output might match, but a malformed later line would come after a clock read. The test requires zero clock reads before the entire batch passes.

## 08. When should a JSON decoder reject duplicate keys?

Signals / Serde deserialization / `derive, Visitor, associated types`

Measurement inputs declare their known structure with attributes such as `#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]`. The delivery contract also accepts arbitrary JSON objects, so it checks for duplicates as each object is built.

[Source / crates/signals/velox-contracts/src/unique_json.rs 28-37](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L28-L37)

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

`UniqueValue` wraps `Value`. Its `Deserialize<'de>` implementation delegates to `UniqueVisitor`, whose associated type `type Value = Value` specifies the result. A duplicate produces `A::Error` before insertion. The same check applies recursively inside arrays and nested objects.

Once a key has been overwritten, the finished map cannot reveal the original duplicate. Uniqueness applies within each object. The delivery policy calls this parser. Check the measurement file reader separately before assuming the same behavior.

[Measurement DTO](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/wire.rs#L7-L38) / [Deserialization](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L5-L45) / [Delivery policy](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L100-L109) / [Receipt validation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/receipt.rs#L85-L98) / [Delivery tests](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/tests/remote_policy.rs#L82-L103)

Test / [preserves_json_values_and_checks_each_object_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L79-L89)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### Can two objects in the same array both contain a key named `a`?

Yes. Each object gets a fresh map. Two names that decode to the same key within one object are rejected.

## 09. How can a test substitute a different transport?

Delivery / Traits and static dispatch / `trait, &mut impl Trait`

`TelemetrySink` defines operations for sending events and compressed batches. Both the native transport and a test double implement the trait.

[Source / crates/delivery/velox-bridge/src/lib.rs 279-284](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L279-L284)

```rust
/// A successful return acknowledges the sink's documented acceptance boundary,
/// not end-to-end delivery. A failed write can have an unknown outcome.
pub trait TelemetrySink {
    fn send_plain(&mut self, event: &GuardedEvent) -> io::Result<()>;
    fn send_batch(&mut self, batch: &CompressedBatch) -> io::Result<()>;
}
```

In `forward_to_remote`, `sink: &mut impl TelemetrySink` is a generic parameter whose concrete type is resolved at compile time. The exclusive borrow lets the test double count calls. The caller still owns it and can inspect the counter afterwards.

The native `Session` implements the trait in `velox-zenoh-sys`. The `bridge` crate can use that interface without depending directly on the native library. A successful `send_plain` promises only the level of acceptance specified by that implementation.

[DEL-01 / 07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.md) / [Sender](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L309-L327) / [Native implementation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L318-L328) / [Delivery conditions](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L17-L28)

Test / [rejected_key_never_reaches_sink_and_timeout_spools](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L431-L472)

Apollo / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### What if one vector must hold several implementations?

An open set of implementations can use `Vec<Box<dyn TelemetrySink>>`. A fixed set can use an enum. Static dispatch suffices when each call takes a single concrete implementation.

## 10. What happens if two consumers claim the same slot?

Runtime / Resource lifetimes / `RAII, Drop, compare_exchange`

Each reader of the in-process `SpmrRing` has a cursor. Two consumers attached to one slot would update the same cursor.

[Source / crates/runtime/velox-shm-ipc/src/spmr_ring.rs 229-236](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L229-L236)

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

A `Consumer<'_>` borrows the ring and cannot outlive it. Because `consumer(&self, slot)` takes a shared reference, the method checks and claims the slot in one atomic operation at runtime. An occupied slot yields `LeaseHeld`.

The `Drop` implementation releases the slot when the handle is dropped. This ties resource management to the lifetime of the handle (RAII). Each call to `pop_frame(&mut self)` can update the handle's loss counter. The cross-process POSIX mapping has its own shutdown and recovery logic.

[RUN-02 / 03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [Handles](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L191-L204) / [Release and reads](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L249-L276) / [POSIX mapping](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/posix_spmr.rs#L136-L196)

Test / [independent_consumers_and_overrun](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L284-L299)

Apollo / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### How can a method taking `&self` change state?

Atomics support specific synchronized operations through shared references. That does not grant arbitrary write access to ordinary fields.

## 11. Why split the producer and consumer in one call?

Observability / Const generics and exclusive borrows / `const N, split, Acquire, Release`

The trace ring supports one producer and one consumer. Capacity `N` is part of the type and determines the length of the backing array.

[Source / crates/observability/velox-metrics-ns/src/trace_ring.rs 39-41](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L39-L41)

```rust
pub fn split(&mut self) -> (TraceProducer<'_, N>, TraceConsumer<'_, N>) {
    (TraceProducer { ring: self }, TraceConsumer { ring: self })
}
```

If a handle from `split(&mut self)` is used again later, the compiler rejects a second `split` in between. Compare section 10, where `SpmrRing` checks the slot at runtime. Here the exclusive borrow prevents overlapping splits at compile time.

The producer writes data and publishes `head` with `Release`. The consumer drains only the range visible through its `Acquire` load. A full ring and a time delta too large for 48 bits both reject the new record and increment the same loss counter.

[OBS-01](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.md) / [Array and constructor](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L10-L38) / [Producer and consumer](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L43-L74) / [Thread test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L93-L117)

Test / [full_and_wrap](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L80-L91)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§5.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L179)

### Is the type `SpscTraceRing::<0>` illegal?

The type is legal. The constructor `new()` checks `assert!(N > 0)`. A failed assertion panics at runtime or causes a compilation error if the expression must be evaluated as a constant.

## 12. Does cloning a batch allow another send?

Delivery / Value equality and shared state / `Clone, PartialEq, Arc, AtomicBool`

Two independent observations can produce identical bytes. An original batch, its clones and its compressed representation must share a single send attempt.

[Source / crates/delivery/velox-bridge/src/lib.rs 125-132](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L125-L132)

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

`#[derive(Clone)]` clones each field. A `Vec` clones its elements. Cloning an `Arc` adds another owner of the same allocation. The shared allocation stays alive while owners remain. `AtomicBool::swap` determines which concurrent attempt was first.

`PartialEq` compares contents. `matches_batch` uses `Arc::ptr_eq` to check whether both representations came from the same batch. That marker lives only in process memory. After a restart, duplicate suppression depends on the journal on disk.

[Delivery path](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.md) / [Equality and send attempts](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L133-L145) / [Compressed origin](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L41-L56) / [Rejecting another batch](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/tests/preflight.rs#L356-L384)

Test / [origin_survives_cloning_but_distinguishes_repeated_observations](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L160-L197)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§3.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L71) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Could a plain `bool` replace `origin` to make cloning cheaper?

Each clone would have its own flag and could attempt another send. Keep the shared marker and measure how much payload data the clone copies first.

## 13. Who owns the handle that can finalize a delivery?

Delivery / Consuming APIs / Private fields and by-value parameters

The sender first stages the batch on disk with an unknown outcome. The result determines whether it can proceed toward an HTTP request.

[Source / crates/delivery/velox-spool/src/delivery.rs 125-131](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L125-L131)

```rust
pub fn stage_http(
    &mut self,
    class: SpoolClass,
    events: &[Value],
    endpoint: &[u8],
    wire: &[u8],
) -> io::Result<Option<PendingDelivery>> {
```

Stop on `Err`. With `Ok(None)`, the batch is retained locally as unsent. With `Ok(Some(pending))`, the primary store has a journal entry with an unknown outcome. Recheck time as required by the delivery policy. If the request goes out, validate the response.

External callers cannot construct `PendingDelivery` from its private fields, and the type does not implement `Clone`. Both `acknowledge_http` and `expire_http_before_send` consume the handle by value. Dropping it without either call leaves the journal entry unresolved. The type alone cannot prove that a receipt is valid or that a downstream store is durable.

[DEL-04 / 05 / 08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.md) / [Handle](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L41-L60) / [Both terminal paths](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L198-L235) / [HTTP sequence](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L247-L307) / [Expiry before sending](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L112-L152)

Test / [lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L71-L110)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### Can the caller send again after a lost response causes an early return through `?`?

Automatic retransmission is blocked. Reconcile the unresolved entry because the remote endpoint may have accepted the request. A single-use handle alone cannot prevent duplicate network delivery.

## 14. Why can a write finish after the caller cancels?

Observability / Async work and type erasure / `FnOnce, Send, dyn, mpsc, oneshot`

The optional `SpoolWriter` moves the spool queue to a dedicated thread. A single command channel carries operations such as staging, expiry and acknowledgement even though they return different types.

[Source / crates/observability/velox-metrics-exporter/src/http_sink/writer.rs 114-119](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L114-L119)

```rust
/// An admitted operation runs even if the calling future is dropped.
/// Only the operation result can authorize the next HTTP transition.
async fn apply<R: Send + 'static>(
    &self,
    work: impl FnOnce(&mut PersistentTelemetryQueue) -> io::Result<R> + Send + 'static,
) -> io::Result<R> {
```

At the call site, `impl FnOnce` describes a job that can be consumed once and `R` is its result type. The channel carries `Box<dyn FnOnce(&mut PersistentTelemetryQueue) + Send>`. Each closure sends its result over its own `oneshot` channel, hiding the concrete `R` from the command queue. The `'static` bound prevents jobs from holding short-lived borrows.

Cancellation while waiting for a slot prevents admission. Once `permit.send` completes, abandoning the reply leaves the job in the queue or running. `shutdown(self)` closes admission, drains accepted commands and returns the queue. A limit on queue slots does not bound all bytes retained by callers.

[ADR 0005](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/decisions/0005-spool-writer.md) / [Command type](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L15-L17) / [Moving the queue](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L60-L89) / [Admission and shutdown](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L120-L161) / [Storage modes](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L189-L203)

Test / [cancellation_on_either_side_of_admission_and_shutdown](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L216-L248)

Apollo / [§6.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L47) / [§6.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L104) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17)

### A running job adds 1 and a queued job adds 10. The caller abandons both replies and cancels a third job waiting for admission. What is the final value?

The first two jobs finish, giving 11. Their two replies have no receiver. The third job never runs.

## 15. How does the loader accept only verified bytes?

Runtime / Validated types and conditional compilation / `pub(crate), cfg, unsafe`

The loader for ahead-of-time (AOT) compiled Wasm modules, `reload_aot`, takes a `&VerifiedAot`. A raw byte slice cannot satisfy that signature.

[Source / crates/runtime/velox-wasm-host/src/aot.rs 38-48](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/aot.rs#L38-L48)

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

The verifier takes ownership of the bytes and constructs the result after its checks pass. Only code inside the crate can call the raw byte accessor. The loader checks that the new revision exceeds the active revision. The caller's environment still determines which compiler key to trust.

`#[cfg(feature = "aot")]` controls whether the loader is compiled. The default enables both JIT and AOT. Native Zenoh requires the separate `ffi` feature. Review the preconditions and resource lifetimes at each `unsafe` boundary in shared memory, Wasm and Zenoh.

[RUN-04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [Verifier](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/aot.rs#L50-L75) / [Loader preconditions](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L253-L266) / [Default features](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/Cargo.toml#L6-L9) / [Native session](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L128-L156) / [Failed replacement](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L355-L365)

Test / [signed_native_artifact_and_tamper_rejection](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L423-L448)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§8.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_08.md#L14) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Is this a generic typestate implementation?

The verifier returns a distinct type. A generic typestate implementation changes a state parameter on the same generic structure. Both approaches encode a precondition in the type required by the next function.

## 16. Did the update or the rollback fail?

Platform / Structured errors / `Result<T, E>, struct, enum, PartialEq`

The compatibility check covers both the update target and the rollback candidate. Callers need to identify the failing direction, the component and the reason independently.

[Source / crates/platform/velox-ota-audit/src/compatibility_report.rs 100-105](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L100-L105)

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rejected {
    pub side: Side,
    pub component: Option<Component>,
    pub reason: Reason,
}
```

`dry_run` borrows both candidates as slices and returns the first failure through `?`. The `Rejected` structure records the direction in `Side` and the cause in `Reason`. If no particular component can be identified, it carries `component: None`.

With `PartialEq`, a test can compare both direction and reason. Consider how a caller could classify the HTTP codes in `SinkError::Rejected(String)` at this revision. A successful compatibility check alone cannot authorize installation. The report keeps the external verification status at `Hold`.

[PLT-06](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.md) / [Reasons](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L69-L98) / [Both directions](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L127-L170) / [HTTP error for comparison](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L27-L34)

Test / [rejects_incompatible_target_and_rollback_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report/tests.rs#L100-L131)

Apollo / [§4.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L54) / [§4.6](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L130) / [§5.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L279)

### Which regression could an `is_err()` assertion miss?

A rollback incompatibility incorrectly reported as an update failure would still pass. Compare the direction, component and dependency to catch that mistake.

## 17. Where does an interval wait for a retry?

Observability / Error propagation and state updates / `if let`, borrowing and `?`

`MetricsExporter::tick` first retries the previous interval. Until that succeeds, it leaves the next histogram and trace samples untouched.

[Source / crates/observability/velox-metrics-exporter/src/lib.rs 47-51](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L47-L51)

```rust
if let Some((class, event, sync)) = &self.pending {
    spool.append_record(*class, event, Some(*sync))?;
    self.pending = None;
}
let snap = hist.take_snapshot("rt_decode");
```

Matching on `&self.pending` borrows the event. If persistence fails, `?` returns early and skips `pending = None`. The next call can retry the same event.

The exporter also puts a new interval in `Some` before writing it. That state lives in the same instance's memory. It has no restart guarantee. HTTP receipt reconciliation uses a separate on-disk journal.

[OBS-03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.md) / [Write order](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L39-L71) / [HTTP journal](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L191-L215)

Test / [failed_spool_write_retains_interval_for_retry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L79-L106)

Apollo / [§1.8](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L568) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### What if we called `self.pending.take()` just before `append_record(...)?`?

The field would already be empty when the error propagated. Without restoring the value, the exporter would lose the interval. Borrow the event for the write and clear the field only after success.

## Run selected tests

Run these commands from the repository root on Linux with 64-bit atomic support and the pinned Rust toolchain. Inspect a passing case, then read the failure cases in the same module.

```bash
cargo fetch --locked
cargo test --locked -p velox-runtime --test provider_contract
cargo test --locked -p velox-runtime --test subscription
cargo test --locked -p velox-runtime --test measurement_replay
cargo test --locked -p velox-vss-adapter projection_checks_the_canonical_range_before_scaling
cargo test --locked -p velox-shm-ipc independent_consumers_and_overrun
cargo test --locked -p velox-metrics-ns full_and_wrap
cargo test --locked -p velox-bridge origin_survives_cloning_but_distinguishes_repeated_observations
cargo test --locked -p velox-spool --test delivery lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send
cargo test --locked -p velox-metrics-exporter cancellation_on_either_side_of_admission_and_shutdown
```

For a filtered run, look for the requested test name followed by `ok`. Other targets can report `0 tests` even when the selected test ran.

## Further reading

[References and borrowing](https://doc.rust-lang.org/book/ch04-02-references-and-borrowing.html) / [Cargo workspaces](https://doc.rust-lang.org/cargo/reference/workspaces.html) / [Documentation tests](https://doc.rust-lang.org/rustdoc/write-documentation/documentation-tests.html) / [Rust lint attributes](https://doc.rust-lang.org/reference/attributes/diagnostics.html)

## Scope and revision

This guide follows [Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021. The survey covered 109 Rust files across [15 workspace packages](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/Cargo.toml). The 76 files under `src` include inline tests and test modules. The rest comprise 20 integration test files, 11 examples, one benchmark and one build script. Seven experimental and helper files outside the workspace were excluded.

[CI for that revision](https://github.com/brody-0125/velox/actions/runs/52494613238) completed four jobs. The [workspace log](https://github.com/brody-0125/velox/actions/runs/52494613238/job/162401061682) records 210 passing, zero failing and eight ignored tests in the default `cargo test` step. A separate AOT process test passed later. The 15 libraries ran no doctests at that revision. All 17 representative tests in this guide passed in the default run. These counts describe that commit only.
