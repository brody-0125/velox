use serde_json::json;
use std::{
    io,
    num::NonZeroU32,
    thread,
    time::{Duration, Instant},
};
use velox_bridge::{
    local_access::{
        AccessError, AssertedPrincipal, AuditOutcome, AuditRecord, CallerRole, Interface,
        LocalServiceGate, Operation, ProviderRole, Role, ServiceDescriptor,
    },
    local_transport::{
        AdmissionError, LaneLimits, LocalAdapterConfig, LoopbackObserver, SendOutcome, TraceId,
        TransportConfig, TransportEvent,
    },
    EventPriority::{self, CriticalAudit, NormalTelemetry},
    GuardedEvent,
};

const TELEMETRY: Role = Role::Caller(CallerRole::TelemetryProducer);
const AUDIT: Role = Role::Caller(CallerRole::AuditProducer);
const OBSERVER: Role = Role::Caller(CallerRole::Observer);
const TELEMETRY_SINK: Role = Role::Provider(ProviderRole::TelemetrySink);
const AUDIT_SINK: Role = Role::Provider(ProviderRole::AuditSink);

fn id(id: u32) -> NonZeroU32 {
    NonZeroU32::new(id).unwrap()
}

fn claim(id_: u32, role: Role) -> AssertedPrincipal {
    AssertedPrincipal { id: id(id_), role }
}

fn event(priority: EventPriority, tag: u8) -> TransportEvent {
    let key = match priority {
        NormalTelemetry => "telemetry/sample",
        CriticalAudit => "audit/sample",
    };
    with_key(key, priority, tag)
}

fn with_key(key: &str, priority: EventPriority, tag: u8) -> TransportEvent {
    let payload = json!({
        "transport_mode": "listen_only",
        "privacy": {"scrubbed": true},
        "time": {"time_trusted": false},
        "value": 12
    });
    let guarded = GuardedEvent::new(
        key,
        &velox_bridge::encode_envelope(&payload).unwrap(),
        priority,
    )
    .unwrap();
    TransportEvent::new(guarded, TraceId::new([tag; 16]).unwrap()).unwrap()
}

