//! Dry-run verification for a fixed synthetic compatibility profile. This is
//! not a deployment planner and never reads artifacts or changes a running system.
use super::{local_policy::TrustedTime, valid_id, KeyRole, KeyStatus, Range, TrustKey, Version};
use ed25519_dalek::Signature;
use serde::{Deserialize, Serialize};

const DOMAIN: &[u8] = b"velox:synthetic-compatibility-evidence:v1\0";
const COMPONENTS: [Component; 3] = [
    Component::Runtime,
    Component::DiagnosticContract,
    Component::SignalSchema,
];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Component {
    Runtime,
    DiagnosticContract,
    SignalSchema,
}

impl Component {
    fn dependencies(self) -> &'static [Self] {
        use Component::{DiagnosticContract, SignalSchema};
        match self {
            Self::Runtime => &[DiagnosticContract, SignalSchema],
            DiagnosticContract => &[SignalSchema],
            SignalSchema => &[],
        }
    }
}

/// Expected metadata for a specific component, supplied by the caller.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub component: Component,
    pub version: Version,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    pub component: Component,
    pub supported: Range,
}

/// Inert signed metadata. No path, URL, command, or executable content is accepted.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub schema: u32,
    // Preserve the original signed v1 field name.
    #[serde(rename = "lab_id")]
    pub env_id: String,
    pub key_id: String,
    pub artifact: Artifact,
    pub not_before_utc: u64,
    pub expires_utc: u64,
    pub dependencies: Vec<Dependency>,
}

pub struct SignedMetadata {
    pub metadata: Metadata,
    pub signature: [u8; 64],
}

