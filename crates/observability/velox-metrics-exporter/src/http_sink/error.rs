//! Typed access to the rejection codes already used by probes and callers.
use super::SinkError;
use reqwest::StatusCode;
use std::{error::Error, fmt};

/// A borrowed classification of [`SinkError::Rejected`].
///
/// A rejection alone does not establish whether the endpoint received a
/// request. Consult the delivery ledger before reconciling a batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum RejectionKind<'a> {
    UntrustedTime,
    /// Host time could not be verified before staging.
    UnverifiedHostTime,
    /// Authorization expired after staging but before sending.
    ExpiredHostTime,
    BatchMismatch,
    InvalidSpan,
    MissingWireBody,
    DuplicateDelivery,
    InvalidDeliveryId,
    InvalidResponse,
    OversizeResponse,
    PartialSuccess,
    HttpStatus(u16),
    /// A code supplied by a caller or a newer version.
    Other(&'a str),
}

impl<'a> RejectionKind<'a> {
    fn from_code(code: &'a str) -> Self {
        match code {
            "untrusted_time" => Self::UntrustedTime,
            "unverified_host_time" => Self::UnverifiedHostTime,
            "expired_host_time" => Self::ExpiredHostTime,
            "batch_mismatch" => Self::BatchMismatch,
            "invalid_span" => Self::InvalidSpan,
            "missing_wire_body" => Self::MissingWireBody,
            "duplicate_delivery" => Self::DuplicateDelivery,
            "invalid_delivery_id" => Self::InvalidDeliveryId,
            "invalid_response" => Self::InvalidResponse,
            "oversize_response" => Self::OversizeResponse,
            "partial_success" => Self::PartialSuccess,
            _ => code
                .strip_prefix("http_")
                .and_then(|n| StatusCode::from_bytes(n.as_bytes()).ok())
                .map_or(Self::Other(code), |s| Self::HttpStatus(s.as_u16())),
        }
    }

    pub(super) fn rejected(self) -> SinkError {
        let code = match self {
            Self::UntrustedTime => "untrusted_time",
            Self::UnverifiedHostTime => "unverified_host_time",
            Self::ExpiredHostTime => "expired_host_time",
            Self::BatchMismatch => "batch_mismatch",
            Self::InvalidSpan => "invalid_span",
            Self::MissingWireBody => "missing_wire_body",
            Self::DuplicateDelivery => "duplicate_delivery",
            Self::InvalidDeliveryId => "invalid_delivery_id",
            Self::InvalidResponse => "invalid_response",
            Self::OversizeResponse => "oversize_response",
            Self::PartialSuccess => "partial_success",
            Self::HttpStatus(status) => return SinkError::Rejected(format!("http_{status}")),
            Self::Other(code) => code,
        };
        SinkError::Rejected(code.to_owned())
    }
}

impl SinkError {
    /// Classifies a rejection without copying its code. Other error variants
    /// return `None`. Unknown codes remain available as [`RejectionKind::Other`].
    ///
    /// ```
    /// use velox_metrics_exporter::{RejectionKind, SinkError};
    ///
    /// let error = SinkError::Rejected("http_503".into());
    /// assert_eq!(error.rejection_kind(), Some(RejectionKind::HttpStatus(503)));
    /// assert_eq!(SinkError::InvalidEndpoint.rejection_kind(), None);
    /// ```
    pub fn rejection_kind(&self) -> Option<RejectionKind<'_>> {
        match self {
            Self::Rejected(code) => Some(RejectionKind::from_code(code)),
            _ => None,
        }
    }
}

impl fmt::Display for SinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEndpoint => f.write_str("invalid OTLP endpoint"),
            Self::Client(_) => f.write_str("OTLP HTTP client failed"),
            Self::Serialize(_) => f.write_str("OTLP JSON conversion failed"),
            Self::Spool(_) => f.write_str("OTLP spool operation failed"),
            Self::Rejected(code) => match RejectionKind::from_code(code) {
                RejectionKind::Other(_) => f.write_str("OTLP delivery rejected"),
                _ => write!(f, "OTLP delivery rejected ({code})"),
            },
        }
    }
}

impl Error for SinkError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Client(e) => Some(e),
            Self::Serialize(e) => Some(e),
            Self::Spool(e) => Some(e),
            Self::InvalidEndpoint | Self::Rejected(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RejectionKind::*;

    #[test]
    fn rejection_kinds_round_trip_through_existing_codes() {
        for (kind, code) in [
            (UntrustedTime, "untrusted_time"),
            (UnverifiedHostTime, "unverified_host_time"),
            (ExpiredHostTime, "expired_host_time"),
            (BatchMismatch, "batch_mismatch"),
            (InvalidSpan, "invalid_span"),
            (MissingWireBody, "missing_wire_body"),
            (DuplicateDelivery, "duplicate_delivery"),
            (InvalidDeliveryId, "invalid_delivery_id"),
            (InvalidResponse, "invalid_response"),
            (OversizeResponse, "oversize_response"),
            (PartialSuccess, "partial_success"),
            (HttpStatus(202), "http_202"),
            (HttpStatus(503), "http_503"),
        ] {
            let error = kind.rejected();
            assert_eq!(error.rejection_kind(), Some(kind));
            let super::SinkError::Rejected(actual) = error else {
                panic!("expected rejection")
            };
            assert_eq!(actual, code);
        }
    }
}
