//! Bounded, opt-in transport for guarded laboratory observations.
use crate::{EventPriority, GuardedEvent};
use std::{
    collections::VecDeque,
    io,
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
};

const MAGIC: &[u8; 4] = b"VLT1";
const HEADER: usize = 23;
const MAX_KEY: usize = 256;
pub const MAX_DATAGRAM: usize = 1200;
const MAX_QUEUE: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TraceId([u8; 16]);

impl TraceId {
    pub fn new(bytes: [u8; 16]) -> Option<Self> {
        (bytes != [0; 16]).then_some(Self(bytes))
    }

    pub fn bytes(self) -> [u8; 16] {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidPacket;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportEvent {
    event: GuardedEvent,
    trace_id: TraceId,
}

impl TransportEvent {
    pub fn new(event: GuardedEvent, trace_id: TraceId) -> Result<Self, InvalidPacket> {
        if event.key().len() > MAX_KEY
            || HEADER + event.key().len() + event.payload().len() > MAX_DATAGRAM
        {
            return Err(InvalidPacket);
        }
        Ok(Self { event, trace_id })
    }

    pub fn event(&self) -> &GuardedEvent {
        &self.event
    }

    pub fn trace_id(&self) -> TraceId {
        self.trace_id
    }

    pub fn encoded_len(&self) -> usize {
        HEADER + self.event.key().len() + self.event.payload().len()
    }

    fn encode(&self) -> Vec<u8> {
        let key = self.event.key().as_bytes();
        let mut wire = Vec::with_capacity(self.encoded_len());
        wire.extend_from_slice(MAGIC);
        wire.push(match self.event.priority() {
            EventPriority::NormalTelemetry => 0,
            EventPriority::CriticalAudit => 1,
        });
        wire.extend_from_slice(&self.trace_id.0);
        wire.extend_from_slice(&(key.len() as u16).to_be_bytes());
        wire.extend_from_slice(key);
        wire.extend_from_slice(self.event.payload());
        wire
    }

    fn decode(wire: &[u8]) -> Result<Self, InvalidPacket> {
        if !(HEADER..=MAX_DATAGRAM).contains(&wire.len()) || &wire[..4] != MAGIC {
            return Err(InvalidPacket);
        }
        let priority = match wire[4] {
            0 => EventPriority::NormalTelemetry,
            1 => EventPriority::CriticalAudit,
            _ => return Err(InvalidPacket),
        };
        let trace_id = TraceId::new(wire[5..21].try_into().map_err(|_| InvalidPacket)?)
            .ok_or(InvalidPacket)?;
        let n = usize::from(u16::from_be_bytes([wire[21], wire[22]]));
        if !(1..=MAX_KEY).contains(&n) || HEADER + n >= wire.len() {
            return Err(InvalidPacket);
        }
        let key = std::str::from_utf8(&wire[HEADER..HEADER + n]).map_err(|_| InvalidPacket)?;
        let event =
            GuardedEvent::new(key, &wire[HEADER + n..], priority).map_err(|_| InvalidPacket)?;
        Self::new(event, trace_id)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum LocalAdapterConfig {
    Memory { slots: usize },
    UdpLoopback { peer: SocketAddrV4 },
}

#[derive(Debug, Clone, Copy)]
pub struct LaneLimits {
    pub queue_slots: usize,
    pub bytes_per_window: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct TransportConfig {
    pub adapter: LocalAdapterConfig,
    pub normal: LaneLimits,
    pub critical: LaneLimits,
    pub window_ms: u64,
    pub max_queue_age_ms: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LaneMetrics {
    pub admitted: u64,
    pub admitted_wire_bytes: u64,
    pub queued: usize,
    pub full: u64,
    pub rate_limited: u64,
    pub expired: u64,
    pub adapter_accepted: u64,
    pub adapter_errors: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionError {
    ClockRegression,
    QueueFull,
    RateLimited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockRegression;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    /// Memory storage or OS socket acceptance only, not downstream delivery.
    AdapterAccepted,
    AdapterFailed(io::ErrorKind),
    QueueExpired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Receipt {
    pub trace_id: TraceId,
    pub priority: EventPriority,
    pub outcome: SendOutcome,
}

enum Adapter {
    Memory {
        events: VecDeque<TransportEvent>,
        slots: usize,
    },
    UdpLoopback(UdpSocket),
}

impl Adapter {
    fn open(config: LocalAdapterConfig) -> io::Result<Self> {
        match config {
            LocalAdapterConfig::Memory { slots } if (1..=MAX_QUEUE).contains(&slots) => {
                Ok(Self::Memory {
                    events: VecDeque::new(),
                    slots,
                })
            }
            LocalAdapterConfig::UdpLoopback { peer }
                if *peer.ip() == Ipv4Addr::LOCALHOST && peer.port() != 0 =>
            {
                let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
                socket.set_nonblocking(true)?;
                socket.connect(peer)?;
                Ok(Self::UdpLoopback(socket))
            }
            _ => Err(io::ErrorKind::InvalidInput.into()),
        }
    }

    fn send(&mut self, event: TransportEvent) -> io::Result<()> {
        match self {
            Self::Memory { events, slots } => {
                if events.len() >= *slots {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                events.push_back(event);
                Ok(())
            }
            Self::UdpLoopback(socket) => {
                let wire = event.encode();
                if socket.send(&wire)? != wire.len() {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                Ok(())
            }
        }
    }
}

struct Lane {
    limits: LaneLimits,
    queue: VecDeque<(u64, TransportEvent)>,
    window: u64,
    used_bytes: usize,
    metrics: LaneMetrics,
}

impl Lane {
    fn new(limits: LaneLimits) -> Self {
        Self {
            limits,
            queue: VecDeque::new(),
            window: 0,
            used_bytes: 0,
            metrics: LaneMetrics::default(),
        }
    }

    fn submit(
        &mut self,
        now_ms: u64,
        window: u64,
        event: TransportEvent,
    ) -> Result<(), AdmissionError> {
        if self.window != window {
            self.window = window;
            self.used_bytes = 0;
        }
        if self.queue.len() >= self.limits.queue_slots {
            self.metrics.full = self.metrics.full.saturating_add(1);
            return Err(AdmissionError::QueueFull);
        }
        let bytes = event.encoded_len();
        if bytes > self.limits.bytes_per_window - self.used_bytes {
            self.metrics.rate_limited = self.metrics.rate_limited.saturating_add(1);
            return Err(AdmissionError::RateLimited);
        }
        self.used_bytes += bytes;
        self.metrics.admitted = self.metrics.admitted.saturating_add(1);
        self.metrics.admitted_wire_bytes = self
            .metrics
            .admitted_wire_bytes
            .saturating_add(bytes as u64);
        self.queue.push_back((now_ms, event));
        self.metrics.queued = self.queue.len();
        Ok(())
    }
}

pub struct LocalTransport {
    adapter: Adapter,
    normal: Lane,
    critical: Lane,
    window_ms: u64,
    max_queue_age_ms: u64,
    last_ms: Option<u64>,
}

impl LocalTransport {
    pub fn open(config: TransportConfig) -> io::Result<Self> {
        if config.window_ms == 0
            || config.max_queue_age_ms == 0
            || [config.normal, config.critical]
                .iter()
                .any(|l| !(1..=MAX_QUEUE).contains(&l.queue_slots) || l.bytes_per_window == 0)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self {
            adapter: Adapter::open(config.adapter)?,
            normal: Lane::new(config.normal),
            critical: Lane::new(config.critical),
            window_ms: config.window_ms,
            max_queue_age_ms: config.max_queue_age_ms,
            last_ms: None,
        })
    }

    fn check_time(&mut self, now_ms: u64) -> Result<(), ClockRegression> {
        if self.last_ms.is_some_and(|last| now_ms < last) {
            return Err(ClockRegression);
        }
        self.last_ms = Some(now_ms);
        Ok(())
    }

    pub fn submit(&mut self, event: TransportEvent, now_ms: u64) -> Result<(), AdmissionError> {
        self.check_time(now_ms)
            .map_err(|_| AdmissionError::ClockRegression)?;
        let lane = match event.event.priority() {
            EventPriority::NormalTelemetry => &mut self.normal,
            EventPriority::CriticalAudit => &mut self.critical,
        };
        lane.submit(now_ms, now_ms / self.window_ms, event)
    }

    /// Attempt or expire at most one event. Critical events are examined first.
    /// No automatic retry is performed; a socket failure is not a delivery ACK.
    pub fn poll(&mut self, now_ms: u64) -> Result<Option<Receipt>, ClockRegression> {
        self.check_time(now_ms)?;
        let lane = if self.critical.queue.is_empty() {
            &mut self.normal
        } else {
            &mut self.critical
        };
        let Some((submitted, event)) = lane.queue.pop_front() else {
            return Ok(None);
        };
        lane.metrics.queued = lane.queue.len();
        let trace_id = event.trace_id();
        let priority = event.event.priority();
        let outcome = if now_ms - submitted >= self.max_queue_age_ms {
            lane.metrics.expired = lane.metrics.expired.saturating_add(1);
            SendOutcome::QueueExpired
        } else {
            match self.adapter.send(event) {
                Ok(()) => {
                    lane.metrics.adapter_accepted = lane.metrics.adapter_accepted.saturating_add(1);
                    SendOutcome::AdapterAccepted
                }
                Err(err) => {
                    lane.metrics.adapter_errors = lane.metrics.adapter_errors.saturating_add(1);
                    SendOutcome::AdapterFailed(err.kind())
                }
            }
        };
        Ok(Some(Receipt {
            trace_id,
            priority,
            outcome,
        }))
    }

    pub fn metrics(&self, priority: EventPriority) -> LaneMetrics {
        match priority {
            EventPriority::NormalTelemetry => self.normal.metrics,
            EventPriority::CriticalAudit => self.critical.metrics,
        }
    }

    pub fn take_memory_event(&mut self) -> Option<TransportEvent> {
        match &mut self.adapter {
            Adapter::Memory { events, .. } => events.pop_front(),
            Adapter::UdpLoopback(_) => None,
        }
    }
}

/// A synthetic local observer. Decoding rechecks the guarded envelope;
/// loopback packets and trace IDs do not authenticate the sender.
pub struct LoopbackObserver(UdpSocket);

impl LoopbackObserver {
    pub fn bind() -> io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        socket.set_nonblocking(true)?;
        Ok(Self(socket))
    }

    pub fn address(&self) -> io::Result<SocketAddrV4> {
        match self.0.local_addr()? {
            std::net::SocketAddr::V4(addr) => Ok(addr),
            std::net::SocketAddr::V6(_) => Err(io::ErrorKind::AddrNotAvailable.into()),
        }
    }

    pub fn try_receive(&self) -> io::Result<Option<TransportEvent>> {
        let mut wire = [0; MAX_DATAGRAM + 1];
        match self.0.recv_from(&mut wire) {
            Ok((n, peer)) if peer.ip().is_loopback() => TransportEvent::decode(&wire[..n])
                .map(Some)
                .map_err(|_| io::ErrorKind::InvalidData.into()),
            Ok(_) => Err(io::ErrorKind::InvalidData.into()),
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(err) => Err(err),
        }
    }
}
