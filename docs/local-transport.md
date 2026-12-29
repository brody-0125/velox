# Verify local transport admission

English / [한국어](local-transport.ko.md)

The opt-in `velox_bridge::local_transport` module routes guarded, read-only
events to an in-memory adapter or an IPv4 UDP loopback observer. Both adapters
accept the same event type. The existing bridge, Zenoh, and OTLP paths are
unchanged.

## Select an adapter and submit an event

Use `TransportConfig` to choose `LocalAdapterConfig::Memory` with a bounded
number of receive slots, or `UdpLoopback` with a nonzero port on
`127.0.0.1`. For the latter, create a `LoopbackObserver` and use its address
as the peer. Other destinations are rejected before a socket is opened.

Construct a `GuardedEvent` with the [local staging checks](guarded-egress.md). Wrap it in a
`TransportEvent` with a nonzero 16-byte trace ID. The wrapper preserves the
guarded payload bytes, key, and priority. Both adapters require a key of
at most 256 bytes and an encoded event of at most 1,200 bytes. The UDP
observer checks the received framing and reapplies the existing egress guard.
The trace ID correlates events and receipts; it does not authenticate them.

Call `submit` with monotonic milliseconds to enqueue an event. Call `poll`
with time from the same clock to examine at most one event. Backward clock
readings fail without enqueuing or dequeuing. Use `take_memory_event` or
`LoopbackObserver::try_receive` to see what the corresponding local
adapter received.

## Interpret limits and receipts

Each priority class has its own queue slot limit and fixed-window admission
byte budget. The budget includes the transport framing, key, and payload bytes,
not UDP or IP headers. It resets when the monotonic clock crosses a window
boundary. Sending, failing, or expiring a queued event does not refund
admission bytes. This limits admission per window, not transmission rate;
adjacent windows can admit back-to-back bursts.

Polling examines critical events first and preserves FIFO within each class.
Sustained critical traffic may delay normal events. A shared adapter can
still reject a critical event when full. Expiry is checked when polling,
including at the exact maximum queue age. There is no background drain.

| Outcome | Meaning |
| --- | --- |
| `AdapterAccepted` | The memory adapter stored the event, or the OS accepted the UDP datagram. This is not a downstream acknowledgment. |
| `AdapterFailed` | The adapter returned an error. No automatic retry occurs. |
| `QueueExpired` | The event reached its maximum queue age and was discarded without an adapter call. |

Per-class counters report admitted event and framing bytes, queued events,
queue-full and rate-limit rejections, expiry, adapter acceptance, and adapter
errors. Receipts carry the original trace ID without using it as a metric
label.

## Run the local tests

From the workspace root, after fetching locked dependencies, run:

```sh
cargo test --locked --offline -p velox-bridge --test local_transport
```

The integration tests use synthetic data, including a real ephemeral loopback
socket. They check equivalent event receipt, priority and admission bounds,
expiry, failure, and trace preservation. The UDP adapter does not guarantee
arrival, order, persistence, or exactly-once processing. This module does not
load deployment configuration, replace native Zenoh, or establish production
QoS or hardware behavior.
