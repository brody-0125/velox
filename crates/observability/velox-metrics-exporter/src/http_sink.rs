use crate::{export_pipeline::span_from_event, otlp_json::resource_spans, ExportOutcome};
use reqwest::{Client, Url};
use serde_json::{json, Value};
use std::{io, slice, time::Duration};
use velox_bridge::GuardedEvent;
use velox_os_adapters::host_clock::{self, ClockEvidence};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};

mod receipt;
mod writer;
use writer::Store;
pub use writer::{SpoolWriter, WriterMetrics};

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
    off_host: bool,
    commit_receipt: bool,
}
impl ResilientOtlpHttpSink {
    pub fn new(endpoint: &str, timeout_ms: u64, wire: WireFormat) -> Result<Self, SinkError> {
        Self::build(endpoint, timeout_ms, wire, None)
    }
    /// Explicit CA and client identity. The client key comes from the caller's
    /// trust store. It is never copied into the delivery record.
    pub fn new_mutual_tls(
        endpoint: &str,
        timeout_ms: u64,
        wire: WireFormat,
        ca_pem: &[u8],
        identity_pem: &[u8],
    ) -> Result<Self, SinkError> {
        if ca_pem.len() > 1024 * 1024 || identity_pem.len() > 1024 * 1024 {
            return Err(SinkError::InvalidEndpoint);
        }
        let ca = reqwest::Certificate::from_pem(ca_pem).map_err(|_| SinkError::InvalidEndpoint)?;
        let identity =
            reqwest::Identity::from_pem(identity_pem).map_err(|_| SinkError::InvalidEndpoint)?;
        Self::build(endpoint, timeout_ms, wire, Some((ca, identity)))
    }
    /// Opt-in Velox commit-v1 profile. Require an mTLS peer to bind its
    /// acknowledgement to the staged OTLP request. A matching response
    /// remains an endpoint assertion until independent restoration and review.
    pub fn new_committing_otlp(
        endpoint: &str,
        timeout_ms: u64,
        ca_pem: &[u8],
        identity_pem: &[u8],
    ) -> Result<Self, SinkError> {
        let mut sink = Self::new_mutual_tls(
            endpoint,
            timeout_ms,
            WireFormat::OtlpJson,
            ca_pem,
            identity_pem,
        )?;
        sink.commit_receipt = true;
        Ok(sink)
    }
    fn build(
        endpoint: &str,
        timeout_ms: u64,
        wire: WireFormat,
        credentials: Option<(reqwest::Certificate, reqwest::Identity)>,
    ) -> Result<Self, SinkError> {
        let u = Url::parse(endpoint).map_err(|_| SinkError::InvalidEndpoint)?;
        let local = matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
        if timeout_ms == 0
            || (!local && credentials.is_none())
            || !(u.scheme() == "https" || u.scheme() == "http" && local && credentials.is_none())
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
        let mut builder = Client::builder();
        if u.host_str() == Some("localhost") {
            let port = u
                .port_or_known_default()
                .ok_or(SinkError::InvalidEndpoint)?;
            builder = builder.resolve(
                "localhost",
                std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            );
        }
        if let Some((ca, identity)) = credentials {
            builder = builder
                .https_only(true)
                .tls_built_in_root_certs(false)
                .add_root_certificate(ca)
                .identity(identity);
        }
        let client = builder
            .timeout(Duration::from_millis(timeout_ms))
            .no_proxy()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(SinkError::Client)?;
        Ok(Self {
            client,
            endpoint: u,
            wire,
            off_host: !local,
            commit_receipt: false,
        })
    }
    pub async fn send(
        &self,
        outcome: ExportOutcome,
        spool: &mut PersistentTelemetryQueue,
    ) -> Result<SinkReceipt, SinkError> {
        self.send_with_time(outcome, spool, None).await
    }
    /// For off-host HTTP, refresh host time outside the async executor and
    /// provide it here. This cannot upgrade a previous synthetic observation.
    pub async fn send_with_time(
        &self,
        outcome: ExportOutcome,
        spool: &mut PersistentTelemetryQueue,
        current: Option<&ClockEvidence>,
    ) -> Result<SinkReceipt, SinkError> {
        self.send_checked(outcome, Store::Inline(spool), current, false)
            .await
    }

