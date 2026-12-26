#![cfg(feature = "ffi")]
use std::{
    net::TcpListener,
    time::{Duration, Instant},
};
use velox_bridge::{EventPriority, GuardedTelemetryDispatcher, ZstdDictBatchCompressor};
use velox_zenoh_sys::*;
fn locator() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("tcp/{}", l.local_addr().unwrap())
}
fn cfg(role: Role, locator: &str, listen: bool) -> Config {
    Config {
        role,
        locator: locator.into(),
        listen,
        time_trusted: true,
    }
}
fn receive(s: &mut Session) -> Vec<u8> {
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        let (data, drops) = s.poll_local().unwrap();
        assert_eq!(drops, 0);
        if let Some(v) = data {
            return v;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("native subscriber did not receive a payload")
}
fn payload(trusted: bool, fixture: Option<&str>) -> Vec<u8> {
    let mut value = serde_json::json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},
        "time":{"time_trusted":trusted,"ts_utc":null},"value":12});
    if let Some(noise) = fixture {
        value["fixture"] = serde_json::json!(noise);
    }
    velox_bridge::encode_envelope(&value).unwrap()
}
#[test]
fn actual_native_guarded_publish_and_reopen() {
    let addr = locator();
    let mut listener = Session::open(&cfg(Role::LocalEdge, &addr, true)).unwrap();
    listener.subscribe_local("telemetry/speed").unwrap();
    let conf = cfg(Role::RemoteOffload, &addr, false);
    let mut p = Session::open(&conf).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let local = payload(false, None);
    assert_eq!(
        p.publish_remote("telemetry/speed", local.as_slice()),
        Err(Error::UntrustedTime)
    );
    assert_eq!(
        p.publish_remote("telemetry/speed", b"raw"),
        Err(Error::Blocked)
    );
    assert_eq!(
        p.publish_remote("velox/v1/canon/speed", payload(true, None).as_slice()),
        Err(Error::Blocked)
    );
    p.set_time_trusted(false);
    assert_eq!(
        p.publish_remote("telemetry/speed", payload(true, None).as_slice()),
        Err(Error::UntrustedTime)
    );
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(listener.poll_local().unwrap(), (None, 0));
    p.set_time_trusted(true);
    p.publish_remote("telemetry/speed", payload(true, None).as_slice())
        .unwrap();
    assert_eq!(receive(&mut listener), payload(true, None).as_slice());
    drop(p);
    let mut p = Session::open(&conf).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    p.publish_remote("telemetry/speed", payload(true, None).as_slice())
        .unwrap();
    assert_eq!(receive(&mut listener), payload(true, None).as_slice());
    drop(p);
    drop(listener);
    // Initial failure must not masquerade as a successfully connected peer.
    let missing = locator();
    assert_eq!(
        Session::open(&cfg(Role::RemoteOffload, &missing, false)).err(),
        Some(Error::Open)
    );
}
#[test]
fn actual_native_guarded_batch_wire_metadata() {
    let addr = locator();
    let mut listener = Session::open(&cfg(Role::LocalEdge, &addr, true)).unwrap();
    listener.subscribe_local(BATCH_SUBJECT).unwrap();
    let mut p = Session::open(&cfg(Role::RemoteOffload, &addr, false)).unwrap();
    let mut dispatcher = GuardedTelemetryDispatcher::new(16384, 500).unwrap();
    let dict = b"example";
    let hash = "50d858e0985ecc7f60418aaf0cc5ab587f42c2570a884095a9e8ccacd0f6545c";
    let mut compressor = ZstdDictBatchCompressor::new(dict, 8, hash, 1, 16384).unwrap();
    let local = payload(false, None);
    for body in [
        payload(true, None).as_slice(),
        local.as_slice(),
        payload(true, None).as_slice(),
    ] {
        dispatcher
            .enqueue("telemetry/speed", body, EventPriority::NormalTelemetry, 0)
            .unwrap();
    }
    let mixed = compressor
        .compress_batch(&dispatcher.flush().unwrap())
        .unwrap();
    assert_eq!(p.publish_batch(&mixed), Err(Error::UntrustedTime));
    // Deterministic synthetic entropy ensures actual fragmentation is exercised.
    let mut state = 0x123456789abcdef0u64;
    for _ in 0..12 {
        let noise: String = (0..740)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"
                    [state as usize % 62] as char
            })
            .collect();
        let event = payload(true, Some(&noise));
        assert!(event.len() <= MAX_PLAIN);
        dispatcher
            .enqueue("telemetry/speed", &event, EventPriority::NormalTelemetry, 0)
            .unwrap();
    }
    let batch = dispatcher.flush().unwrap();
    let c = compressor.compress_batch(&batch).unwrap();
    p.set_time_trusted(false);
    assert_eq!(p.publish_batch(&c), Err(Error::UntrustedTime));
    p.set_time_trusted(true);
    assert_eq!(p.publish_batch(&mixed), Err(Error::UntrustedTime));
    std::thread::sleep(Duration::from_millis(150));
    p.publish_batch(&c).unwrap();
    assert_eq!(p.publish_batch(&c.clone()), Err(Error::DuplicateDelivery));
    let wire = receive(&mut listener);
    assert!(wire.len() > 4096, "wire length {}", wire.len());
    eprintln!("native fragmented batch wire bytes: {}", wire.len());
    assert_eq!(&wire[..4], b"VZB1");
    assert_eq!(&wire[4..8], &8u32.to_be_bytes());
    assert_eq!(&wire[8..12], &(batch.payload().len() as u32).to_be_bytes());
    assert_eq!(&wire[12..76], hash.as_bytes());
    assert_eq!(&wire[76..], c.payload());
    assert_eq!(
        decode_wire_batch(&wire, dict, 8, 16384).unwrap(),
        batch.payload()
    );
    assert_eq!(
        decode_wire_batch(&wire, b"wrong", 8, 16384),
        Err(Error::Dictionary)
    );
    assert_eq!(decode_wire_batch(&wire, dict, 8, 128), Err(Error::Size));
}

#[test]
fn native_local_role_reports_receive_overflow_without_remote_write() {
    let addr = locator();
    let mut listener = Session::open(&cfg(Role::LocalEdge, &addr, true)).unwrap();
    listener.subscribe_local("velox/v1/canon/speed").unwrap();
    let mut p = Session::open(&cfg(Role::LocalEdge, &addr, false)).unwrap();
    assert_eq!(
        p.publish_remote("telemetry/speed", payload(true, None).as_slice()),
        Err(Error::WrongRole)
    );
    assert_eq!(
        p.publish_local("telemetry/speed", payload(true, None).as_slice()),
        Err(Error::Blocked)
    );
    std::thread::sleep(Duration::from_millis(150));
    p.publish_local("velox/v1/canon/speed", b"first").unwrap();
    p.publish_local("velox/v1/canon/speed", b"second").unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let (v, drops) = listener.poll_local().unwrap();
    assert_eq!(v.as_deref(), Some(b"first".as_slice()));
    assert_eq!(drops, 1);
    assert_eq!(listener.poll_local().unwrap(), (None, 0));
}
