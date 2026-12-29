#![cfg(target_os = "linux")]
use rustix::process::{getgid, getuid};
use serde_json::json;
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::net::UnixDatagram,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use velox_bridge::{
    encode_envelope,
    local_access::{AccessError, CallerRole, Interface, ProviderRole, Role},
    local_transport::{LaneLimits, LocalAdapterConfig, TraceId, TransportConfig, TransportEvent},
    peer_gate::{PeerGate, PeerGrant, Request},
    EventPriority, GuardedEvent,
};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};

const CHILD: &str = "VELOX_TEST_PEER_SOCKET";
fn sender(path: &Path) {
    let sock = UnixDatagram::unbound().unwrap();
    sock.connect(path).unwrap();
    let payload = encode_envelope(
        &json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},
        "time":{"time_trusted":false},"value":"private-fixture"}),
    )
    .unwrap();
    let guarded =
        GuardedEvent::new("telemetry/temp", &payload, EventPriority::NormalTelemetry).unwrap();
    let event = TransportEvent::new(guarded, TraceId::new([19; 16]).unwrap()).unwrap();
    let mut request = [0; 2];
    while io::stdin().read_exact(&mut request).is_ok() {
        let cmd = match request[0] {
            b'R' => Request::Register(Interface::Telemetry),
            b'A' => Request::Register(Interface::Audit),
            b'D' => Request::Discover(Interface::Telemetry),
            b'P' => Request::Publish(event.clone()),
            b'X' => {
                sock.send(&[0; 4096]).unwrap();
                continue;
            }
            _ => panic!("unknown fixture"),
        };
        cmd.send(&sock, u64::from(request[1]).try_into().unwrap())
            .unwrap();
    }
}
struct Peer(Child);
impl Peer {
    fn spawn(path: &Path) -> Self {
        Self(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "kernel_credentials_and_durable_audit",
                    "--nocapture",
                ])
                .env(CHILD, path)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }
    fn send(&mut self, op: u8, seq: u8) {
        self.0
            .stdin
            .as_mut()
            .unwrap()
            .write_all(&[op, seq])
            .unwrap();
    }
    fn end(&mut self) {
        drop(self.0.stdin.take());
        assert!(self.0.wait().unwrap().success());
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn receive(g: &mut PeerGate) -> io::Result<Result<(), AccessError>> {
    let start = Instant::now();
    loop {
        match g.serve_next(20) {
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(5) =>
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            other => return other,
        }
    }
}
fn config() -> TransportConfig {
    let lane = LaneLimits {
        queue_slots: 2,
        bytes_per_window: 4800,
    };
    TransportConfig {
        adapter: LocalAdapterConfig::Memory { slots: 2 },
        normal: lane,
        critical: lane,
        window_ms: 100,
        max_queue_age_ms: 50,
    }
}
fn queue(path: &Path) -> PersistentTelemetryQueue {
    PersistentTelemetryQueue::new(path.join("primary"), path.join("fallback"))
}

#[test]
fn kernel_credentials_and_durable_audit() {
    if let Some(path) = std::env::var_os(CHILD) {
        return sender(&PathBuf::from(path));
    }
    let root = std::env::temp_dir().join(format!("velox-peer-test-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let path = root.join("peer.sock");
    let socket = UnixDatagram::bind(&path).unwrap();
    let mut provider = Peer::spawn(&path);
    let mut producer = Peer::spawn(&path);
    let mut stranger = Peer::spawn(&path);
    let mut wrong_uid = Peer::spawn(&path);
    let mut wrong_gid = Peer::spawn(&path);
    let (uid, gid) = (getuid().as_raw(), getgid().as_raw());
    let sink = Role::Provider(ProviderRole::TelemetrySink);
    let source = Role::Caller(CallerRole::TelemetryProducer);
    let grants = [
        PeerGrant::child(&mut provider.0, uid, gid, sink).unwrap(),
        PeerGrant::child(&mut producer.0, uid, gid, source).unwrap(),
        PeerGrant::child(&mut wrong_uid.0, uid ^ 1, gid, source).unwrap(),
        PeerGrant::child(&mut wrong_gid.0, uid, gid ^ 1, source).unwrap(),
    ];
    let mut gate = PeerGate::open(socket, config(), queue(&root), grants).unwrap();
    for peer in [&mut stranger, &mut wrong_uid, &mut wrong_gid] {
        peer.send(b'P', 1);
        assert_eq!(receive(&mut gate).unwrap(), Err(AccessError::Denied));
    }
    for (cmd, seq) in [(b'A', 1), (b'X', 2)] {
        provider.send(cmd, seq);
        assert_eq!(receive(&mut gate).unwrap(), Err(AccessError::Denied));
    }
    // No durable audit, no registration. The same request can be retried
    // after storage is restored because no service mutation was permitted.
    let primary = root.join("primary");
    let archived = root.join("archive");
    fs::rename(&primary, &archived).unwrap();
    fs::write(&primary, "offline").unwrap();
    provider.send(b'R', 3);
    assert!(receive(&mut gate).is_err());
    assert!(!root.join("fallback").exists());
    fs::remove_file(&primary).unwrap();
    fs::rename(&archived, &primary).unwrap();
    provider.send(b'R', 3);
    receive(&mut gate).unwrap().unwrap();
    producer.send(b'P', 1);
    receive(&mut gate).unwrap().unwrap();
    producer.send(b'P', 1);
    assert_eq!(receive(&mut gate).unwrap(), Err(AccessError::Denied));
    gate.poll(21).unwrap();
    assert!(gate.take_memory_event().is_some());
    assert!(gate.take_memory_event().is_none());
    for seq in 2..=135 {
        producer.send(b'D', seq);
        receive(&mut gate).unwrap().unwrap();
    }
    producer.send(b'P', 136);
    producer.end();
    assert_eq!(receive(&mut gate).unwrap(), Err(AccessError::Denied));
    drop(gate);
    let logs = queue(&root)
        .segment_paths(SpoolClass::SecurityAudit)
        .unwrap();
    let data = fs::read_to_string(&logs[0]).unwrap();
    assert_eq!(data.matches("\"accepted\"").count(), 136);
    assert_eq!(data.matches("\"pending\"").count(), 137);
    assert_eq!(data.matches("\"denied\"").count(), 7);
    for private in [
        "private-fixture",
        "telemetry/temp",
        "uid",
        "pid",
        "trace",
        "socket",
    ] {
        assert!(!data.contains(private));
    }
    eprintln!(
        "kernel peer audit: retained={} admitted=136 denied=7",
        data.lines().count()
    );
    fs::remove_dir_all(root).unwrap();
}

// All three processes inherit the *same* connected endpoint. The kernel must
// supply credentials for the writer of each message, not the original opener.
#[test]
#[ignore = "isolated Linux environment with SETUID, SETGID, CHOWN and Python 3"]
fn separated_users_share_only_the_request_channel() {
    use std::os::{
        fd::OwnedFd,
        unix::{
            fs::{chown, DirBuilderExt, PermissionsExt},
            process::CommandExt,
        },
    };
    let root = PathBuf::from(format!("/tmp/velox-peer-uids-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let primary = root.join("primary");
    let mut audit = queue(&root);
    audit
        .append_persistent_audit(&json!({"kind":"test"}))
        .unwrap();
    // Even the privileged supervisor must reject an existing foreign store.
    let owner = rustix::process::geteuid().as_raw();
    chown(&primary, Some(65533), None).unwrap();
    assert_eq!(
        audit
            .append_persistent_audit(&json!({}))
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    chown(&primary, Some(owner), None).unwrap();
    // Allow traversal of the test parent so only the spool itself protects data.
    fs::set_permissions(&root, fs::Permissions::from_mode(0o711)).unwrap();
    let (server, client) = UnixDatagram::pair().unwrap();
    let launch = |user: u32| {
        let output = OwnedFd::from(client.try_clone().unwrap());
        Peer(
            Command::new("/usr/bin/python3")
                .env_clear()
                .current_dir("/")
                .uid(user)
                .gid(user)
                .args([
                    "-I",
                    "-c",
                    r#"
import os, sys
expected = int(sys.argv[1])
assert os.getresuid() == os.getresgid() == (expected,)*3
assert not os.getgroups()
assert os.access(os.path.dirname(sys.argv[2]), os.X_OK)
try:
    os.listdir(sys.argv[2])
except PermissionError:
    pass
else:
    raise AssertionError('audit visible to child')
assert not os.access(sys.argv[2], os.W_OK)
op, seq = sys.stdin.buffer.read(2)
assert os.write(1, seq.to_bytes(8, 'big') + bytes([op])) == 9
assert not sys.stdin.buffer.read(1)
"#,
                ])
                .arg(user.to_string())
                .arg(&primary)
                .stdin(Stdio::piped())
                .stdout(Stdio::from(output))
                .spawn()
                .unwrap(),
        )
    };
    let mut provider = launch(65533);
    let mut producer = launch(65534);
    let mut extra = launch(65534);
    let grants = [
        PeerGrant::child(
            &mut provider.0,
            65533,
            65533,
            Role::Provider(ProviderRole::TelemetrySink),
        )
        .unwrap(),
        PeerGrant::child(
            &mut producer.0,
            65534,
            65534,
            Role::Caller(CallerRole::TelemetryProducer),
        )
        .unwrap(),
    ];
    let mut gate = PeerGate::open(server, config(), audit, grants).unwrap();
    provider.send(0, 1);
    receive(&mut gate).unwrap().unwrap();
    producer.send(2, 1);
    receive(&mut gate).unwrap().unwrap();
    extra.send(2, 1);
    assert_eq!(receive(&mut gate).unwrap(), Err(AccessError::Denied));
    for peer in [&mut provider, &mut producer, &mut extra] {
        peer.end();
    }
    eprintln!("separated users: roles=2 audit_denied=3 service_allowed=2 unprovisioned_denied=1 foreign_owner_denied=1");
    fs::remove_dir_all(root).unwrap();
}
