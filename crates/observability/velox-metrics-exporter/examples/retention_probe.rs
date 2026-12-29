//! Synthetic client for scripts/test-time-retention.sh. Run only inside its
//! private namespace. The address, identity paths and signal are fixed.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::TcpListener,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use velox_metrics_exporter::http_sink::SpoolWriter;
use velox_metrics_exporter::{
    ExportOutcome, OtlpExportPipeline, ResilientOtlpHttpSink, SinkError, SinkReceipt,
    SpanObservation, SpanSampleInput,
};
use velox_metrics_ns::OtelTraceContext;
use velox_os_adapters::{host_clock, VehicleOsAdapter};
use velox_spool::PersistentTelemetryQueue;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let seq: u64 = std::env::args().nth(1).unwrap().parse().unwrap();
    let mode = std::env::args().nth(2);
    // A non-loopback address on the namespace's own lo exercises the real
    // off-host gate. Never accept an address or trust root via arguments.
    let _local = TcpListener::bind("192.0.2.3:0").unwrap();
    let mut identity = fs::read("/run/velox-runtime/sender.pem").unwrap();
    identity.extend(fs::read("/run/velox-runtime/sender.key").unwrap());
    let sink = ResilientOtlpHttpSink::new_committing_otlp(
        "https://192.0.2.3:4318/v1/traces",
        3000,
        &fs::read("/run/velox-runtime/ca.pem").unwrap(),
        &identity,
    )
    .unwrap();
    let spool = SpoolWriter::start(
        PersistentTelemetryQueue::new("primary", "fallback"),
        SpoolWriter::DEFAULT_CAPACITY,
    )
    .unwrap();
    let dict = b"telemetry resourceSpans spanId traceId startTimeUnixNano";
    let hash = format!("{:x}", Sha256::digest(dict));
    let mut pipeline = OtlpExportPipeline::new(10000, 16384, 500, dict, 8, &hash, 1).unwrap();
    let measured = host_clock::measure();
    let paired = mode.as_deref() == Some("pair");
    // Check contributors on the actual probe, even if a prior diagnostic passed.
    let clock = measured.filter(|c| !paired || c.has_minimum_contributors(2));
    let boot = VehicleOsAdapter::read_boottime_ns().unwrap();
    let utc = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap();
    let obs = SpanObservation {
        span_name: "retention_probe",
        canon_signal: "lab_counter",
        start_utc_ns: utc,
        end_utc_ns: utc,
        ingest_boot_ns: boot,
    };
    let mut local = false;
    for span in [1, 2] {
        let sample = SpanSampleInput {
            ctx: OtelTraceContext::root(1, seq, span).unwrap(),
            is_error: false,
            is_quarantined: false,
            is_anti_rollback_err: false,
            shm_drop_delta: 0,
            spool_tmpfs_fallback_delta: 0,
            time_trusted: true,
        };
        match pipeline
            .process_host_span(&sample, obs, boot / 1_000_000, clock.as_ref())
            .unwrap()
        {
            out @ ExportOutcome::LocalOnly(_) => {
                assert_eq!(
                    spool.send(&sink, out).await.unwrap(),
                    SinkReceipt::LocallyPersisted
                );
                local = true;
                break;
            }
            ExportOutcome::Buffered => (),
            _ => panic!("unexpected dispatch"),
        }
    }
    let result = if local {
        "local-only"
    } else {
        let batch = pipeline.flush().unwrap().unwrap();
        if mode.as_deref() == Some("expire") {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let sent = if paired || mode.as_deref() == Some("recheck") {
            spool
                .send_with_time_recheck(&sink, batch, clock.as_ref().unwrap())
                .await
        } else {
            spool.send_with_time(&sink, batch, clock.as_ref()).await
        };
        match sent {
            Ok(SinkReceipt::AcceptedByHttpEndpoint) => "accepted",
            Err(SinkError::Rejected(reason)) if reason == "unverified_host_time" => "expired",
            Err(SinkError::Rejected(reason)) if reason == "expired_host_time" => {
                "expired-after-stage"
            }
            Err(SinkError::Rejected(reason)) if reason == "invalid_response" => "invalid-receipt",
            Err(SinkError::Rejected(reason)) => panic!("unexpected rejection: {reason}"),
            Err(SinkError::Spool(error)) => panic!("journal error: {:?}", error.kind()),
            Err(SinkError::Client(_)) => "no-receipt",
            _ => panic!("unexpected HTTP outcome"),
        }
    };
    eprintln!("spool_writer={}", json!(spool.metrics()));
    spool.shutdown().await.unwrap();
    println!("{}", json!({"result":result,"evidence":measured}));
}
