//! Acceptance at the HTTP endpoint only. Never return server text as a reason.
use super::SinkError;
use reqwest::{header::CONTENT_TYPE, Response, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use velox_contracts::parse_unique_json;

const MAX_RECEIPT_BYTES: usize = 64 * 1024;

fn invalid() -> SinkError {
    SinkError::Rejected("invalid_response".into())
}

pub(super) async fn check(mut response: Response) -> Result<String, SinkError> {
    if response.status() != StatusCode::OK {
        return Err(SinkError::Rejected(format!(
            "http_{}",
            response.status().as_u16()
        )));
    }
    let mut types = response.headers().get_all(CONTENT_TYPE).iter();
    let media = types
        .next()
        .and_then(|v| v.to_str().ok())
        .ok_or_else(invalid)?;
    if types.next().is_some()
        || media.contains(',')
        || !media
            .split(';')
            .next()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
    {
        return Err(invalid());
    }

    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(SinkError::Client)? {
        if chunk.len() > MAX_RECEIPT_BYTES - data.len() {
            return Err(SinkError::Rejected("oversize_response".into()));
        }
        data.extend_from_slice(&chunk);
    }
    check_body(&data)?;
    Ok(format!("{:x}", Sha256::digest(&data)))
}

fn check_body(data: &[u8]) -> Result<(), SinkError> {
    let value = parse_unique_json(data).map_err(|_| invalid())?;
    let ack = value.as_object().ok_or_else(invalid)?;
    // OTLP/JSON uses lowerCamelCase. Do not mistake a known, incorrectly
    // spelled rejection for a full success. Other extension fields are ignored.
    if ack.contains_key("partial_success") {
        return Err(invalid());
    }
    let Some(partial) = ack.get("partialSuccess") else {
        return Ok(());
    };
    let fields = partial.as_object().ok_or_else(invalid)?;
    if fields.contains_key("rejected_spans") || fields.contains_key("error_message") {
        return Err(invalid());
    }
    // Proto3 may omit the default zero in warning-only responses.
    let count = match fields.get("rejectedSpans") {
        None => 0,
        Some(Value::String(s)) if s.bytes().all(|b| b.is_ascii_digit()) => {
            s.parse::<i64>().map_err(|_| invalid())?
        }
        Some(n) => n.as_i64().ok_or_else(invalid)?,
    };
    if count > 0 {
        return Err(SinkError::Rejected("partial_success".into()));
    }
    if count != 0
        || !fields
            .get("errorMessage")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_extensions_and_warnings_with_zero_rejections() {
        for body in [
            "{}",
            r#"{"future":{"value":1}}"#,
            r#"{"partialSuccess":{"rejectedSpans":0,"errorMessage":"warning"}}"#,
            r#"{"partialSuccess":{"rejectedSpans":"0","errorMessage":"warning"}}"#,
            r#"{"partialSuccess":{"errorMessage":"warning","extension":true}}"#,
        ] {
            assert!(check_body(body.as_bytes()).is_ok(), "{body}");
        }
    }

    #[test]
    fn malformed_or_ambiguous_receipts_never_confirm_delivery() {
        for body in [
            "",
            "[]",
            "null",
            "{}{}",
            r#"{"partialSuccess":null}"#,
            r#"{"partialSuccess":{}}"#,
            r#"{"partial_success":{"rejected_spans":1}}"#,
            r#"{"partialSuccess":{"rejected_spans":1,"errorMessage":"text"}}"#,
            r#"{"partialSuccess":{"rejectedSpans":"0","errorMessage":" "}}"#,
            r#"{"partialSuccess":{"rejectedSpans":0,"errorMessage":123}}"#,
            r#"{"partialSuccess":{"rejectedSpans":"-1","errorMessage":"text"}}"#,
            r#"{"partialSuccess":{"rejectedSpans":-1,"errorMessage":"text"}}"#,
            r#"{"partialSuccess":{"rejectedSpans":0.2,"errorMessage":"text"}}"#,
            r#"{"partialSuccess":{"rejectedSpans":true,"errorMessage":"text"}}"#,
            r#"{"partialSuccess":{"rejectedSpans":"9223372036854775808"}}"#,
            r#"{"partialSuccess":{"rejectedSpans":1,"rejected\u0053pans":0,"errorMessage":"text"}}"#,
        ] {
            assert!(
                matches!(check_body(body.as_bytes()), Err(SinkError::Rejected(ref s)) if s == "invalid_response"),
                "{body}"
            );
        }
        for count in ["1", r#""2""#] {
            let body = format!(r#"{{"partialSuccess":{{"rejectedSpans":{count}}}}}"#);
            assert!(
                matches!(check_body(body.as_bytes()), Err(SinkError::Rejected(ref s)) if s == "partial_success")
            );
        }
    }
}