fn configuration(adapter: LocalAdapterConfig) -> TransportConfig {
    let limits = LaneLimits {
        queue_slots: 1,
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

fn gate(adapter: LocalAdapterConfig) -> LocalServiceGate {
    LocalServiceGate::open(
        configuration(adapter),
        [
            (id(1), TELEMETRY),
            (id(2), AUDIT),
            (id(3), OBSERVER),
            (id(4), TELEMETRY_SINK),
            (id(5), AUDIT_SINK),
        ],
    )
    .unwrap()
}

#[test]
fn registry_requires_matching_provider_and_checks_roles_before_availability() {
    let mut bus = gate(LocalAdapterConfig::Memory { slots: 2 });
    use Interface::{Audit, Telemetry};
    assert_eq!(
        bus.discover(claim(3, OBSERVER), Telemetry),
        Err(AccessError::Unregistered)
    );
    assert_eq!(
        bus.discover(claim(1, TELEMETRY), Audit),
        Err(AccessError::Denied)
    );
    assert_eq!(
        bus.register(claim(999, TELEMETRY_SINK), Telemetry),
        Err(AccessError::Denied)
    );
    assert_eq!(
        bus.register(claim(1, TELEMETRY_SINK), Telemetry),
        Err(AccessError::Denied)
    );
    assert_eq!(
        bus.register(claim(4, TELEMETRY_SINK), Audit),
        Err(AccessError::Denied)
    );
    assert_eq!(
        bus.register(claim(1, TELEMETRY), Telemetry),
        Err(AccessError::Denied)
    );
    bus.register(claim(4, TELEMETRY_SINK), Telemetry).unwrap();
    assert_eq!(
        bus.register(claim(4, TELEMETRY_SINK), Telemetry),
        Err(AccessError::AlreadyRegistered)
    );
    for caller in [claim(1, TELEMETRY), claim(3, OBSERVER)] {
        assert_eq!(
            bus.discover(caller, Telemetry),
            Ok(ServiceDescriptor {
                interface: Telemetry,
                provider_role: ProviderRole::TelemetrySink,
            })
        );
    }
    bus.register(claim(5, AUDIT_SINK), Audit).unwrap();
    assert_eq!(
        bus.discover(claim(2, AUDIT), Audit),
        Ok(ServiceDescriptor {
            interface: Audit,
            provider_role: ProviderRole::AuditSink,
        })
    );
    assert_eq!(
        bus.discover(claim(4, TELEMETRY_SINK), Telemetry),
        Err(AccessError::Denied)
    );
}

#[test]
fn publish_derives_interface_and_denial_cannot_submit_or_advance_time() {
    let mut bus = gate(LocalAdapterConfig::Memory { slots: 2 });
    let normal = event(NormalTelemetry, 1);
    let audit = event(CriticalAudit, 2);
    assert_eq!(
        bus.publish(claim(1, TELEMETRY), normal.clone(), 100),
        Err(AccessError::Unregistered)
    );
    bus.register(claim(4, TELEMETRY_SINK), Interface::Telemetry)
        .unwrap();
    bus.register(claim(5, AUDIT_SINK), Interface::Audit)
        .unwrap();
    for (caller, item) in [
        (claim(1, TELEMETRY), audit.clone()),
        (claim(2, AUDIT), normal.clone()),
        (claim(3, OBSERVER), normal.clone()),
        (claim(1, AUDIT), audit.clone()),
        (claim(999, TELEMETRY), normal.clone()),
        (claim(4, TELEMETRY_SINK), normal.clone()),
    ] {
        assert_eq!(bus.publish(caller, item, 100), Err(AccessError::Denied));
    }
    assert_eq!(bus.poll(0).unwrap(), None);
    bus.publish(claim(1, TELEMETRY), normal.clone(), 1).unwrap();
    assert_eq!(
        bus.publish(claim(1, TELEMETRY), normal.clone(), 1),
        Err(AccessError::Admission(AdmissionError::QueueFull))
    );
    assert_eq!(
        bus.audit_records().last().unwrap().outcome,
        AuditOutcome::AdmissionRejected
    );
    bus.publish(claim(2, AUDIT), audit.clone(), 1).unwrap();
    for expected in [audit, normal] {
        let receipt = bus.poll(2).unwrap().unwrap();
        assert_eq!(receipt.outcome, SendOutcome::AdapterAccepted);
        assert_eq!(receipt.trace_id, expected.trace_id());
        assert_eq!(bus.take_memory_event(), Some(expected));
    }
    assert_eq!(bus.poll(2).unwrap(), None);
}

#[test]
fn namespace_mismatch_is_denied_before_discovery_or_clock_update() {
    let mut bus = gate(LocalAdapterConfig::Memory { slots: 2 });
    for (caller, priority, key, interface) in [
        (
            claim(1, TELEMETRY),
            NormalTelemetry,
            "audit.health",
            Interface::Telemetry,
        ),
        (
            claim(2, AUDIT),
            CriticalAudit,
            "telemetry/sample",
            Interface::Audit,
        ),
    ] {
        let item = with_key(key, priority, 1);
        assert_eq!(
            bus.publish(caller, item.clone(), 500),
            Err(AccessError::Denied)
        );
        assert_eq!(
            bus.audit_records().last().unwrap().outcome,
            AuditOutcome::Denied
        );
        let provider = match interface {
            Interface::Telemetry => claim(4, TELEMETRY_SINK),
            Interface::Audit => claim(5, AUDIT_SINK),
        };
        bus.register(provider, interface).unwrap();
        assert_eq!(bus.publish(caller, item, 500), Err(AccessError::Denied));
        assert_eq!(bus.poll(1).unwrap(), None);
        let allowed = event(priority, 2);
        bus.publish(caller, allowed.clone(), 1).unwrap();
        assert_eq!(
            bus.poll(1).unwrap().unwrap().outcome,
            SendOutcome::AdapterAccepted
        );
        assert_eq!(bus.take_memory_event(), Some(allowed));
    }
}

#[test]
fn empty_policy_denies_and_duplicate_principals_fail_closed() {
    let config = configuration(LocalAdapterConfig::Memory { slots: 1 });
    let mut empty = LocalServiceGate::open(config, []).unwrap();
    assert_eq!(
        empty.register(claim(4, TELEMETRY_SINK), Interface::Telemetry),
        Err(AccessError::Denied)
    );
    for duplicate in [TELEMETRY, AUDIT] {
        assert_eq!(
            LocalServiceGate::open(config, [(id(1), TELEMETRY), (id(1), duplicate)])
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

#[test]
fn audit_retains_only_bounded_typed_outcomes() {
    let mut bus = gate(LocalAdapterConfig::Memory { slots: 1 });
    bus.register(claim(4, TELEMETRY_SINK), Interface::Telemetry)
        .unwrap();
    for _ in 0..129 {
        assert_eq!(
            bus.publish(claim(694_238, TELEMETRY), event(NormalTelemetry, 123), 0),
            Err(AccessError::Denied)
        );
    }
    let expected = AuditRecord {
        operation: Operation::Publish,
        interface: Interface::Telemetry,
        outcome: AuditOutcome::Denied,
    };
    assert_eq!(bus.audit_records().len(), 128);
    assert!(bus.audit_records().all(|record| *record == expected));
    assert_eq!(
        format!("{expected:?}"),
        "AuditRecord { interface: Telemetry, operation: Publish, outcome: Denied }"
    );
}

#[test]
fn allowed_publish_reaches_only_configured_loopback_and_denied_publish_does_not() {
    let observer = LoopbackObserver::bind().unwrap();
    let mut bus = gate(LocalAdapterConfig::UdpLoopback {
        peer: observer.address().unwrap(),
    });
    bus.register(claim(4, TELEMETRY_SINK), Interface::Telemetry)
        .unwrap();
    let item = event(NormalTelemetry, 3);
    assert_eq!(
        bus.publish(claim(3, OBSERVER), item.clone(), 1),
        Err(AccessError::Denied)
    );
    assert_eq!(bus.poll(1).unwrap(), None);
    assert_eq!(observer.try_receive().unwrap(), None);
    bus.publish(claim(1, TELEMETRY), item.clone(), 1).unwrap();
    assert_eq!(
        bus.poll(2).unwrap().unwrap().outcome,
        SendOutcome::AdapterAccepted
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(received) = observer.try_receive().unwrap() {
            assert_eq!(received, item);
            break;
        }
        assert!(
            Instant::now() < deadline,
            "local observer did not receive allowed item"
        );
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(observer.try_receive().unwrap(), None);
}
