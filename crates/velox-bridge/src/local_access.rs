//! Process-local authorization for the synthetic guarded transport.
//!
//! Principal IDs and role assertions are laboratory inputs, not OS identities.

use crate::{
    local_transport::{
        AdmissionError, ClockRegression, LocalTransport, Receipt, TransportConfig, TransportEvent,
    },
    EventPriority,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    num::NonZeroU32,
};
use velox_egress_guard::Namespace;

const AUDIT_CAPACITY: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallerRole {
    TelemetryProducer,
    AuditProducer,
    Observer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderRole {
    TelemetrySink,
    AuditSink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Caller(CallerRole),
    Provider(ProviderRole),
}

/// An identity asserted by the local laboratory harness. No authentication is performed.
#[derive(Clone, Copy)]
pub struct AssertedPrincipal {
    pub id: NonZeroU32,
    pub role: Role,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interface {
    Telemetry,
    Audit,
}

impl Interface {
    fn namespace(self) -> Namespace {
        match self {
            Self::Telemetry => Namespace::Telemetry,
            Self::Audit => Namespace::Audit,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Telemetry => 0,
            Self::Audit => 1,
        }
    }

    fn provider(self) -> ProviderRole {
        match self {
            Self::Telemetry => ProviderRole::TelemetrySink,
            Self::Audit => ProviderRole::AuditSink,
        }
    }

    fn producer(self) -> CallerRole {
        match self {
            Self::Telemetry => CallerRole::TelemetryProducer,
            Self::Audit => CallerRole::AuditProducer,
        }
    }
}

impl From<EventPriority> for Interface {
    fn from(priority: EventPriority) -> Self {
        match priority {
            EventPriority::NormalTelemetry => Self::Telemetry,
            EventPriority::CriticalAudit => Self::Audit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Register,
    Discover,
    Publish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceDescriptor {
    pub interface: Interface,
    pub provider_role: ProviderRole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessError {
    Denied,
    Unregistered,
    AlreadyRegistered,
    Admission(AdmissionError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditOutcome {
    Accepted,
    Denied,
    Unregistered,
    AlreadyRegistered,
    AdmissionRejected,
}

/// Uses fixed vocabulary only: no principal, claim, endpoint, trace, key or data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditRecord {
    pub interface: Interface,
    pub operation: Operation,
    pub outcome: AuditOutcome,
}

/// One registry and transport owned by a trusted in-process laboratory harness.
///
/// Registry entries and recent audit records are volatile. This wrapper does not
/// authenticate loopback peers or authorize other transport API entry points.
pub struct LocalServiceGate {
    principals: BTreeMap<NonZeroU32, Role>,
    services: [Option<ServiceDescriptor>; 2],
    audit: VecDeque<AuditRecord>,
    transport: LocalTransport,
}

impl LocalServiceGate {
    /// Provision the exact principal-to-role bindings from the harness, not from a request.
    /// Duplicate IDs fail before a transport is opened.
    pub fn open(
        config: TransportConfig,
        principals: impl IntoIterator<Item = (NonZeroU32, Role)>,
    ) -> io::Result<Self> {
        let mut bindings = BTreeMap::new();
        for (id, role) in principals {
            if bindings.insert(id, role).is_some() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
        }
        Ok(Self {
            principals: bindings,
            services: [None; 2],
            audit: VecDeque::with_capacity(AUDIT_CAPACITY),
            transport: LocalTransport::open(config)?,
        })
    }

    fn authorize(
        &self,
        principal: AssertedPrincipal,
        interface: Interface,
        operation: Operation,
    ) -> Result<(), AccessError> {
        if self.principals.get(&principal.id) != Some(&principal.role) {
            return Err(AccessError::Denied);
        }
        let allowed = match (operation, principal.role) {
            (Operation::Register, Role::Provider(role)) => role == interface.provider(),
            (Operation::Discover, Role::Caller(CallerRole::Observer)) => true,
            (Operation::Discover | Operation::Publish, Role::Caller(role)) => {
                role == interface.producer()
            }
            _ => false,
        };
        if allowed {
            Ok(())
        } else {
            Err(AccessError::Denied)
        }
    }

    fn service(&self, interface: Interface) -> Result<ServiceDescriptor, AccessError> {
        self.services[interface.index()].ok_or(AccessError::Unregistered)
    }

    fn record<T>(
        &mut self,
        interface: Interface,
        operation: Operation,
        result: Result<T, AccessError>,
    ) -> Result<T, AccessError> {
        let outcome = match &result {
            Ok(_) => AuditOutcome::Accepted,
            Err(AccessError::Denied) => AuditOutcome::Denied,
            Err(AccessError::Unregistered) => AuditOutcome::Unregistered,
            Err(AccessError::AlreadyRegistered) => AuditOutcome::AlreadyRegistered,
            Err(AccessError::Admission(_)) => AuditOutcome::AdmissionRejected,
        };
        if self.audit.len() == AUDIT_CAPACITY {
            self.audit.pop_front();
        }
        self.audit.push_back(AuditRecord {
            interface,
            operation,
            outcome,
        });
        result
    }

    pub fn register(
        &mut self,
        provider: AssertedPrincipal,
        interface: Interface,
    ) -> Result<(), AccessError> {
        let result = self
            .authorize(provider, interface, Operation::Register)
            .and_then(|()| {
                let registered = &mut self.services[interface.index()];
                if registered.is_some() {
                    return Err(AccessError::AlreadyRegistered);
                }
                *registered = Some(ServiceDescriptor {
                    interface,
                    provider_role: interface.provider(),
                });
                Ok(())
            });
        self.record(interface, Operation::Register, result)
    }

    pub fn discover(
        &mut self,
        caller: AssertedPrincipal,
        interface: Interface,
    ) -> Result<ServiceDescriptor, AccessError> {
        let result = self
            .authorize(caller, interface, Operation::Discover)
            .and_then(|()| self.service(interface));
        self.record(interface, Operation::Discover, result)
    }

    /// Require the subject to match the priority-selected interface before discovery.
    /// Success means queue admission only, not downstream delivery.
    pub fn publish(
        &mut self,
        caller: AssertedPrincipal,
        event: TransportEvent,
        now_ms: u64,
    ) -> Result<(), AccessError> {
        let interface = Interface::from(event.event().priority());
        if event.event().facts.namespace != interface.namespace() {
            return self.record(interface, Operation::Publish, Err(AccessError::Denied));
        }
        let result = self
            .authorize(caller, interface, Operation::Publish)
            .and_then(|()| self.service(interface))
            .and_then(|_| {
                self.transport
                    .submit(event, now_ms)
                    .map_err(AccessError::Admission)
            });
        self.record(interface, Operation::Publish, result)
    }

    /// Trusted harness operation; not exposed as a caller request.
    pub fn poll(&mut self, now_ms: u64) -> Result<Option<Receipt>, ClockRegression> {
        self.transport.poll(now_ms)
    }

    /// Trusted harness operation; not exposed as a caller request.
    pub fn take_memory_event(&mut self) -> Option<TransportEvent> {
        self.transport.take_memory_event()
    }

    /// Return at most 128 records, oldest first, for the trusted harness.
    pub fn audit_records(&self) -> impl ExactSizeIterator<Item = &AuditRecord> {
        self.audit.iter()
    }
}
