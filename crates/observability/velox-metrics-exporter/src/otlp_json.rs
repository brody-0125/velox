use serde_json::{json, Value};
use velox_metrics_ns::OtelTraceContext;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanError {
    InvalidId,
    InvalidTime,
    InvalidName,
}
pub fn signal_name_valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !name.starts_with("raw_can")
        && !name.starts_with("vin")
        && !name.contains("private_key")
}
pub fn build_otlp_span(
    ctx: &OtelTraceContext,
    name: &str,
    start_unix_ns: u64,
    end_unix_ns: u64,
    reason: Option<&'static str>,
    canon_signal: &str,
    boot_time_ns: u64,
) -> Result<Value, SpanError> {
    if !ctx.valid() {
        return Err(SpanError::InvalidId);
    }
    if start_unix_ns == 0 || end_unix_ns < start_unix_ns {
        return Err(SpanError::InvalidTime);
    }
    if !signal_name_valid(canon_signal) || !signal_name_valid(name) {
        return Err(SpanError::InvalidName);
    }
    let (t, s, p) = ctx.to_hex_ids();
    let mut span = json!({"traceId":t,"spanId":s,"name":name,"kind":1,"startTimeUnixNano":start_unix_ns.to_string(),"endTimeUnixNano":end_unix_ns.to_string(),"status":{"code":if reason.is_some(){2}else{1},"message":reason.unwrap_or("")},"attributes":[{"key":"velox.signal.canon","value":{"stringValue":canon_signal}},{"key":"velox.time.trusted","value":{"boolValue":true}},{"key":"velox.boot_time_ns","value":{"intValue":boot_time_ns.to_string()}}]});
    if let Some(p) = p {
        span["parentSpanId"] = json!(p);
    }
    Ok(span)
}
pub fn resource_spans(spans: Vec<Value>) -> Value {
    // Embedding spans in json! would serialize every owned Value into a new tree.
    let mut body = json!({
        "resourceSpans": [{
            "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "velox-platform"}}]},
            "scopeSpans": [{"scope": {"name": "velox-metrics-exporter"}}]
        }]
    });
    body["resourceSpans"][0]["scopeSpans"][0]["spans"] = Value::Array(spans);
    body
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixture_has_otlp_ids_and_unix_strings() {
        let ctx = OtelTraceContext::root(1, 9, 1).unwrap();
        let s = build_otlp_span(
            &ctx,
            "collect",
            1767225600000000000,
            1767225600000000100,
            None,
            "vehicle_speed",
            100,
        )
        .unwrap();
        assert_eq!(s["traceId"].as_str().unwrap().len(), 32);
        assert!(s.get("parentSpanId").is_none());
        assert!(s["startTimeUnixNano"].is_string());
        assert!(build_otlp_span(&ctx, "collect", 100, 99, None, "vehicle_speed", 3).is_err());
    }

    #[test]
    fn resource_spans_preserves_nested_attributes_and_order() {
        let spans = vec![
            json!({"name": "first", "attributes": [{"key":"v", "value":{"intValue":"42"}}]}),
            json!({"name": "second", "attributes": []}),
        ];
        let body = resource_spans(spans.clone());
        let expected = json!({
            "resourceSpans": [{
                "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "velox-platform"}}]},
                "scopeSpans": [{"scope": {"name": "velox-metrics-exporter"}, "spans": spans}]
            }]
        });
        assert_eq!(
            serde_json::to_vec(&body).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
    }
}
