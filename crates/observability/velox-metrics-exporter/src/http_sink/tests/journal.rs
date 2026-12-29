use super::*;
use velox_spool::SpoolWriteLimits;

#[tokio::test]
async fn commit_profile_only_retires_a_batch_for_its_own_receipt() {
    for matching in [false, true] {
        let dir = root();
        let mut queue = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
        let (url, server) = mock_response("200 OK", JSON, move |url, request| {
            let (headers, body) = std::str::from_utf8(request)
                .unwrap()
                .split_once("\r\n\r\n")
                .unwrap();
            let header = |name: &str| {
                headers
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .unwrap()
                    .1
                    .trim()
            };
            assert_eq!(header("X-Velox-Receipt"), "commit-v1");
            if !matching {
                return Some("{}".to_owned());
            }
            let otlp: Value = serde_json::from_str(body).unwrap();
            let spans = otlp["resourceSpans"][0]["scopeSpans"][0]["spans"]
                .as_array()
                .unwrap();
            let receipt = json!({"veloxCommit": {
                "version":1, "sequence":1, "chainSha256":"a".repeat(64),
                "deliveryId":header("Idempotency-Key"), "count":spans.len(),
                "wireSha256":format!("{:x}", Sha256::digest(body)),
                "endpointSha256":format!("{:x}", Sha256::digest(url))
            }});
            Some(receipt.to_string())
        });
        // Exercise receipt negotiation on loopback. The mTLS fixture covers identity.
        let mut sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
        sink.commit_receipt = true;
        let (batch, compressed) = preflight::batch(36, true);
        let result = sink
            .send(
                ExportOutcome::SendBatchCompressed {
                    batch: batch.clone(),
                    compressed,
                },
                &mut queue,
            )
            .await;
        server.only_request();
        let class = SpoolClass::MediumWindow;
        let ledger = queue.delivery_ledger(class).unwrap();
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger[0].count, 2);
        if matching {
            assert_eq!(result.unwrap(), SinkReceipt::AcceptedByHttpEndpoint);
            assert_eq!(ledger[0].state, DeliveryState::Accepted);
            assert!(queue.segment_paths(class).unwrap().is_empty());
        } else {
            assert!(matches!(result, Err(SinkError::Rejected(code)) if code == "invalid_response"));
            assert_eq!(ledger[0].state, DeliveryState::Unknown);
            assert_saved_events(&queue, class, "delivery-unknown", batch.events());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn losing_the_response_preserves_the_attempt_across_restart() {
    let dir = root();
    let mut queue = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
    let (url, server) = mock_response("200 OK", JSON, |_, _| None);
    let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
    let result = sink.send(observed(442), &mut queue).await;
    assert!(matches!(result, Err(SinkError::Client(_))));
    drop(queue);
    check_unknown_after_restart(&dir, &sink, server).await;
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_successful_response_cannot_mask_a_failed_receipt_write() {
    let dir = root();
    let class = SpoolClass::SecurityAudit;
    let ExportOutcome::SendImmediateRaw(event) = observed(442) else {
        panic!("expected an urgent span");
    };
    // Measure a journal entry for the same event. The endpoint and wire are
    // represented by fixed-size digests. Leave no room for a replacement file.
    let mut probe = PersistentTelemetryQueue::new(dir.join("size"), dir.join("unused"));
    let input = records(slice::from_ref(&event)).unwrap();
    let pending = probe
        .stage_http(class, &input, b"endpoint", b"wire")
        .unwrap();
    assert!(pending.is_some());
    let size = std::fs::metadata(&probe.delivery_ledger(class).unwrap()[0].path)
        .unwrap()
        .len();
    let mut queue = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"))
        .with_write_limits(SpoolWriteLimits {
            class_bytes: [size; SpoolClass::ALL.len()],
            max_attempt_bytes: u64::MAX,
            window: Duration::from_secs(1),
        })
        .unwrap();
    let (url, server) = mock("200 OK", "{}");
    let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
    let result = sink
        .send(ExportOutcome::SendImmediateRaw(event), &mut queue)
        .await;
    assert!(matches!(result, Err(SinkError::Spool(e)) if e.kind() == io::ErrorKind::StorageFull));
    assert_eq!(queue.write_stats().unwrap().quota_rejections, 1);
    drop(queue);
    check_unknown_after_restart(&dir, &sink, server).await;
    std::fs::remove_dir_all(dir).unwrap();
}

async fn check_unknown_after_restart(
    dir: &std::path::Path,
    sink: &ResilientOtlpHttpSink,
    server: MockServer,
) {
    let mut queue = PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
    let class = SpoolClass::SecurityAudit;
    let ledger = queue.delivery_ledger(class).unwrap();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].state, DeliveryState::Unknown);
    let saved = std::fs::read(&ledger[0].path).unwrap();
    let result = sink.send(observed(442), &mut queue).await;
    assert!(matches!(result, Err(SinkError::Rejected(code)) if code == "duplicate_delivery"));
    assert_eq!(queue.delivery_ledger(class).unwrap(), ledger);
    assert_eq!(std::fs::read(&ledger[0].path).unwrap(), saved);
    server.only_request();
}
