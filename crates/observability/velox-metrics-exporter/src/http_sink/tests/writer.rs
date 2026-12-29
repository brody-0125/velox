use super::*;

#[tokio::test]
async fn receipt_and_partial_rejection_survive_writer_restart() {
    for (body, expected) in [
        ("{}", DeliveryState::Accepted),
        (
            r#"{"partialSuccess":{"rejectedSpans":"1"}}"#,
            DeliveryState::Unknown,
        ),
    ] {
        let dir = root();
        let make = || PersistentTelemetryQueue::new(dir.join("p"), dir.join("f"));
        let (url, server) = mock("200 OK", body);
        let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
        let w = SpoolWriter::start(make(), 1).unwrap();
        let result = w.send(&sink, observed(123)).await;
        if expected == DeliveryState::Accepted {
            assert_eq!(result.unwrap(), SinkReceipt::AcceptedByHttpEndpoint);
        } else {
            assert!(matches!(result, Err(SinkError::Rejected(code)) if code == "partial_success"));
        }
        let m = w.metrics();
        assert_eq!(
            m.completed,
            if expected == DeliveryState::Accepted {
                2
            } else {
                1
            }
        );
        assert_eq!(m.submitted, m.completed);
        assert_eq!(m.io_errors, 0);
        assert_eq!(m.depth, 0);
        assert_eq!(m.high_water, 1);
        w.shutdown().await.unwrap();
        let q = make();
        let ledger = q.delivery_ledger(SpoolClass::SecurityAudit).unwrap();
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger[0].state, expected);
        let saved = std::fs::read(&ledger[0].path).unwrap();
        let w = SpoolWriter::start(q, 1).unwrap();
        assert!(
            matches!(w.send(&sink,observed(123)).await,Err(SinkError::Rejected(s)) if s=="duplicate_delivery")
        );
        assert_eq!(w.metrics().io_errors, 1);
        w.shutdown().await.unwrap();
        assert_eq!(
            ledger,
            make().delivery_ledger(SpoolClass::SecurityAudit).unwrap()
        );
        assert_eq!(std::fs::read(&ledger[0].path).unwrap(), saved);
        server.only_request();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn failed_stage_cannot_open_a_connection() {
    let dir = root();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1/traces", listener.local_addr().unwrap());
    let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
    let q = PersistentTelemetryQueue::with_policy(
        dir.join("p"),
        dir.join("f"),
        velox_spool::SpoolRetentionPolicy {
            max_file_bytes: 1,
            max_rotated_files: 0,
        },
    );
    let w = SpoolWriter::start(q, 1).unwrap();
    assert!(matches!(
        w.send(&sink, observed(404)).await,
        Err(SinkError::Spool(_))
    ));
    assert_eq!(w.metrics().io_errors, 1);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let q = w.shutdown().await.unwrap();
    assert!(q
        .delivery_ledger(SpoolClass::SecurityAudit)
        .unwrap()
        .is_empty());
}
