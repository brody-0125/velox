//! Linux laboratory supervisor. Authorize the actual sender of each local
//! datagram, including when the sending socket changes hands. Only a trusted
//! parent provisions children. Requests contain no identity or role fields.
use crate::{
    local_access::{AccessError, AssertedPrincipal, Interface, LocalServiceGate, Role},
    local_transport::{ClockRegression, Receipt, TransportConfig, TransportEvent, MAX_DATAGRAM},
};
use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    net::{
        recvmsg, sockopt::set_socket_passcred, RecvAncillaryBuffer, RecvAncillaryMessage,
        RecvFlags, ReturnFlags, UCred,
    },
    process::{pidfd_open, Pid, PidfdFlags},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{self, IoSliceMut},
    mem::MaybeUninit,
    num::NonZeroU32,
    os::{fd::OwnedFd, unix::net::UnixDatagram},
    process::Child,
};
use velox_spool::PersistentTelemetryQueue;

/// Bind an unreaped child and the UID/GID expected after its privilege drop.
/// The pidfd becomes readable on exit, including if the PID is subsequently reused.
pub struct PeerGrant {
    principal: AssertedPrincipal,
    uid: u32,
    gid: u32,
    process: OwnedFd,
    last: u64,
}
impl PeerGrant {
    pub fn child(child: &mut Child, uid: u32, gid: u32, role: Role) -> io::Result<Self> {
        let process = pidfd_open(Pid::from_child(child), PidfdFlags::empty())?;
        if child.try_wait()?.is_some() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let id = NonZeroU32::new(child.id()).ok_or(io::ErrorKind::InvalidInput)?;
        Ok(Self {
            principal: AssertedPrincipal { id, role },
            uid,
            gid,
            process,
            last: 0,
        })
    }

    fn accepts(&self, peer: UCred, seq: u64) -> io::Result<bool> {
        let mut fds = [PollFd::new(&self.process, PollFlags::IN)];
        Ok(peer.uid.as_raw() == self.uid
            && peer.gid.as_raw() == self.gid
            && seq > self.last
            && poll(
                &mut fds,
                Some(&Timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                }),
            )? == 0)
    }
}

pub enum Request {
    Register(Interface),
    Discover(Interface),
    Publish(TransportEvent),
}
impl Request {
    /// One increasing sequence per grant, independent of wall time.
    pub fn send(&self, connected: &UnixDatagram, seq: NonZeroSequence) -> io::Result<()> {
        let mut bytes = seq.get().to_be_bytes().to_vec();
        match self {
            Self::Register(Interface::Telemetry) => bytes.push(0),
            Self::Register(Interface::Audit) => bytes.push(1),
            Self::Discover(Interface::Telemetry) => bytes.push(2),
            Self::Discover(Interface::Audit) => bytes.push(3),
            Self::Publish(event) => bytes.extend(event.encode()),
        }
        if connected.send(&bytes)? != bytes.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        Some(match bytes {
            [0] => Self::Register(Interface::Telemetry),
            [1] => Self::Register(Interface::Audit),
            [2] => Self::Discover(Interface::Telemetry),
            [3] => Self::Discover(Interface::Audit),
            _ => Self::Publish(TransportEvent::decode(bytes).ok()?),
        })
    }
    fn label(&self) -> &'static str {
        match self {
            Self::Register(_) => "register",
            Self::Discover(_) => "discover",
            Self::Publish(_) => "publish",
        }
    }
}
use std::num::NonZeroU64 as NonZeroSequence;

pub struct PeerGate {
    socket: UnixDatagram,
    grants: BTreeMap<NonZeroU32, PeerGrant>,
    service: LocalServiceGate,
    audit: PersistentTelemetryQueue,
}
impl PeerGate {
    /// Supply a bound datagram socket from a protected directory. The supervisor
    /// owns it exclusively. Provision before releasing children to send requests.
    pub fn open(
        socket: UnixDatagram,
        config: TransportConfig,
        audit: PersistentTelemetryQueue,
        grants: impl IntoIterator<Item = PeerGrant>,
    ) -> io::Result<Self> {
        let mut bindings = BTreeMap::new();
        for grant in grants {
            if bindings.insert(grant.principal.id, grant).is_some() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
        }
        if bindings.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        set_socket_passcred(&socket, true)?;
        socket.set_nonblocking(true)?;
        let service = LocalServiceGate::open(
            config,
            bindings.iter().map(|(pid, g)| (*pid, g.principal.role)),
        )?;
        Ok(Self {
            socket,
            grants: bindings,
            service,
            audit,
        })
    }

    /// The supervisor supplies monotonic time. Missing/truncated credentials,
    /// extra descriptors and malformed requests get no service access.
    pub fn serve_next(&mut self, now_ms: u64) -> io::Result<Result<(), AccessError>> {
        let mut packet = [0; 8 + MAX_DATAGRAM];
        let mut control = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
        let mut ancillary = RecvAncillaryBuffer::new(&mut control);
        let msg = recvmsg(
            &self.socket,
            &mut [IoSliceMut::new(&mut packet)],
            &mut ancillary,
            RecvFlags::CMSG_CLOEXEC,
        )?;
        let mut items = ancillary.drain();
        let peer = match (items.next(), items.next()) {
            (Some(RecvAncillaryMessage::ScmCredentials(peer)), None)
                if !msg
                    .flags
                    .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC)
                    && msg.bytes > 8 =>
            {
                Some(peer)
            }
            _ => None,
        };
        let seq = u64::from_be_bytes(packet[..8].try_into().expect("fixed header"));
        let mut auth = None;
        if let Some(peer) = peer {
            if let Some(grant) = NonZeroU32::new(peer.pid.as_raw_pid() as u32)
                .and_then(|pid| self.grants.get_mut(&pid))
            {
                if grant.accepts(peer, seq)? {
                    auth = Request::decode(&packet[8..msg.bytes])
                        .map(|request| (grant.principal, request));
                }
            }
        }
        let Some((principal, request)) = auth else {
            self.audit
                .append_persistent_audit(&json!({"kind":"peer_gate","outcome":"denied"}))?;
            return Ok(Err(AccessError::Denied));
        };
        // Durably record intent before mutation. If the terminal write fails the
        // attempt remains unresolved and the sequence is already consumed.
        let stamp = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        let attempt = format!("{}-{}", stamp.tv_sec, stamp.tv_nsec);
        let mut record = json!({"kind":"peer_gate","attempt":attempt,"operation":request.label(),"outcome":"pending"});
        self.audit.append_persistent_audit(&record)?;
        self.grants
            .get_mut(&principal.id)
            .expect("provisioned principal")
            .last = seq;
        let result = match request {
            Request::Register(interface) => self.service.register(principal, interface),
            Request::Discover(interface) => self.service.discover(principal, interface).map(|_| ()),
            Request::Publish(event) => self.service.publish(principal, event, now_ms),
        };
        record["outcome"] = json!(match result {
            Ok(()) => "accepted",
            Err(AccessError::Denied) => "denied",
            Err(AccessError::Unregistered) => "unregistered",
            Err(AccessError::AlreadyRegistered) => "already_registered",
            Err(AccessError::Admission(_)) => "admission_rejected",
        });
        self.audit.append_persistent_audit(&record)?;
        Ok(result)
    }
    pub fn poll(&mut self, now_ms: u64) -> Result<Option<Receipt>, ClockRegression> {
        self.service.poll(now_ms)
    }
    pub fn take_memory_event(&mut self) -> Option<TransportEvent> {
        self.service.take_memory_event()
    }
}