    /// Opt in to a second local chronyd reading on the Tokio blocking pool
    /// after the journal is durable. Both checks are mandatory, even on
    /// loopback. No retry or timestamp upgrade occurs on a failed check.
    pub async fn send_with_time_recheck(
        &self,
        outcome: ExportOutcome,
        spool: &mut PersistentTelemetryQueue,
        current: &ClockEvidence,
    ) -> Result<SinkReceipt, SinkError> {
        self.send_checked(outcome, Store::Inline(spool), Some(current), true)
            .await
    }

    async fn send_checked(
        &self,
        outcome: ExportOutcome,
        mut spool: Store<'_>,
        current: Option<&ClockEvidence>,
        recheck: bool,
    ) -> Result<SinkReceipt, SinkError> {
        let (events, gateway, urgent) = match &outcome {
            ExportOutcome::Dropped | ExportOutcome::Buffered => return Ok(SinkReceipt::NoSend),
            ExportOutcome::LocalOnly(e) => {
                persist(&mut spool, slice::from_ref(e), true, "local-only").await?;
                return Ok(SinkReceipt::LocallyPersisted);
            }
            ExportOutcome::SendImmediateRaw(e) => (slice::from_ref(e), None, true),
            ExportOutcome::SendBatchCompressed { batch, compressed } => {
                let gateway =
                    (self.wire == WireFormat::VeloxZstdGateway).then_some((batch, compressed));
                (batch.events(), gateway, false)
            }
        };
        // ExportOutcome is public. Validate the actual records and bytes being sent
        // even when they were assembled outside OtlpExportPipeline.
        if events.iter().any(|e| !e.time_trusted()) {
            persist(&mut spool, events, urgent, "local-only").await?;
            return Err(SinkError::Rejected("untrusted_time".into()));
        }
        let needs_clock = self.off_host || recheck;
        let clock_ok = || !needs_clock || current.is_some_and(ClockEvidence::trusted_now);
        if needs_clock && (!clock_ok() || events.iter().any(|e| !e.host_time_checked())) {
            persist(&mut spool, events, urgent, "not-sent").await?;
            return Err(SinkError::Rejected("unverified_host_time".into()));
        }
        // Retain the checked envelopes until an endpoint acceptance is observed.
        let request = self.client.post(self.endpoint.clone()).header(
            "X-Velox-Priority",
            if urgent { "critical-audit" } else { "normal" },
        );
        let request = match gateway {
            Some((original, batch)) => {
                if !batch.time_trusted() || !batch.matches_batch(original) {
                    persist(&mut spool, events, urgent, "not-sent").await?;
                    return Err(SinkError::Rejected("batch_mismatch".into()));
                }
                request
                    .header("Content-Type", "application/x-ndjson")
                    .header("Content-Encoding", "zstd")
                    .header("X-Velox-Dict-Id", batch.dict_id().to_string())
                    .header("X-Velox-Dict-Sha256", batch.dict_sha256())
                    .header("X-Velox-Original-Len", batch.original_len().to_string())
                    .body(batch.payload().to_vec())
            }
            None => {
                let spans: Result<Vec<Value>, _> = events.iter().map(span_from_event).collect();
                let spans = spans.map_err(SinkError::Serialize)?;
                if spans.iter().any(|s| !s.is_object()) {
                    persist(&mut spool, events, urgent, "not-sent").await?;
                    return Err(SinkError::Rejected("invalid_span".into()));
                }
                request.json(&resource_spans(spans))
            }
        };
        let mut request = request.build().map_err(SinkError::Client)?;
        if self.commit_receipt {
            request.headers_mut().insert(
                "X-Velox-Receipt",
                reqwest::header::HeaderValue::from_static("commit-v1"),
            );
        }
        let wire = request
            .body()
            .and_then(reqwest::Body::as_bytes)
            .ok_or_else(|| SinkError::Rejected("missing_wire_body".into()))?;
        let records = records(events)?;
        if let ExportOutcome::SendBatchCompressed { batch, .. } = &outcome {
            if !batch.claim_delivery() {
                return Err(SinkError::Rejected("duplicate_delivery".into()));
            }
        }
        let endpoint = self.endpoint.as_str().as_bytes();
        let pending = match &mut spool {
            Store::Inline(queue) => queue.stage_http(class(urgent), &records, endpoint, wire),
            Store::Dedicated(_) => {
                let endpoint = endpoint.to_vec();
                let wire = wire.to_vec();
                spool
                    .apply(move |q| q.stage_http(class(urgent), &records, &endpoint, &wire))
                    .await
            }
        }
        .map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                SinkError::Rejected("duplicate_delivery".into())
            } else {
                SinkError::Spool(e)
            }
        })?;
        let Some(pending) = pending else {
            return Ok(SinkReceipt::LocallyPersisted);
        };
        request.headers_mut().insert(
            "Idempotency-Key",
            pending
                .id()
                .parse()
                .map_err(|_| SinkError::Rejected("invalid_delivery_id".into()))?,
        );
        // No HTTP operation has started. Distinguish this case from an
        // ambiguous transport failure without removing the duplicate barrier.
        let authorized = if recheck {
            match (tokio::runtime::Handle::try_current(), current) {
                (Ok(handle), Some(prior)) => handle
                    .spawn_blocking(host_clock::measure)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|next| next.trusted_successor_of(prior)),
                _ => false,
            }
        } else {
            clock_ok()
        };
        if !authorized {
            spool
                .apply(move |q| q.expire_http_before_send(pending))
                .await
                .map_err(SinkError::Spool)?;
            return Err(SinkError::Rejected("expired_host_time".into()));
        }
        let response = self
            .client
            .execute(request)
            .await
            .map_err(SinkError::Client)?;
        let response_sha256 =
            receipt::check(response, self.commit_receipt.then_some(&pending)).await?;
        spool
            .apply(move |q| q.acknowledge_http(pending, response_sha256))
            .await
            .map_err(SinkError::Spool)?;
        Ok(SinkReceipt::AcceptedByHttpEndpoint)
    }
}
fn class(urgent: bool) -> SpoolClass {
    if urgent {
        SpoolClass::SecurityAudit
    } else {
        SpoolClass::MediumWindow
    }
}
fn records(events: &[GuardedEvent]) -> Result<Vec<Value>, SinkError> {
    events
        .iter()
        .map(|e| {
            let decoded: Value =
                serde_json::from_slice(e.payload()).map_err(SinkError::Serialize)?;
            Ok(json!({"key":e.key(),"event":decoded}))
        })
        .collect()
}
async fn persist(
    queue: &mut Store<'_>,
    events: &[GuardedEvent],
    urgent: bool,
    delivery: &str,
) -> Result<(), SinkError> {
    let mut items = records(events)?;
    for item in &mut items {
        item["delivery"] = json!(delivery);
    }
    queue
        .apply(move |q| q.append_records(class(urgent), &items, Some(true)))
        .await
        .map_err(SinkError::Spool)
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
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(1);
        observed(SEQ.fetch_add(1, Ordering::Relaxed))
    }
    fn observed(seq: u64) -> ExportOutcome {
        let dict = b"traceId resourceSpans telemetry";
        let hash = format!("{:x}", Sha256::digest(dict));
        let mut p = OtlpExportPipeline::new(10000, 16384, 500, dict, 7, &hash, 1).unwrap();
        let i = SpanSampleInput {
            ctx: OtelTraceContext::root(1, seq, 1).unwrap(),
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
    fn mock(
        status: &'static str,
        body: &'static str,
    ) -> (String, std::thread::JoinHandle<Vec<u8>>) {
        mock_response(
            status,
            "Content-Type: application/json\r\n",
            body.to_owned(),
        )
    }

    fn mock_response(
        status: &'static str,
        headers: &'static str,
        body: String,
    ) -> (String, std::thread::JoinHandle<Vec<u8>>) {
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
            write!(s,"HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            data
        });
        (url, t)
    }
    fn root() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static DIR: AtomicU64 = AtomicU64::new(1);
        std::env::temp_dir().join(format!(
            "velox-otlp-{}-{}-{}",
            std::process::id(),
            DIR.fetch_add(1, Ordering::Relaxed),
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
        let text = String::from_utf8(t.join().unwrap()).unwrap();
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
    async fn only_clear_http_receipts_release_checked_events() {
        let root = root();
        let mut queue = PersistentTelemetryQueue::new(root.join("p"), root.join("f"));
        let json = "Content-Type: application/json; charset=utf-8\r\n";
        let mut cases = vec![
            ("202 Accepted", json, "{}".to_owned(), false),
            ("200 OK", "", "{}".to_owned(), false),
            (
                "200 OK",
                "Content-Type: text/plain\r\n",
                "{}".to_owned(),
                false,
            ),
            (
                "200 OK",
                "Content-Type: application/json\r\nContent-Type: text/plain\r\n",
                "{}".to_owned(),
                false,
            ),
            ("200 OK", json, format!("{{}}{}", " ".repeat(65534)), true),
            ("200 OK", json, format!("{{}}{}", " ".repeat(65535)), false),
        ];
        for (body, accepted) in [
            (r#"{"partialSuccess":false}"#, false),
            (
                r#"{"partialSuccess":{"rejectedSpans":0,"rejectedSpans":"0"}}"#,
                false,
            ),
            (
                r#"{"partialSuccess":{"rejectedSpans":1},"partialSuccess":{}}"#,
                false,
            ),
            (
                r#"{"partialSuccess":{"rejectedSpans":"0","errorMessage":"warning"}}"#,
                true,
            ),
            (r#"{"partialSuccess":{"errorMessage":"warning"}}"#, true),
            (
                r#"{"partialSuccess":{"rejectedSpans":2,"errorMessage":"private-server-text"}}"#,
                false,
            ),
        ] {
            cases.push(("200 OK", json, body.to_owned(), accepted));
        }
        let mut uncertain = 0;
        for (status, headers, body, accepted) in cases {
            let (url, t) = mock_response(status, headers, body);
            let sink = ResilientOtlpHttpSink::new(&url, 5000, WireFormat::OtlpJson).unwrap();
            let result = sink.send(outcome(), &mut queue).await;
            t.join().unwrap();
            assert_eq!(
                matches!(result, Ok(SinkReceipt::AcceptedByHttpEndpoint)),
                accepted,
                "{status} {headers} {result:?}"
            );
            if !accepted {
                assert!(matches!(result, Err(SinkError::Rejected(_))));
                assert!(!format!("{result:?}").contains("private-server-text"));
                uncertain += 1;
            }
        }
        let files = queue.segment_paths(SpoolClass::SecurityAudit).unwrap();
        let mut records = 0;
        for path in files {
            let data = std::fs::read_to_string(path).unwrap();
            assert!(!data.contains("private-server-text"));
            for line in data.lines() {
                let record: Value = serde_json::from_str(line).unwrap();
                assert_eq!(record["delivery"], "delivery-unknown");
                assert_eq!(record["event"]["span"]["name"], "collect");
                records += 1;
            }
        }
        assert_eq!(records, uncertain);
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
        let raw = String::from_utf8(t.join().unwrap()).unwrap();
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
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn rejects_nonlocal_cleartext() {
        assert!(ResilientOtlpHttpSink::new(
            "https://example.com/v1/traces",
            10,
            WireFormat::OtlpJson
        )
        .is_err());
        assert!(ResilientOtlpHttpSink::new_mutual_tls(
            "https://example.com/v1/traces",
            10,
            WireFormat::OtlpJson,
            b"invalid",
            b"invalid"
        )
        .is_err());
        assert!(ResilientOtlpHttpSink::new(
            "http://example.com/v1/traces",
            10,
            WireFormat::OtlpJson
        )
        .is_err());
    }

    mod preflight;
    mod writer;
}
