# Learning Rust through the Velox design

[한국어](velox-rust-patterns.ko.md)

[Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021

How does Velox decide whether to expose a reading? Follow a front-left wheel speed reading from capture to expiry through three types. `Sample` carries a value or explains its absence. `Ingest` tells you how the subscription handled an input. `Latest` tells you whether a value is available now.

The [wheel speed API test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92) uses signal 105 for the front-left wheel of source 7, generation 1. In this test, one good sample suffices for recovery. The uncertainty in the current time is 0. All timestamps below are relative to boot.

| Step | What to check | Rust implementation |
| --- | --- | --- |
| 1. Bind a channel | front_left → 105, in m/s | [Binding and BoundSource](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L108-L170) |
| 2. Convert a sample | 12,500 → 12.5 m/s, deviation 3 → 0.3 m/s | [RawResult and match](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) |
| 3. Receive it | Delay bounded by 80 ms, received at 80 ms | [Moving Captured](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L208-L230) |
| 4. Read at 100 ms | Measurement age between 20 and 100 ms, Fresh | [Upper bound on age](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L62-L94) |
| 5. Read 1 ns later | Upper bound of 100,000,001 ns, Expired | [Time to live (TTL) and state transition](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L177) |

A [measurement provider](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.md) can preserve an upper bound on the delay to the gateway even when the exact measurement time is unknown. [v1 replay](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.md) measures age from frame ingestion. Section 06 uses vehicle speed signal 101 because the Vehicle Signal Specification (VSS) mapping in this revision omits wheel speed signal 105 from sections 01–05.

[Default replay](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.md) records sampling decisions locally without sending data to a remote endpoint. Sections 12–14 cover the delivery library and the optional writer thread for HTTP delivery.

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
| `x: T` | Passing a variable of type `T` by value copies it if the type implements `Copy`. Otherwise, the call generally moves ownership into the function. |
| `x: &T` / `x: &mut T` | These are shared and mutable references, respectively. Find the last use of a reference to understand how long the borrow restricts access to the original value. |
| `'a` / `'_` | A named lifetime can relate the lifetimes of several references. The placeholder asks the compiler to infer a lifetime. |
| `Option<T>` / `Result<T, E>` | Distinguish absence from failure. Read `?` in the context of the enclosing return type. |
| `impl Trait` / `dyn Trait` | In a parameter, the former lets the compiler specialize the function for a concrete type. The latter denotes a trait object used behind a pointer, with method dispatch at runtime. |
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

Each excerpt shows part of a function or type at the pinned revision. Follow the source link for context. Each of the 17 sections links to a representative test and related Apollo guidance. The final sections explain how to run selected tests.

## 01. How long can a provider borrow a channel name?

Runtime / References and lifetimes / `&str, &'a, &'static, Copy`

The wheel speed provider can borrow channel names and units during setup. What must it store to keep working after the caller drops the configuration strings?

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

Both string references must remain valid for `'a`. Because `Binding` implements `Copy`, copying a binding copies references and numbers without duplicating the string contents. `BoundSource::new` checks each input name and stores a predefined string literal as the key. The returned provider can therefore outlive the input strings.

`BearerArbiter::step` borrows `billing_cycle_id: &str` from the observation. When time is trusted and a valid cycle ID differs from the stored ID, the arbiter copies the new ID into an owned `String` for comparison on the next call.

[Signal providers](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.md) / [Stored representation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L103-L122) / [Channel checks](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L138-L169) / [Borrowed and owned strings](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L43-L66) / [Billing cycle ownership](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-bearer-arbiter/src/lib.rs#L113-L141)

Test / [bindings_check_identity_version_and_representation_before_capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L107-L149)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§1.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L57) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Could the provider store arbitrary names from a file as `&'static str`?

A string read from a file normally lives only as long as its owner. Let the provider own the names or use lifetimes to ensure the original strings remain valid for as long as the provider borrows them.

## 02. Which errors belong to a channel and which to a reading?

Runtime / Enums and pattern matching / `enum, match, Result`

A front-left wheel speed of 0 is a valid reading. A disabled sensor provides no reading. Of the variants of `Sample`, only `Reading` carries a number and accuracy information.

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

For an unregistered channel, `capture` returns `Err(RouteError::UnknownChannel)`. For a registered channel with a valid sequence number but an incorrect unit, it returns `Ok(Captured)` containing `Sample::Invalid(Fault::Unit)`. The sequence number lets the subscriber recognize a newer event and withdraw the last valid value.

In `RawResult::Reading`, the reading and its error metadata have independent decimal scales. The speed is `12500 × 10⁻³`, or 12.5 m/s, and the deviation is `3 × 10⁻¹`, or 0.3 m/s. If the reading's exponent differs from the channel configuration, the direct API reports `Fault::Scale`. File replay rejects the input before conversion.

[RUN-07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [capture](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L173-L205) / [convert](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L244-L269) / [File validation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/replay.rs#L243-L252) / [Withdrawal](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/stream.rs#L92-L106)

Test / [missing_measurements_survive_routing_but_abort_v1_before_framing](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L178-L206)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### What information would a single `None` hide?

The caller could no longer distinguish temporary unavailability, a disabled sensor and a unit error. Discarding the event entirely could leave the subscriber serving a previous reading.

## 03. How does a queued reading keep its identity?

Runtime / Moves and visibility / `move, Clone, private`

At capture time, the provider stores the source, generation, sequence number and timing information in private fields of `Captured`. External callers cannot overwrite the generation of a delayed sample after taking it out of the queue.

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

`receive` borrows the provider through `&self` and takes ownership of the sample through `item: Captured`. It checks the source, generation and channel, then moves `item.sample` into the result. The caller can no longer use the original variable.

Because `Captured` implements `Clone`, a clone made before the call can arrive later. A device could also retransmit the sample. `Subscription` compares the incoming generation and sequence number with the last position it processed for that stream to detect duplicates.

[Signal providers](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/signal-providers.md) / [Captured fields](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L81-L102) / [Building the result](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement.rs#L219-L230) / [Sequence checks](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L243-L256)

Test / [capture_identity_survives_delay_and_wrong_sessions_cannot_retag_it](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/tests.rs#L209-L246)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200)

### Will the compiler reject a generation 1 sample passed to a generation 2 provider?

Both providers have the same Rust type, so the call compiles. If the source matches but the generation differs, the receiver returns `WrongGeneration` at runtime.

## 04. Why can a reading expire just 20 ms after arrival?

Platform / Checked arithmetic and error propagation / `checked_add, ok_or, ?, map_err`

The gateway receives the value at 80 ms and the subscriber reads it at 100 ms. Only 20 ms have elapsed since receipt. Measurement may have preceded receipt by up to 80 ms, so the reading is between 20 and 100 ms old. The subscriber compares the upper bound with the time to live (TTL).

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

When the current time precedes receipt, unsigned subtraction would underflow. `checked_sub` returns `None`, and `ok_or` supplies an `AgeError`. The `?` operator returns early on error. The subscriber uses `map_err` to wrap the cause in a subscription error.

The lower bound stops at 0 if subtracting clock uncertainty would make it negative. An upper bound that exceeds the integer range produces `Overflow`. When capture time is `Unknown`, the function returns `AgeError::UnknownCapture` because receipt time alone cannot establish when the measurement occurred.

[PLT-01 / 02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.md) / [Time bounds](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L19-L50) / [Uncertainty](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-os-adapters/src/clock.rs#L74-L94) / [Subscription TTL](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L125-L142)

Test / [wheel_reference_preserves_error_and_queue_delay_through_the_quality_boundary](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/provider_contract.rs#L11-L92)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### What if only the uncertainty in the current time increases to 1 ns?

The upper bound reaches 100,000,001 ns, past the 100 ms TTL. The subscription API returns `Latest::Unavailable(Unavailable::Expired)`. The subscription also distinguishes an unknown uncertainty (`None`) from a known uncertainty of 0 (`Some(0)`). The former produces `UnknownClockUncertainty`.

## 05. Why can an accepted reading still be unavailable?

Runtime / State and outcomes / `&mut self, Option, Ord, let-else`

`observe` returns the outcome of processing an input as `Ingest`. `advance` returns a `Latest` state indicating whether a value is available at the time of the read.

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

`advance(&mut self, …)` takes a mutable reference because even a read can update expiry. If recovery requires 3 good samples, the first yields `Accepted` on input and `Recovering { good: 1, required: 3 }` on read. Only `Fresh` carries a value.

The derived `Ord` implementation for `Position` compares fields in declaration order. It compares generations first and uses sequence numbers to break ties. Reordering the fields would change this ordering. `begin` updates expiry before checking for duplicates, so a repeated sample cannot extend the TTL.

[RUN-08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [Position](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L21-L26) / [Result types](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L52-L74) / [Input order](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/subscription.rs#L225-L256) / [Recovery test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/subscription.rs#L55-L95)

Test / [a_duplicate_can_arrive_after_expiry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/measurement_replay.rs#L30-L40)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Can the same event yield both `Duplicate` and `Expired`?

Yes. The subscriber ignores the duplicate input, but the previous value may already have expired. In a single output row, the replay test checks for the input reason `duplicate`, the view reason `expired` and a `null` value.

## 06. How can a caller distinguish a missing mapping from an expired value?

Signals / Nested return types / `Result<Option<T>, E>`

The outer result tells the caller whether the VSS adapter succeeded. On success, a mapping determines whether there is a data point. The point itself may still lack a reading.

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

A failed frame check yields `Err(Error::InvalidFrame)`. A valid frame with no mapping yields `Ok(None)`. Only mapped frames reach the time check, where a current time earlier than ingestion yields `Err(Error::ClockRegression)`. An expired reading produces `Ok(Some(point))`. The point retains its quality label and `point.value` is `None`.

Age starts at ingestion of the v1 frame. For signal 101, a reading of 100 m/s still projects to 360 km/h at exactly 100 ms. Another 1 ns makes it `STALE`. A reading of 101 m/s is outside the allowed range, so `INVALID` takes precedence even after expiry. Wheel speed signal 105 has no mapping.

[SIG-03 / 04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.md) / [Quality evaluation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-canonical-validate/src/quality.rs#L63-L81) / [Projection](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L159-L188) / [Unmapped signal test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L288-L315)

Test / [projection_checks_the_canonical_range_before_scaling](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-vss-adapter/src/lib.rs#L218-L232)

Apollo / [§1.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L147) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### Could the caller simplify this with `project(...).ok().flatten()`?

`ok()` discards the error by returning `None`, and `flatten()` collapses the nested options. The caller can no longer distinguish an unmapped signal from a failed check. Preserve the error if the caller must report clock regression or reject invalid input.

## 07. How can a bad last line prevent publication of the first?

Runtime / Iterators and closures / `impl Iterator, IntoIterator, FnMut`

A JSONL file has one JSON record per line. `jsonl` borrows the input bytes and skips only lines of length 0. It parses every other line, including lines containing only whitespace.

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

The `+ '_` bound ties the iterator's lifetime to its input. A call to `next()` yields `None` at the end of input and `Some(Err(e))` on a parse failure. In `prepare_v1`, `record?` propagates the error immediately. Using `filter_map(Result::ok)` here would silently skip the malformed line.

The first pass validates the records and stores normalized values in a vector. The second uses `into_iter()` to consume that vector and timestamp each record. A test can supply a `FnMut` clock closure that returns successive times or counts calls. Input errors surface before publication. An I/O failure during publication can still leave frames visible.

[SIG-02](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/signals.md) / [Preparation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L6-L38) / [Before ring creation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli.rs#L17-L42) / [Before sealing](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/cli/sealed_replay.rs#L25-L34) / [Both publishers](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/tests/wheel_speed_replay.rs#L154-L204)

Test / [no_clock_reads_until_the_whole_batch_passes](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/ingest.rs#L48-L59)

Apollo / [§1.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L281) / [§3.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L195) / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23)

### Could we timestamp each line as we parse it and publish the batch at the end?

Neither approach publishes anything if the last line is malformed. Timestamping during parsing would already have read the clock for earlier lines, violating the test requirement that no clock reads occur before the entire input passes validation.

## 08. When should a JSON decoder reject duplicate keys?

Signals / Serde deserialization / `derive`, `Visitor`, associated types

Measurement inputs use `#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]` to declare event tags and field rules. The delivery path checks arbitrary JSON objects for duplicate keys as it builds them. Rejecting an unknown field and detecting a repeated field are distinct checks.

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

`UniqueValue` wraps a JSON `Value`. Its `Deserialize<'de>` implementation delegates parsing to `UniqueVisitor`. In `type Value = Value`, the left side names the visitor's associated type and the right side names the JSON result type. A repeated key produces `A::Error` before insertion. The same checks run recursively on array elements and nested objects.

Once a map has overwritten the value of a repeated key, the map alone cannot reveal the duplicate. This check applies to the delivery parser. Inspect the measurement file reader separately before assuming it enforces the same rule.

[Measurement DTO](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/src/measurement/wire.rs#L7-L38) / [Deserialization](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L5-L45) / [Delivery policy](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L100-L109) / [Receipt validation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/receipt.rs#L85-L98) / [Delivery tests](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/tests/remote_policy.rs#L82-L103)

Test / [preserves_json_values_and_checks_each_object_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/signals/velox-contracts/src/unique_json.rs#L79-L89)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114)

### Can two objects in the same array each contain a key named `a`?

Yes. Each object gets a fresh map. The parser rejects two keys as duplicates only if they decode to the same name within one object.

## 09. How can a test substitute a different transport?

Delivery / Traits and static dispatch / `trait, &mut impl Trait`

`TelemetrySink` defines methods for sending individual events and compressed batches. The native transport and the test double both implement this trait.

[Source / crates/delivery/velox-bridge/src/lib.rs 279-284](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L279-L284)

```rust
/// A successful return acknowledges the sink's documented acceptance boundary,
/// not end-to-end delivery. A failed write can have an unknown outcome.
pub trait TelemetrySink {
    fn send_plain(&mut self, event: &GuardedEvent) -> io::Result<()>;
    fn send_batch(&mut self, batch: &CompressedBatch) -> io::Result<()>;
}
```

In `forward_to_remote`, the compiler resolves the concrete type of the generic parameter `sink: &mut impl TelemetrySink` at each call site. The test double uses `&mut` to update its call counter. The test retains ownership and can inspect the counter after the function returns.

The `Session` type in `velox-zenoh-sys` implements this trait, so `velox-bridge` needs no direct dependency on the native library. A successful `send_plain` means the implementation accepted the request at its documented boundary. Delivery to the final recipient requires separate confirmation.

[DEL-01 / 07](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.md) / [Sender](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L309-L327) / [Native implementation](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L318-L328) / [Delivery conditions](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-egress-guard/src/lib.rs#L17-L28)

Test / [rejected_key_never_reaches_sink_and_timeout_spools](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L431-L472)

Apollo / [§6.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L23) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### How can one vector hold several implementations for iteration?

For an extensible set of implementations, store trait objects in `Vec<Box<dyn TelemetrySink>>` and use dynamic dispatch. An enum can represent a fixed set. The current function receives one concrete implementation per call, so static dispatch suffices.

## 10. What happens when two consumers request the same slot?

Runtime / Resource lifetimes / `RAII, Drop, compare_exchange`

The in-process `SpmrRing` supports one producer and multiple readers. Each consumer slot tracks the next position to read. Two consumers sharing a slot would interfere with each other's progress.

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

A `Consumer<'_>` borrows the ring and cannot outlive it. Since `consumer(&self, slot)` takes a shared reference, multiple calls can request the same slot. A disallowed role yields `WrongRole`. For an allowed slot, `compare_exchange` checks and claims it in one atomic operation. An existing claim yields `LeaseHeld`.

Acquiring the handle claims the slot. Its `Drop` implementation releases the slot when the handle is dropped. This ties resource management to the handle's lifetime (RAII). `pop_frame(&mut self)` updates the loss count observed by that handle. Cross-process POSIX mappings have separate shutdown and recovery procedures.

[RUN-02 / 03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [Handles](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L191-L204) / [Release and reads](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L249-L276) / [POSIX mapping](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/posix_spmr.rs#L136-L196)

Test / [independent_consumers_and_overrun](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-shm-ipc/src/spmr_ring.rs#L284-L299)

Apollo / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### How can a method taking `&self` change state?

Atomic types expose operations that change state through a shared reference. This is an example of interior mutability. The shared reference does not grant arbitrary write access to ordinary fields.

## 11. Why create the producer and consumer handles together?

Observability / Const generics and exclusive borrows / `const N, split, Acquire, Release`

The trace ring allows one producer and one consumer. The const generic parameter `N` sets the capacity and the length of the backing array. Different capacities produce different types.

[Source / crates/observability/velox-metrics-ns/src/trace_ring.rs 39-41](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L39-L41)

```rust
pub fn split(&mut self) -> (TraceProducer<'_, N>, TraceConsumer<'_, N>) {
    (TraceProducer { ring: self }, TraceConsumer { ring: self })
}
```

`split(&mut self)` borrows the ring exclusively to create both handles. A second `split` cannot occur while either handle from the first call will be used again. Once both handles have seen their last use, the ring can be split again. `SpmrRing` checks for conflicting slot claims at runtime. Here the compiler checks for overlapping borrows.

After writing a slot, the producer stores the new `head` with `Release` ordering. The consumer loads that position with `Acquire` ordering and drains only the range it observed. The producer rejects a record when the ring is full or the time delta cannot fit in 48 bits. Both cases increment the same loss counter.

[OBS-01](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.md) / [Array and constructor](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L10-L38) / [Producer and consumer](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L43-L74) / [Thread test](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L93-L117)

Test / [full_and_wrap](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-ns/src/trace_ring.rs#L80-L91)

Apollo / [§6.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L11) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17) / [§5.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L179)

### Is the type `SpscTraceRing::<0>` illegal?

The type is valid. The constructor `new()` checks `assert!(N > 0)`. Constructing it at runtime panics. Constructing it in a context requiring constant evaluation fails to compile.

## 12. Does cloning a batch allow another send?

Delivery / Value equality and shared state / `Clone, PartialEq, Arc, AtomicBool`

Independently created batches can contain identical bytes. The original batch, its clones and its compressed representation all need to share the same record of whether delivery has been attempted.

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

`#[derive(Clone)]` uses each field's clone implementation. A `Vec` clones its elements. An `Arc` clone adds an owner of the same allocation. Each call to `AtomicBool::swap` sets the shared flag to true. Only the first caller observes that the flag was false and can claim the send attempt.

`PartialEq` compares the payload and events. `matches_batch` checks the uncompressed length and uses `Arc::ptr_eq` to verify that both representations share the same batch marker. The marker disappears when the process exits. Duplicate suppression after restart relies on the on-disk delivery journal.

[Delivery path](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.md) / [Equality and send attempts](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/lib.rs#L133-L145) / [Compressed origin](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L41-L56) / [Rejecting another batch](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/tests/preflight.rs#L356-L384)

Test / [origin_survives_cloning_but_distinguishes_repeated_observations](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-bridge/src/zstd_batch.rs#L160-L197)

Apollo / [§1.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L3) / [§3.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_03.md#L71) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Could a plain `bool` replace `origin` to make cloning cheaper?

Cloning before a send would give each clone an independent flag, allowing repeated attempts for the same batch. Keep the shared flag and measure how much payload data cloning copies before optimizing.

## 13. How does a handle control delivery finalization?

Delivery / Consuming APIs / Private fields and by-value parameters

Before sending an HTTP request, the sender calls `stage_http`. This method stages the batch and returns a delivery handle only when the caller can proceed to the next step.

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

Stop on `Err`. With `Ok(None)`, the fallback store retained the batch as unsent, so the caller must not send it. With `Ok(Some(pending))`, the primary store has a journal entry with an unknown outcome. The sender rechecks time as required by the delivery policy and validates the response if it sends the request.

`PendingDelivery` has private fields and does not implement `Clone`. Pass the handle to `acknowledge_http` after validating the response, or to `expire_http_before_send` if the clock authorization expires before sending. Both methods consume the handle by value. Dropping it without calling either method leaves the journal entry unresolved. A single-use handle cannot establish receipt validity or downstream durability.

[DEL-04 / 05 / 08](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/delivery.md) / [Handle](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L41-L60) / [Both terminal paths](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L198-L235) / [HTTP sequence](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L247-L307) / [Expiry before sending](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L112-L152)

Test / [lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/tests/delivery.rs#L71-L110)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§4.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L7)

### Can the caller resend a batch after a missing response causes an early return through `?`?

The receiver may have accepted the batch. While the journal entry remains, the sender cannot stage the same delivery ID again. Reconcile the sender's unresolved entry with the receiver's stored records.

## 14. Why can a write finish after the caller stops waiting?

Observability / Async work and type erasure / `FnOnce, Send, dyn, mpsc, oneshot`

The optional `SpoolWriter` moves ownership of the persistent queue to a dedicated thread. Callers use a separate command channel to request staging, expiry or acknowledgement. The same channel carries operations with different return types.

[Source / crates/observability/velox-metrics-exporter/src/http_sink/writer.rs 114-119](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L114-L119)

```rust
/// An admitted operation runs even if the calling future is dropped.
/// Only the operation result can authorize the next HTTP transition.
async fn apply<R: Send + 'static>(
    &self,
    work: impl FnOnce(&mut PersistentTelemetryQueue) -> io::Result<R> + Send + 'static,
) -> io::Result<R> {
```

The worker can invoke a job passed as `impl FnOnce` at most once. The type `R` represents a successful result. The command channel carries `Box<dyn FnOnce(&mut PersistentTelemetryQueue) + Send>`. Each closure returns its result through its own `oneshot` channel, so the command channel's type does not mention `R`. This is how the example erases the result type. The `'static` bound prevents jobs from holding short-lived borrows.

Cancellation while waiting for a channel slot prevents admission. Once `permit.send` completes, the job runs even if the caller stops waiting for a reply. `shutdown(self)` closes admission, drains accepted commands and returns the persistent queue. Channel capacity limits the number of queued commands, but callers can still retain more data outside the channel than the queued commands account for.

[ADR 0005](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/decisions/0005-spool-writer.md) / [Command type](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L15-L17) / [Moving the queue](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L60-L89) / [Admission and shutdown](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L120-L161) / [Storage modes](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L189-L203)

Test / [cancellation_on_either_side_of_admission_and_shutdown](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink/writer.rs#L216-L248)

Apollo / [§6.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L47) / [§6.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_06.md#L104) / [§9.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L17)

### A running job adds 1 and a queued job adds 10. The caller abandons both replies and cancels a third job waiting for admission. What is the final value?

The test starts at 0. Both admitted jobs finish, giving 11. The writer counts 2 abandoned replies. The third job never runs.

## 15. How does the loader accept only verified bytes?

Runtime / Validated types and conditional compilation / `pub(crate), cfg, unsafe`

`reload_aot` replaces a WebAssembly (Wasm) module compiled ahead of time (AOT). Its parameter type is `&VerifiedAot`, so callers cannot pass a raw byte array directly.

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

`verify_aot` takes ownership of the byte vector. It checks the size, digest, compiler version, target, configuration, revision and signature before returning a verified value. Only code inside the crate can call the method that borrows the bytes. The loader checks that the revision exceeds the active one. The caller chooses which compiler public key to trust.

`#[cfg(feature = "aot")]` controls whether the loader is compiled. The Wasm host crate enables both just-in-time (JIT) and ahead-of-time (AOT) compilation support by default. Native Zenoh integration requires a separate `ffi` feature. When reading `unsafe` code in shared memory, Wasm or Zenoh, check the preconditions of each call and the lifetimes of its resources.

[RUN-04](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/runtime.md) / [Verifier](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/aot.rs#L50-L75) / [Loader preconditions](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L253-L266) / [Default features](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-runtime/Cargo.toml#L6-L9) / [Native session](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-zenoh-sys/src/lib.rs#L128-L156) / [Failed replacement](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L355-L365)

Test / [signed_native_artifact_and_tamper_rejection](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/runtime/velox-wasm-host/src/pooled_host.rs#L423-L448)

Apollo / [§7.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_07.md#L200) / [§8.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_08.md#L14) / [§9.2](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_09.md#L42)

### Is this a generic typestate implementation?

This example represents successful verification with a distinct type. Generic typestate uses a type parameter on the same generic structure to distinguish states. Both approaches express the next function's preconditions through its parameter types.

## 16. Which candidate failed the compatibility check?

Platform / Structured errors / `Result<T, E>, struct, enum, PartialEq`

When compatibility validation fails, the caller needs to know whether the problem concerns the update or rollback candidate. The caller also needs the affected component, when known, and the reason for rejection.

[Source / crates/platform/velox-ota-audit/src/compatibility_report.rs 100-105](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L100-L105)

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rejected {
    pub side: Side,
    pub component: Option<Component>,
    pub reason: Reason,
}
```

`dry_run` takes two `Candidate` values. Each candidate borrows slices of expected artifacts and signed metadata. The update candidate must pass validation before the rollback candidate is checked. At each validation step, `?` returns immediately on the first error. Once both candidates pass, the function compares versions by component.

`Rejected` records the affected side as `Side` and the reason as `Reason`. If no single component can be identified, the result has `component: None`. With `PartialEq`, tests can compare the entire error. Compare this with `SinkError::Rejected(String)`, which stores a string at the pinned revision. Even a successful compatibility report leaves external verification at `Hold`. Installation requires a separate decision.

[PLT-06](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/platform.md) / [Reasons](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L69-L98) / [Both directions](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report.rs#L127-L170) / [HTTP error for comparison](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/http_sink.rs#L27-L34)

Test / [rejects_incompatible_target_and_rollback_independently](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/platform/velox-ota-audit/src/compatibility_report/tests.rs#L100-L131)

Apollo / [§4.3](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L54) / [§4.6](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L130) / [§5.4](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L279)

### Which regression could an `is_err()` assertion miss?

A test could pass even if the function attributed a rollback dependency error to the update candidate. Compare the side, component and incompatible dependency to catch that mistake.

## 17. Where does an unsaved interval wait for a retry?

Observability / Error propagation and state updates / `if let`, borrowing and `?`

If the previous interval failed to persist, `MetricsExporter::tick` retries that record first. If the retry fails, the function returns before taking a new histogram snapshot or draining trace samples from the ring.

[Source / crates/observability/velox-metrics-exporter/src/lib.rs 47-51](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L47-L51)

```rust
if let Some((class, event, sync)) = &self.pending {
    spool.append_record(*class, event, Some(*sync))?;
    self.pending = None;
}
let snap = hist.take_snapshot("rt_decode");
```

Matching on `&self.pending` borrows the event. If the write fails, `?` returns the error before `pending = None` runs. The next call on the same instance can retry the event.

The exporter also wraps each new interval record in `Some` before attempting the write. That pending state lives in memory and disappears on process exit. Unlike the on-disk journal used for HTTP reconciliation, it provides no recovery guarantee across restarts.

[OBS-03](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/docs/design/observability.md) / [Write order](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L39-L71) / [HTTP journal](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/delivery/velox-spool/src/delivery.rs#L191-L215)

Test / [failed_spool_write_retains_interval_for_retry](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/crates/observability/velox-metrics-exporter/src/lib.rs#L79-L106)

Apollo / [§1.8](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_01.md#L568) / [§4.5](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_04.md#L114) / [§5.1](https://github.com/apollographql/rust-best-practices/blob/0727a45244caa460be11d2c446e9b79a518bd8c4/book/chapter_05.md#L8)

### What if we called `self.pending.take()` just before `append_record(...)?`?

The field is already empty when the error propagates. Unless the exporter restores the value, there is no record to retry on the next call. Borrowing the record for the write and clearing the field only on success avoids this loss.

## Run selected tests

Run these commands from the repository root on Linux with 64-bit atomic support and the pinned Rust toolchain. Inspect a valid input and its result, then read the failure cases in the same module.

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

This guide follows [Velox 2c4e7d46](https://github.com/brody-0125/velox/tree/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8) / [Apollo 0727a452](https://github.com/apollographql/rust-best-practices/tree/0727a45244caa460be11d2c446e9b79a518bd8c4) / [Rust 1.100.1](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/rust-toolchain.toml) / Edition 2021. The survey compared implementations, callers and tests across 109 Rust files in [15 workspace packages](https://github.com/brody-0125/velox/blob/2c4e7d463c5536beb4fffa8e87a020a637f3f2d8/Cargo.toml). The 76 files under `src` include inline tests and test modules. The rest comprise 20 integration test files, 11 examples, 1 benchmark and 1 build script. Another 7 experimental and helper files outside the workspace were excluded.

[CI for that revision](https://github.com/brody-0125/velox/actions/runs/52494613238) completed 4 jobs successfully. The [workspace log](https://github.com/brody-0125/velox/actions/runs/52494613238/job/162401061682) records 210 passing, 0 failing and 8 ignored tests in the default `cargo test` step. A separate AOT process test passed later. The default run executed 0 doctests across 15 libraries. All 17 representative tests in this guide passed in the default run. These counts describe that commit only.
