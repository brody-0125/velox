use std::{error::Error, io};
use velox_metrics_exporter::{RejectionKind, SinkError};

#[test]
fn existing_string_matches_and_typed_access_agree() {
    let error = SinkError::Rejected("http_503".into());
    assert!(matches!(&error, SinkError::Rejected(code) if code == "http_503"));
    assert_eq!(error.rejection_kind(), Some(RejectionKind::HttpStatus(503)));
    assert!(error.to_string().contains("http_503"));
    assert!(error.source().is_none());
}

#[test]
fn unknown_codes_are_borrowed_and_omitted_from_display() {
    for code in [
        "http_0503",
        "http_000",
        "http_x",
        "future_reason",
        "private-server-text",
    ] {
        let error = SinkError::Rejected(code.into());
        assert_eq!(error.rejection_kind(), Some(RejectionKind::Other(code)));
        assert!(!error.to_string().contains(code));
    }
}

#[test]
fn wrapped_errors_preserve_their_sources() {
    let client = reqwest::Client::new()
        .get("invalid-url")
        .build()
        .unwrap_err();
    let json = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
    fn check<T: Error + 'static>(error: SinkError) {
        assert!(error.rejection_kind().is_none());
        assert!(error.source().unwrap().downcast_ref::<T>().is_some());
        assert!(!error.to_string().contains("private-path"));
    }
    check::<reqwest::Error>(SinkError::Client(client));
    check::<serde_json::Error>(SinkError::Serialize(json));
    check::<io::Error>(SinkError::Spool(io::Error::other("private-path")));
    assert!(SinkError::InvalidEndpoint.source().is_none());
    assert!(SinkError::InvalidEndpoint.rejection_kind().is_none());
}
