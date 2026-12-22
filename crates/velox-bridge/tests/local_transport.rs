use serde_json::json;
use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
    thread,
    time::{Duration, Instant},
};
use velox_bridge::{
    local_transport::{
        AdmissionError, ClockRegression, LaneLimits, LocalAdapterConfig, LocalTransport,
        LoopbackObserver, SendOutcome, TraceId, TransportConfig, TransportEvent,
    },
    EventPriority::{self, CriticalAudit, NormalTelemetry},
    GuardedEvent,
};

fn envelope() -> serde_json::Value {
    json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},"time":{"time_trusted":false},
        "checksum_sha256":"a".repeat(64),"value":12})
}

fn event(priority: EventPriority, id: u8) -> TransportEvent {
    let payload = serde_json::to_vec(&envelope()).unwrap();
    let guarded = GuardedEvent::new("telemetry/sample", &payload, priority).unwrap();
    TransportEvent::new(guarded, TraceId::new([id; 16]).unwrap()).unwrap()
}

fn config(adapter: LocalAdapterConfig) -> TransportConfig {
    let limits = LaneLimits {
        queue_slots: 2,
        bytes_per_window: 4_800,
    };
    TransportConfig {
        adapter,
        normal: limits,
        critical: limits,
        window_ms: 100,
        max_queue_age_ms: 50,
    }
}

#[test]
fn equivalent_event_via_memory_and_actual_loopback() {
    let observer = LoopbackObserver::bind().unwrap();
    let mut memory = LocalTransport::open(config(LocalAdapterConfig::Memory { slots: 2 })).unwrap();
    let mut udp = LocalTransport::open(config(LocalAdapterConfig::UdpLoopback {
        peer: observer.address().unwrap(),
    }))
    .unwrap();
    assert_eq!(observer.try_receive().unwrap(), None);
    let item = event(CriticalAudit, 9);
    for transport in [&mut memory, &mut udp] {
        transport.submit(item.clone(), 5).unwrap();
        let receipt = transport.poll(6).unwrap().unwrap();
        assert_eq!(receipt.outcome, SendOutcome::AdapterAccepted);
        assert_eq!(receipt.trace_id, item.trace_id());
        assert_eq!(receipt.priority, CriticalAudit);
    }
    assert_eq!(memory.take_memory_event(), Some(item.clone()));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(received) = observer.try_receive().unwrap() {
            assert_eq!(received, item);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "loopback did not receive the event"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn priority_has_separate_admission_budget_and_fifo() {
    let mut c = config(LocalAdapterConfig::Memory { slots: 4 });
    c.normal.queue_slots = 1;
    let mut t = LocalTransport::open(c).unwrap();
    let n = event(NormalTelemetry, 1);
    let a = event(CriticalAudit, 2);
    let b = event(CriticalAudit, 3);
    t.submit(n.clone(), 0).unwrap();
    assert_eq!(t.submit(n.clone(), 0), Err(AdmissionError::QueueFull));
    t.submit(a.clone(), 0).unwrap();
    t.submit(b.clone(), 0).unwrap();
    for expected in [a, b, n] {
        assert_eq!(t.poll(1).unwrap().unwrap().trace_id, expected.trace_id());
        assert_eq!(t.take_memory_event(), Some(expected));
    }
    assert_eq!(t.metrics(NormalTelemetry).full, 1);
    assert_eq!(t.metrics(CriticalAudit).adapter_accepted, 2);
    assert_eq!(t.metrics(CriticalAudit).queued, 0);
}

#[test]
fn admission_uses_encoded_bytes_per_class_and_does_not_refund_on_send() {
    let item = event(NormalTelemetry, 4);
    let critical = event(CriticalAudit, 5);
    let mut c = config(LocalAdapterConfig::Memory { slots: 4 });
    c.normal.bytes_per_window = item.encoded_len();
    c.critical.bytes_per_window = critical.encoded_len();
    let mut t = LocalTransport::open(c).unwrap();
    t.submit(item.clone(), 90).unwrap();
    t.poll(91).unwrap();
    assert_eq!(t.submit(item.clone(), 99), Err(AdmissionError::RateLimited));
    t.submit(critical.clone(), 99).unwrap();
    assert_eq!(t.submit(critical, 99), Err(AdmissionError::RateLimited));
    t.submit(item.clone(), 100).unwrap();
    assert_eq!(
        t.metrics(NormalTelemetry).admitted_wire_bytes,
        2 * item.encoded_len() as u64
    );
    assert_eq!(t.metrics(NormalTelemetry).rate_limited, 1);
    assert_eq!(t.metrics(CriticalAudit).rate_limited, 1);
}

#[test]
fn clock_regression_does_not_dequeue_and_expiry_is_explicit() {
    let mut t = LocalTransport::open(config(LocalAdapterConfig::Memory { slots: 2 })).unwrap();
    let item = event(NormalTelemetry, 6);
    t.submit(item.clone(), 50).unwrap();
    assert_eq!(t.poll(49), Err(ClockRegression));
    assert_eq!(
        t.submit(item.clone(), 49),
        Err(AdmissionError::ClockRegression)
    );
    assert_eq!(t.metrics(NormalTelemetry).queued, 1);
    let receipt = t.poll(100).unwrap().unwrap();
    assert_eq!(receipt.outcome, SendOutcome::QueueExpired);
    assert_eq!(receipt.trace_id, item.trace_id());
    assert_eq!(t.take_memory_event(), None);
    assert_eq!(t.metrics(NormalTelemetry).expired, 1);
    assert_eq!(t.metrics(NormalTelemetry).adapter_accepted, 0);
}

#[test]
fn adapter_full_is_a_failed_attempt_not_an_ack_or_retry() {
    let mut t = LocalTransport::open(config(LocalAdapterConfig::Memory { slots: 1 })).unwrap();
    let a = event(NormalTelemetry, 7);
    let b = event(NormalTelemetry, 8);
    t.submit(a.clone(), 1).unwrap();
    t.submit(b.clone(), 1).unwrap();
    assert_eq!(
        t.poll(2).unwrap().unwrap().outcome,
        SendOutcome::AdapterAccepted
    );
    let receipt = t.poll(2).unwrap().unwrap();
    assert_eq!(receipt.trace_id, b.trace_id());
    assert_eq!(
        receipt.outcome,
        SendOutcome::AdapterFailed(io::ErrorKind::WouldBlock)
    );
    assert_eq!(t.take_memory_event(), Some(a));
    assert_eq!(t.poll(3).unwrap(), None);
    assert_eq!(t.metrics(NormalTelemetry).adapter_errors, 1);
}

#[test]
fn configuration_and_typed_packet_reject_outside_lab_limits() {
    for peer in [
        SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 1234),
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
    ] {
        let c = config(LocalAdapterConfig::UdpLoopback { peer });
        assert_eq!(
            LocalTransport::open(c).err().unwrap().kind(),
            io::ErrorKind::InvalidInput
        );
    }
    let mut c = config(LocalAdapterConfig::Memory { slots: 1 });
    c.normal.queue_slots = 1025;
    assert_eq!(
        LocalTransport::open(c).err().unwrap().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(TraceId::new([0; 16]), None);
    let mut value = envelope();
    value["padding"] = json!("x".repeat(1_200));
    let guarded = GuardedEvent::new(
        "telemetry/sample",
        &serde_json::to_vec(&value).unwrap(),
        NormalTelemetry,
    )
    .unwrap();
    assert!(TransportEvent::new(guarded, TraceId::new([1; 16]).unwrap()).is_err());
    assert!(GuardedEvent::new("raw_can/sample", b"{}", NormalTelemetry).is_err());
}
