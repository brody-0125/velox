use crate::{export_pipeline::span_from_event, otlp_json::resource_spans, ExportOutcome};
use reqwest::{Client, Url};
use serde_json::{json, Value};
use std::{io, time::Duration};
use velox_bridge::GuardedEvent;
use velox_spool::{PersistentTelemetryQueue, SpoolClass};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireFormat {
    /// Standard OTLP/HTTP JSON. The custom dictionary batch is decoded locally into resourceSpans.
    OtlpJson,
    /// A Velox-compatible gateway, not an ordinary OTLP collector. The gateway must negotiate dictionary identity.
    VeloxZstdGateway,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinkReceipt {
    NoSend,
    LocallyPersisted,
    AcceptedByHttpEndpoint,
}
#[derive(Debug)]
pub enum SinkError {
    InvalidEndpoint,
    Client(reqwest::Error),
    Serialize(serde_json::Error),
    Rejected(String),
    Spool(io::Error),
}
pub struct ResilientOtlpHttpSink {
    client: Client,
    endpoint: Url,
    wire: WireFormat,
}
impl ResilientOtlpHttpSink {
    pub fn new(endpoint: &str, timeout_ms: u64, wire: WireFormat) -> Result<Self, SinkError> {
        let u = Url::parse(endpoint).map_err(|_| SinkError::InvalidEndpoint)?;
        let local = matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
        if timeout_ms == 0
            || !(u.scheme() == "https" || u.scheme() == "http" && local)
            || !u.username().is_empty()
            || u.password().is_some()
            || u.query().is_some()
            || u.fragment().is_some()
            || u.host_str().is_none()
        {
            return Err(SinkError::InvalidEndpoint);
        }
        if wire == WireFormat::OtlpJson && u.path() != "/v1/traces" {
            return Err(SinkError::InvalidEndpoint);
        }
        let client = Client::builder()
            .timeout(Duration::from_millis(timeout_ms))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(SinkError::Client)?;
        Ok(Self {
            client,
            endpoint: u,
            wire,
        })
    }
    pub async fn send(
        &self,
        outcome: ExportOutcome,
        spool: &mut PersistentTelemetryQueue,
    ) -> Result<SinkReceipt, SinkError> {
        let (events, batch, urgent) = match outcome {
            ExportOutcome::Dropped | ExportOutcome::Buffered => return Ok(SinkReceipt::NoSend),
            ExportOutcome::LocalOnly(e) => {
                persist(spool, &[e], true, "local-only")?;
                return Ok(SinkReceipt::LocallyPersisted);
            }
            ExportOutcome::SendImmediateRaw(e) => (vec![e], None, true),
            ExportOutcome::SendBatchCompressed { batch, compressed } => {
                (batch.events().to_vec(), Some(compressed), false)
            }
        };
        // Retain the checked envelopes until an endpoint acceptance is observed.
        let request = self.client.post(self.endpoint.clone()).header(
            "X-Velox-Priority",
            if urgent { "critical-audit" } else { "normal" },
        );
        let request = match (self.wire, batch) {
            (WireFormat::VeloxZstdGateway, Some(batch)) => request
                .header("Content-Type", "application/x-ndjson")
                .header("Content-Encoding", "zstd")
                .header("X-Velox-Dict-Id", batch.dict_id().to_string())
                .header("X-Velox-Dict-Sha256", batch.dict_sha256())
                .header("X-Velox-Original-Len", batch.original_len().to_string())
                .body(batch.payload().to_vec()),
            _ => {
                let spans: Result<Vec<Value>, _> = events.iter().map(span_from_event).collect();
                let spans = spans.map_err(SinkError::Serialize)?;
                request.json(&resource_spans(spans))
            }
        };
        let result = async {
            let mut response = request.send().await.map_err(SinkError::Client)?;
            if !response.status().is_success() {
                return Err(SinkError::Rejected(format!(
                    "http_{}",
                    response.status().as_u16()
                )));
            }
            // An OTLP partial-success response with rejected spans is not a complete acceptance.
            let mut data = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(SinkError::Client)? {
                if data.len().saturating_add(chunk.len()) > 64 * 1024 {
                    return Err(SinkError::Rejected("oversize_response".into()));
                }
                data.extend_from_slice(&chunk);
            }
            let ack: Value = serde_json::from_slice(&data).map_err(SinkError::Serialize)?;
            if !ack.is_object() {
                return Err(SinkError::Rejected("invalid_response".into()));
            }
            if let Some(n) = ack.pointer("/partialSuccess/rejectedSpans") {
                let rejected = n
                    .as_u64()
                    .or_else(|| n.as_str()?.parse().ok())
                    .unwrap_or(u64::MAX);
                if rejected > 0 {
                    return Err(SinkError::Rejected("partial_success".into()));
                }
            }
            Ok(SinkReceipt::AcceptedByHttpEndpoint)
        }
        .await;
        if result.is_err() {
            persist(spool, &events, urgent, "delivery-unknown")?;
        }
        result
    }
}
fn persist(
    queue: &mut PersistentTelemetryQueue,
    events: &[GuardedEvent],
    urgent: bool,
    delivery: &str,
) -> Result<(), SinkError> {
    for e in events {
        let decoded: Value = serde_json::from_slice(e.payload()).map_err(SinkError::Serialize)?;
        queue
            .append_record(
                if urgent {
                    SpoolClass::SecurityAudit
                } else {
                    SpoolClass::MediumWindow
                },
                &json!({"key":e.key(),"event":decoded,"delivery":delivery}),
                Some(true),
            )
            .map_err(SinkError::Spool)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{OtlpExportPipeline, SpanSampleInput};
    use sha2::{Digest, Sha256};
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };
    use velox_metrics_ns::OtelTraceContext;
    fn outcome() -> ExportOutcome {
        let dict = b"traceId resourceSpans telemetry";
        let hash = format!("{:x}", Sha256::digest(dict));
        let mut p = OtlpExportPipeline::new(10000, 16384, 500, dict, 7, &hash, 1).unwrap();
        let i = SpanSampleInput {
            ctx: OtelTraceContext::root(1, 1, 1).unwrap(),
            is_error: true,
            is_quarantined: false,
            is_anti_rollback_err: false,
            shm_drop_delta: 0,
            spool_tmpfs_fallback_delta: 0,
            time_trusted: true,
        };
        p.process_span(
            &i,
            crate::export_pipeline::SpanObservation {
                span_name: "collect",
                start_utc_ns: 1767225600000000000,
                end_utc_ns: 1767225600000001000,
                canon_signal: "speed",
                ingest_boot_ns: 5,
            },
            1,
        )
        .unwrap()
    }
    fn mock(status: &'static str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1/traces", l.local_addr().unwrap());
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut data = Vec::new();
            let mut buf = [0; 4096];
            loop {
                let n = s.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let h = String::from_utf8_lossy(&data[..i]);
                    let len = h
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap();
                    if data.len() >= i + 4 + len {
                        break;
                    }
                }
            }
            write!(s,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            String::from_utf8(data).unwrap()
        });
        (url, t)
    }
    fn root() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "velox-otlp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }
    #[tokio::test]
    async fn actual_http_json_and_partial_rejection() {
        let root = root();
        let mut q = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
        let (url, t) = mock("200 OK", "{}");
        let s = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
        assert_eq!(
            s.send(outcome(), &mut q).await.unwrap(),
            SinkReceipt::AcceptedByHttpEndpoint
        );
        let text = t.join().unwrap();
        assert!(text.contains("resourceSpans"));
        assert!(text.contains("velox-platform"));
        assert!(!text.contains("Content-Encoding: zstd"));
        let (url, t) = mock("200 OK", r#"{"partialSuccess":{"rejectedSpans":"1"}}"#);
        let s = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
        assert!(matches!(
            s.send(outcome(), &mut q).await,
            Err(SinkError::Rejected(_))
        ));
        t.join().unwrap();
        let p = q.segment_paths(SpoolClass::SecurityAudit).unwrap();
        assert_eq!(p.len(), 1);
        assert!(std::fs::read_to_string(&p[0])
            .unwrap()
            .contains("delivery-unknown"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[tokio::test]
    async fn batch_uses_standard_otlp_json_not_custom_encoding() {
        let root = root();
        let mut q = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
        let dict = b"traceId resourceSpans telemetry";
        let hash = format!("{:x}", Sha256::digest(dict));
        let mut p = OtlpExportPipeline::new(10000, 16384, 500, dict, 7, &hash, 1).unwrap();
        for n in 1..=2 {
            let i = SpanSampleInput {
                ctx: OtelTraceContext::root(1, n, 1).unwrap(),
                is_error: false,
                is_quarantined: false,
                is_anti_rollback_err: false,
                shm_drop_delta: 0,
                spool_tmpfs_fallback_delta: 0,
                time_trusted: true,
            };
            p.process_span(
                &i,
                crate::export_pipeline::SpanObservation {
                    span_name: "collect",
                    start_utc_ns: 1767225600000000000,
                    end_utc_ns: 1767225600000001000,
                    canon_signal: "speed",
                    ingest_boot_ns: 5,
                },
                n,
            )
            .unwrap();
        }
        let (url, t) = mock("200 OK", "{}");
        let s = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
        assert_eq!(
            s.send(p.flush().unwrap().unwrap(), &mut q).await.unwrap(),
            SinkReceipt::AcceptedByHttpEndpoint
        );
        let raw = t.join().unwrap();
        let (_, body) = raw.split_once("\r\n\r\n").unwrap();
        let v: Value = serde_json::from_str(body).unwrap();
        assert_eq!(
            v["resourceSpans"][0]["scopeSpans"][0]["spans"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(!raw.to_ascii_lowercase().contains("content-encoding: zstd"));
    }
    #[test]
    fn rejects_nonlocal_cleartext() {
        assert!(ResilientOtlpHttpSink::new(
            "http://example.com/v1/traces",
            10,
            WireFormat::OtlpJson
        )
        .is_err());
    }
}