/// The selected identities and the corresponding signed metadata form one proposed graph.
pub struct Candidate<'a> {
    pub expected: &'a [Artifact],
    pub evidence: &'a [SignedMetadata],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Target,
    Rollback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    WrongCardinality,
    MissingOrDuplicateComponent,
    InvalidMetadata,
    WrongIdentity,
    WrongRole,
    Revoked,
    TimeUnknown,
    OutsideValidityWindow,
    InvalidSignature,
    MissingOrDuplicateDependency,
    IncompatibleDependency(Component),
    RollbackUpgradesComponent,
    RollbackSubstitutesSameVersion,
    RollbackMatchesTarget,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rejected {
    pub side: Side,
    pub component: Option<Component>,
    pub reason: Reason,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum ExternalVerification {
    #[serde(rename = "HOLD")]
    Hold,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Report {
    pub target: [Artifact; 3],
    pub rollback: [Artifact; 3],
    pub external_verification: ExternalVerification,
}

/// Serialize the typed versioned format under the isolated synthetic domain.
pub fn signed_bytes(metadata: &Metadata) -> Result<Vec<u8>, serde_json::Error> {
    let mut bytes = DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(metadata)?);
    Ok(bytes)
}

/// Verify both complete graph snapshots. Metadata signatures do not establish
/// that any artifact exists or that a transition can be performed on real equipment.
pub fn dry_run(
    env_id: &str,
    target: Candidate<'_>,
    rollback: Candidate<'_>,
    key: &TrustKey,
    time: Option<TrustedTime>,
) -> Result<Report, Rejected> {
    let target = validate_graph(env_id, target, key, time, Side::Target)?;
    let rollback = validate_graph(env_id, rollback, key, time, Side::Rollback)?;
    let mut changed = false;
    for (now, previous) in target.iter().zip(&rollback) {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let reason = match previous.version.cmp(&now.version) {
            Greater => Some(Reason::RollbackUpgradesComponent),
            Equal if previous.sha256 != now.sha256 => Some(Reason::RollbackSubstitutesSameVersion),
            Less => {
                changed = true;
                None
            }
            Equal => None,
        };
        if let Some(reason) = reason {
            return Err(Rejected {
                side: Side::Rollback,
                component: Some(previous.component),
                reason,
            });
        }
    }
    if !changed {
        return Err(Rejected {
            side: Side::Rollback,
            component: None,
            reason: Reason::RollbackMatchesTarget,
        });
    }
    Ok(Report {
        target,
        rollback,
        external_verification: ExternalVerification::Hold,
    })
}

fn validate_graph(
    env_id: &str,
    candidate: Candidate<'_>,
    key: &TrustKey,
    time: Option<TrustedTime>,
    side: Side,
) -> Result<[Artifact; 3], Rejected> {
    let reject = |component, reason| Rejected {
        side,
        component,
        reason,
    };
    if candidate.expected.len() != COMPONENTS.len() || candidate.evidence.len() != COMPONENTS.len()
    {
        return Err(reject(None, Reason::WrongCardinality));
    }
    let mut resolved = [candidate.expected[0]; COMPONENTS.len()];
    for (index, component) in COMPONENTS.into_iter().enumerate() {
        let reject = |reason| reject(Some(component), reason);
        let mut expected = candidate
            .expected
            .iter()
            .filter(|a| a.component == component);
        let mut actual = candidate
            .evidence
            .iter()
            .filter(|a| a.metadata.artifact.component == component);
        let (Some(expected), Some(evidence), None, None) = (
            expected.next(),
            actual.next(),
            expected.next(),
            actual.next(),
        ) else {
            return Err(reject(Reason::MissingOrDuplicateComponent));
        };
        let metadata = &evidence.metadata;
        if &metadata.artifact != expected || metadata.env_id != env_id {
            return Err(reject(Reason::WrongIdentity));
        }
        verify(evidence, key, time).map_err(reject)?;
        for dependency in &metadata.dependencies {
            let matched = candidate.expected.iter().any(|a| {
                a.component == dependency.component && dependency.supported.contains(a.version)
            });
            if !matched {
                return Err(reject(Reason::IncompatibleDependency(dependency.component)));
            }
        }
        resolved[index] = *expected;
    }
    Ok(resolved)
}

fn verify(
    evidence: &SignedMetadata,
    key: &TrustKey,
    time: Option<TrustedTime>,
) -> Result<(), Reason> {
    let metadata = &evidence.metadata;
    if metadata.schema != 1
        || !valid_id(&metadata.key_id)
        || !valid_id(&metadata.env_id)
        || metadata.artifact.sha256 == [0; 32]
        || metadata.not_before_utc >= metadata.expires_utc
    {
        return Err(Reason::InvalidMetadata);
    }
    if key.role != KeyRole::CompatibilityEvidence || key.id != metadata.key_id {
        return Err(Reason::WrongRole);
    }
    if key.status == KeyStatus::Revoked {
        return Err(Reason::Revoked);
    }
    let time = time
        .filter(|utc| utc.earliest_utc <= utc.latest_utc)
        .ok_or(Reason::TimeUnknown)?;
    if time.earliest_utc < metadata.not_before_utc.max(key.valid_from)
        || time.latest_utc >= metadata.expires_utc.min(key.valid_until)
    {
        return Err(Reason::OutsideValidityWindow);
    }
    let required = metadata.artifact.component.dependencies();
    if metadata.dependencies.len() != required.len()
        || !required.iter().all(|component| {
            metadata
                .dependencies
                .iter()
                .filter(|d| d.component == *component)
                .count()
                == 1
        })
    {
        return Err(Reason::MissingOrDuplicateDependency);
    }
    if metadata
        .dependencies
        .iter()
        .any(|d| d.supported.min > d.supported.max)
    {
        return Err(Reason::InvalidMetadata);
    }
    let bytes = signed_bytes(metadata).map_err(|_| Reason::InvalidMetadata)?;
    key.key
        .verify_strict(&bytes, &Signature::from_bytes(&evidence.signature))
        .map_err(|_| Reason::InvalidSignature)
}

#[cfg(test)]
mod tests;
