use super::*;
use velox_bridge::{
    CompressedBatch, EventPriority, GuardedBatch, TelemetryBatcher, ZstdDictBatchCompressor,
};

#[test]
fn commit_profile_requires_one_canonical_receipt_bound_to_the_staged_batch() {
    let dir = root();
    let mut queue = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
    let batch = [json!({"key":"telemetry/demo", "event":{"sequence":1}})];
    let pending = queue
        .stage_http(SpoolClass::MediumWindow, &batch, b"endpoint", b"wire")
        .unwrap()
        .unwrap();
    let good = json!({"veloxCommit": {
        "version":1, "sequence":4, "chainSha256":"a".repeat(64),
        "deliveryId":pending.id(), "count":1, "wireSha256":pending.wire_sha256(),
        "endpointSha256":pending.endpoint_sha256()
    }});
    let valid = |value: &Value| {
        let bytes = serde_json::to_vec(value).unwrap();
        receipt::check_commit(&bytes, value, &pending).is_ok()
    };
    assert!(valid(&good));
    assert!(!valid(&json!({})));
    assert!(!valid(
        &json!({"partialSuccess":{"errorMessage":"warning"}, "veloxCommit":good["veloxCommit"]})
    ));
    for (key, bad) in [
        ("count", json!(2)),
        ("deliveryId", json!("0".repeat(64))),
        ("endpointSha256", json!(pending.wire_sha256())),
        ("wireSha256", json!(pending.id())),
        ("sequence", json!(0)),
        ("sequence", json!("1")),
        ("chainSha256", json!("A".repeat(64))),
        ("version", json!(2)),
        ("extra", json!(true)),
    ] {
        let mut changed = good.clone();
        changed["veloxCommit"][key] = bad;
        assert!(!valid(&changed));
    }
    assert!(
        receipt::check_commit(&serde_json::to_vec_pretty(&good).unwrap(), &good, &pending).is_err()
    );
    assert_eq!(
        queue.delivery_ledger(SpoolClass::MediumWindow).unwrap()[0].state,
        DeliveryState::Unknown
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn local_mutual_tls_requires_client_identity_and_off_host_rejects_unmeasured_time() {
    use std::{
        io::{BufRead, BufReader},
        path::PathBuf,
        process::{Command, Stdio},
    };
    let mut fixture = Command::new("python3")
        .args(["-I", "-c", include_str!("mtls_fixture.py")])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    let mut response = BufReader::new(fixture.stdout.take().unwrap());
    response.read_line(&mut line).unwrap();
    let (dir, url): (PathBuf, String) = serde_json::from_str(&line).unwrap();
    let ca = std::fs::read(dir.join("ca.pem")).unwrap();
    let mut identity = std::fs::read(dir.join("sender.pem")).unwrap();
    identity.extend(std::fs::read(dir.join("sender.key")).unwrap());
    let store = root();
    let mut queue = PersistentTelemetryQueue::new(store.join("p"), store.join("f"));
    let mutual = |endpoint: &str| {
        ResilientOtlpHttpSink::new_mutual_tls(endpoint, 3000, WireFormat::OtlpJson, &ca, &identity)
    };
    let remote = mutual("https://collector.invalid/v1/traces").unwrap();
    assert!(
        matches!(remote.send(observed(190),&mut queue).await,Err(SinkError::Rejected(ref s)) if s=="unverified_host_time")
    );
    let local = mutual(&url).unwrap();
    assert!(mutual(&url.replace("https:", "http:")).is_err());
    let uncredentialed = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .tls_built_in_root_certs(false)
        .add_root_certificate(reqwest::Certificate::from_pem(&ca).unwrap())
        .build()
        .unwrap();
    assert!(uncredentialed.post(url).send().await.is_err());
    assert_eq!(
        local.send(observed(191), &mut queue).await.unwrap(),
        SinkReceipt::AcceptedByHttpEndpoint
    );
    assert!(fixture.wait().unwrap().success());
    line.clear();
    response.read_line(&mut line).unwrap();
    let (saved, digest): (String, String) = serde_json::from_str(&line).unwrap();
    let restarted = PersistentTelemetryQueue::new(store.join("p"), store.join("f"));
    let ledger = restarted
        .delivery_ledger(SpoolClass::SecurityAudit)
        .unwrap();
    assert_eq!(ledger.len(), 1);
    let row = &ledger[0];
    assert_eq!(row.state, DeliveryState::Accepted);
    assert_eq!(saved, format!("{}.json", row.id));
    assert_eq!(row.wire_sha256, digest);
    assert_eq!(
        row.response_sha256,
        Some(format!("{:x}", Sha256::digest(b"{}")))
    );
    eprintln!(
        "receiver match: id={} file={} wire_sha256={} response_sha256={}",
        row.id,
        saved,
        digest,
        row.response_sha256.as_ref().unwrap()
    );
    assert!(!dir.exists());
    std::fs::remove_dir_all(store).unwrap();
}

pub(super) fn batch(tag: u8, trusted: bool) -> (GuardedBatch, CompressedBatch) {
    let mut staging = TelemetryBatcher::new(4096, 100).unwrap();
    for time_trusted in [true, trusted] {
        let data = json!({
            "transport_mode":"listen_only",
            "privacy":{"scrubbed":true},
            "time":{"time_trusted":time_trusted},
            "span":{"name":"collect","tag":tag}
        });
        let event = GuardedEvent::new(
            "telemetry/speed",
            &velox_bridge::encode_envelope(&data).unwrap(),
            EventPriority::NormalTelemetry,
        )
        .unwrap();
        staging.enqueue(event, 0).unwrap();
    }
    let plain = staging.flush().unwrap();
    let dict = b"telemetry";
    let sha = format!("{:x}", Sha256::digest(dict));
    let compressed = ZstdDictBatchCompressor::new(dict, 1, &sha, 1, 4096)
        .unwrap()
        .compress_batch(&plain)
        .unwrap();
    (plain, compressed)
}

#[tokio::test]
async fn receipt_binds_wire_and_suppresses_duplicates_across_restart() {
    let root = root();
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    let (url, t) = mock("200 OK", "{}");
    let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
    sink.send(observed(45), &mut queue).await.unwrap();
    drop(queue);
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    let ledger = queue.delivery_ledger(SpoolClass::SecurityAudit).unwrap();
    assert_eq!(ledger.len(), 1);
    let r = &ledger[0];
    assert_eq!(r.state, DeliveryState::Accepted);
    assert!(!std::fs::read_to_string(&r.path)
        .unwrap()
        .contains("collect"));
    assert!(queue
        .segment_paths(SpoolClass::SecurityAudit)
        .unwrap()
        .is_empty());
    assert!(
        matches!(sink.send(observed(45),&mut queue).await,Err(SinkError::Rejected(ref s)) if s=="duplicate_delivery")
    );
    assert_eq!(
        queue.delivery_ledger(SpoolClass::SecurityAudit).unwrap(),
        ledger
    );
    let request = String::from_utf8(t.only_request()).unwrap();
    let (headers, body) = request.split_once("\r\n\r\n").unwrap();
    assert!(headers
        .to_ascii_lowercase()
        .contains(&format!("idempotency-key: {}", r.id)));
    assert_eq!(r.endpoint_sha256, format!("{:x}", Sha256::digest(&url)));
    assert_eq!(r.wire_sha256, format!("{:x}", Sha256::digest(body)));
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn killed_sender_preserves_one_complete_batch_and_cannot_automatically_resend() {
    killed_sender(false).await;
}
#[tokio::test]
async fn killed_writer_preserves_one_complete_batch_and_cannot_automatically_resend() {
    killed_sender(true).await;
}
async fn killed_sender(dedicated: bool) {
    const CHILD: &str = "VELOX_HTTP_KILL_CHILD";
    if let Ok(dir) = std::env::var(CHILD) {
        let dir = std::path::PathBuf::from(dir);
        let mut queue = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
        let url = std::env::var("VELOX_TEST_LOCAL_ENDPOINT").unwrap();
        assert!(url.starts_with("http://127.0.0.1:"));
        let sink = ResilientOtlpHttpSink::new(&url, 30000, WireFormat::VeloxZstdGateway).unwrap();
        let (batch, compressed) = batch(61, true);
        let out = ExportOutcome::SendBatchCompressed { batch, compressed };
        if dedicated {
            let w = SpoolWriter::start(queue, 1).unwrap();
            let _ = w.send(&sink, out).await;
        } else {
            let _ = sink.send(out, &mut queue).await;
        }
        panic!("expected parent to kill this process before any HTTP receipt");
    }
    let root = root();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            if dedicated {
                "killed_writer_preserves_one_complete_batch"
            } else {
                "killed_sender_preserves_one_complete_batch"
            },
            "--nocapture",
        ])
        .env(CHILD, &root)
        .env("VELOX_TEST_LOCAL_ENDPOINT", &url)
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(10) =>
            {
                assert!(child.try_wait().unwrap().is_none());
                std::thread::sleep(Duration::from_millis(10));
            }
            other => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("sender did not connect: {other:?}");
            }
        }
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut first = [0; 4];
    stream.read_exact(&mut first).unwrap();
    assert_eq!(&first, b"POST");
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    let ledger = queue.delivery_ledger(SpoolClass::MediumWindow).unwrap();
    assert_eq!(ledger.len(), 1);
    let r = &ledger[0];
    assert_eq!(r.state, DeliveryState::Unknown);
    assert_eq!(r.count, 2);
    let (batch, compressed) = batch(61, true);
    assert_eq!(
        r.wire_sha256,
        format!("{:x}", Sha256::digest(compressed.payload()))
    );
    assert_eq!(std::fs::read_to_string(&r.path).unwrap().lines().count(), 2);
    let sink = ResilientOtlpHttpSink::new(&url, 500, WireFormat::VeloxZstdGateway).unwrap();
    let result = sink
        .send(
            ExportOutcome::SendBatchCompressed { batch, compressed },
            &mut queue,
        )
        .await;
    assert!(matches!(result,Err(SinkError::Rejected(ref s)) if s=="duplicate_delivery"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    eprintln!(
        "kill recovery: id={} state=unknown count=2 file={} wire_sha256={}",
        r.id,
        r.path.file_name().unwrap().to_string_lossy(),
        r.wire_sha256
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn missing_or_non_object_span_preserves_the_original_before_connecting() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    let (plain, _) = batch(1, true);
    for wire in [WireFormat::OtlpJson, WireFormat::VeloxZstdGateway] {
        let sink = ResilientOtlpHttpSink::new(&url, 500, wire).unwrap();
        let dir = root();
        let mut queue = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
        let mut expected = Vec::new();
        for span in [None, Some(Value::Null), Some(json!(7)), Some(json!([]))] {
            let mut data: Value = serde_json::from_slice(plain.events()[0].payload()).unwrap();
            if let Some(value) = span {
                data["span"] = value;
            } else {
                data.as_object_mut().unwrap().remove("span");
            }
            let event = GuardedEvent::new(
                "telemetry/speed",
                &velox_bridge::encode_envelope(&data).unwrap(),
                EventPriority::CriticalAudit,
            )
            .unwrap();
            let result = sink
                .send(ExportOutcome::SendImmediateRaw(event.clone()), &mut queue)
                .await;
            assert!(matches!(result, Err(SinkError::Rejected(code)) if code == "invalid_span"));
            expected.push(event);
        }
        let class = SpoolClass::SecurityAudit;
        assert!(queue.delivery_ledger(class).unwrap().is_empty());
        assert_saved_events(&queue, class, "not-sent", &expected);
        std::fs::remove_dir_all(dir).unwrap();
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[tokio::test]
async fn clock_preflight_distinguishes_local_audit_from_unverified_host() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    let sink = ResilientOtlpHttpSink::new(&url, 500, WireFormat::OtlpJson).unwrap();
    let dir = root();
    let class = SpoolClass::SecurityAudit;
    let mut local = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
    let ExportOutcome::LocalOnly(event) = observation(91, false) else {
        panic!("untrusted time must stay local");
    };
    assert_eq!(event.key(), velox_bridge::LOCAL_TIME_SUBJECT);
    assert_eq!(
        span_from_event(&event).unwrap(),
        json!({
            "name": "collect", "signal": "speed", "boot_time_ns": 5, "reason": "SPAN_ERROR"
        })
    );
    let result = sink
        .send(ExportOutcome::LocalOnly(event.clone()), &mut local)
        .await;
    assert_eq!(result.unwrap(), SinkReceipt::LocallyPersisted);
    assert_saved_events(&local, class, "local-only", &[event]);
    assert!(local.delivery_ledger(class).unwrap().is_empty());

    // Request a clock check on loopback, without depending on a live clock service.
    let mut host = PersistentTelemetryQueue::new(dir.join("host"), dir.join("fallback"));
    let ExportOutcome::SendImmediateRaw(event) = observed(92) else {
        panic!("expected an urgent span");
    };
    let result = sink
        .send_checked(
            ExportOutcome::SendImmediateRaw(event.clone()),
            Store::Inline(&mut host),
            None,
            true,
        )
        .await;
    assert!(matches!(result, Err(SinkError::Rejected(code)) if code == "unverified_host_time"));
    assert_saved_events(&host, class, "not-sent", &[event]);
    assert!(host.delivery_ledger(class).unwrap().is_empty());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn rejects_relabelled_local_data_and_mismatched_gateway_bytes_before_connecting() {
    let root = root();
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    let (plain, _) = batch(1, true);
    let (mixed, untrusted) = batch(2, false);
    let (_, unrelated) = batch(3, true);
    let local = mixed.events()[1].clone();
    for wire in [WireFormat::OtlpJson, WireFormat::VeloxZstdGateway] {
        let sink = ResilientOtlpHttpSink::new(&url, 500, wire).unwrap();
        assert_eq!(
            sink.send(ExportOutcome::LocalOnly(local.clone()), &mut queue)
                .await
                .unwrap(),
            SinkReceipt::LocallyPersisted
        );
        for item in [
            ExportOutcome::SendImmediateRaw(local.clone()),
            ExportOutcome::SendBatchCompressed {
                batch: mixed.clone(),
                compressed: untrusted.clone(),
            },
        ] {
            assert!(
                matches!(sink.send(item, &mut queue).await, Err(SinkError::Rejected(ref s)) if s == "untrusted_time")
            );
        }
    }
    let audit = SpoolClass::SecurityAudit;
    let class = SpoolClass::MediumWindow;
    assert!(queue.delivery_ledger(audit).unwrap().is_empty());
    assert!(queue.delivery_ledger(class).unwrap().is_empty());
    let local_events = vec![local; 4];
    assert_saved_events(&queue, audit, "local-only", &local_events);
    assert_saved_events(
        &queue,
        class,
        "local-only",
        &[mixed.events(), mixed.events()].concat(),
    );

    let mut queue = PersistentTelemetryQueue::new(root.join("mismatch"), root.join("fallback"));
    let sink = ResilientOtlpHttpSink::new(&url, 500, WireFormat::VeloxZstdGateway).unwrap();
    for compressed in [unrelated, untrusted] {
        let item = ExportOutcome::SendBatchCompressed {
            batch: plain.clone(),
            compressed,
        };
        assert!(
            matches!(sink.send(item, &mut queue).await, Err(SinkError::Rejected(ref s)) if s == "batch_mismatch")
        );
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert!(queue.delivery_ledger(class).unwrap().is_empty());
    assert_saved_events(
        &queue,
        class,
        "not-sent",
        &[plain.events(), plain.events()].concat(),
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn gateway_rejects_equal_bytes_from_a_different_flush_before_connecting() {
    let root = root();
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    let sink = ResilientOtlpHttpSink::new(&url, 500, WireFormat::VeloxZstdGateway).unwrap();
    let (original, _) = batch(7, true);
    let (repeated, compressed) = batch(7, true);
    assert_eq!(original.payload(), repeated.payload());
    drop(repeated);
    let item = ExportOutcome::SendBatchCompressed {
        batch: original,
        compressed,
    };
    let result = sink.send(item, &mut queue).await;
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert!(matches!(result, Err(SinkError::Rejected(ref s)) if s == "batch_mismatch"));
    let paths = queue.segment_paths(SpoolClass::MediumWindow).unwrap();
    let saved = std::fs::read_to_string(&paths[0]).unwrap();
    assert_eq!(saved.matches("not-sent").count(), 2);
    assert!(!saved.contains("delivery-unknown"));
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn failure_to_retain_an_unconfirmed_send_is_visible() {
    let root = root();
    std::fs::create_dir(&root).unwrap();
    for name in ["p", "f"] {
        std::fs::write(root.join(name), b"unavailable").unwrap();
    }
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
    assert!(matches!(
        sink.send(outcome(), &mut queue).await,
        Err(SinkError::Spool(_))
    ));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn unavailable_primary_defers_one_batch_without_a_network_attempt() {
    let root = root();
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("p"), "unavailable").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    let sink = ResilientOtlpHttpSink::new(&url, 500, WireFormat::VeloxZstdGateway).unwrap();
    let (batch, compressed) = batch(88, true);
    let outcome = ExportOutcome::SendBatchCompressed {
        batch: batch.clone(),
        compressed: compressed.clone(),
    };
    assert_eq!(
        sink.send(outcome, &mut queue).await.unwrap(),
        SinkReceipt::LocallyPersisted
    );
    assert!(queue.fallback_active);
    std::fs::remove_file(root.join("p")).unwrap();
    assert_eq!(queue.try_recover_from_tmpfs().unwrap(), 2);
    let class = SpoolClass::MediumWindow;
    assert!(queue.delivery_ledger(class).unwrap().is_empty());
    assert_saved_events(&queue, class, "not-sent", batch.events());
    let path = queue.segment_paths(class).unwrap().pop().unwrap();
    let saved = std::fs::read(&path).unwrap();
    assert!(
        matches!(sink.send(ExportOutcome::SendBatchCompressed{batch,compressed},&mut queue).await,
        Err(SinkError::Rejected(ref reason)) if reason=="duplicate_delivery")
    );
    assert_eq!(std::fs::read(path).unwrap(), saved);
    assert!(queue.delivery_ledger(class).unwrap().is_empty());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn gateway_sends_matching_bytes_and_preserves_all_records_on_uncertain_delivery() {
    let root = root();
    let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
    for (status, ok) in [("200 OK", true), ("503 Service Unavailable", false)] {
        let (batch, compressed) = batch(if ok { 8 } else { 9 }, true);
        let (url, t) = mock(status, "{}");
        let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::VeloxZstdGateway).unwrap();
        let item = ExportOutcome::SendBatchCompressed {
            batch: batch.clone(),
            compressed: compressed.clone(),
        };
        let result = sink.send(item, &mut queue).await;
        if ok {
            assert_eq!(result.unwrap(), SinkReceipt::AcceptedByHttpEndpoint);
        } else {
            assert!(matches!(result, Err(SinkError::Rejected(code)) if code == "http_503"));
            assert_saved_events(
                &queue,
                SpoolClass::MediumWindow,
                "delivery-unknown",
                batch.events(),
            );
        }
        let request = t.only_request();
        let cut = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let headers = std::str::from_utf8(&request[..cut])
            .unwrap()
            .to_ascii_lowercase();
        assert!(headers.contains("content-encoding: zstd"));
        assert_eq!(&request[cut + 4..], compressed.payload());
    }
    let paths = queue.segment_paths(SpoolClass::MediumWindow).unwrap();
    let saved = std::fs::read_to_string(&paths[0]).unwrap();
    assert_eq!(saved.matches("delivery-unknown").count(), 2);
    assert_eq!(saved.matches(r#""tag":9"#).count(), 2);
    std::fs::remove_dir_all(root).unwrap();
}
