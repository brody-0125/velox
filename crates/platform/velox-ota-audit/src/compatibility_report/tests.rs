use super::*;
use crate::digest;
use ed25519_dalek::{Signer, SigningKey};

const ENV: &str = "synthetic-env-a";
const NOW: Option<TrustedTime> = Some(TrustedTime {
    earliest_utc: 25,
    latest_utc: 30,
});

fn key() -> (SigningKey, TrustKey) {
    let signer = SigningKey::from_bytes(&[42; 32]);
    let key = TrustKey {
        id: "test-fixture".into(),
        key: signer.verifying_key(),
        status: KeyStatus::Active,
        role: KeyRole::CompatibilityEvidence,
        valid_from: 10,
        valid_until: 100,
    };
    (signer, key)
}

struct Graph {
    expected: [Artifact; 3],
    signed: [SignedMetadata; 3],
}
impl Graph {
    fn new(major: u32, signer: &SigningKey) -> Self {
        let version = Version(major, 0, 0);
        let expected = COMPONENTS.map(|component| Artifact {
            component,
            version,
            sha256: digest(format!("fixture:{component:?}:{major}").as_bytes()),
        });
        let signed = expected.map(|artifact| {
            let dependencies = artifact
                .component
                .dependencies()
                .iter()
                .map(|&component| Dependency {
                    component,
                    supported: Range {
                        min: version,
                        max: version,
                    },
                })
                .collect();
            let metadata = Metadata {
                schema: 1,
                env_id: ENV.into(),
                key_id: "test-fixture".into(),
                artifact,
                dependencies,
                not_before_utc: 20,
                expires_utc: 90,
            };
            let signature = signer.sign(&signed_bytes(&metadata).unwrap()).to_bytes();
            SignedMetadata {
                metadata,
                signature,
            }
        });
        Self { expected, signed }
    }

    fn candidate(&self) -> Candidate<'_> {
        Candidate {
            expected: &self.expected,
            evidence: &self.signed,
        }
    }

    fn resign(&mut self, index: usize, signer: &SigningKey) {
        let evidence = &mut self.signed[index];
        evidence.signature = signer
            .sign(&signed_bytes(&evidence.metadata).unwrap())
            .to_bytes();
    }
}

#[test]
fn reports_two_closed_signed_snapshots_but_keeps_external_verification_on_hold() {
    let (signer, key) = key();
    let mut target = Graph::new(2, &signer);
    let rollback = Graph::new(1, &signer);
    target.expected.swap(0, 2);
    target.signed.swap(1, 2);
    let report = dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW).unwrap();
    assert_eq!(report.target.map(|a| a.component), COMPONENTS);
    assert_eq!(report.target.map(|a| a.version), [Version(2, 0, 0); 3]);
    assert_eq!(report.rollback, rollback.expected);
    assert_eq!(
        serde_json::to_value(&report).unwrap()["external_verification"],
        "HOLD"
    );
}

#[test]
fn rejects_incompatible_target_and_rollback_independently() {
    let (signer, key) = key();
    let mut target = Graph::new(2, &signer);
    let mut rollback = Graph::new(1, &signer);
    let bad = Range {
        min: Version(3, 0, 0),
        max: Version(5, 0, 0),
    };
    target.signed[0].metadata.dependencies[0].supported = bad.clone();
    target.resign(0, &signer);
    let rejection = dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW).unwrap_err();
    assert_eq!(
        rejection,
        Rejected {
            side: Side::Target,
            component: Some(Component::Runtime),
            reason: Reason::IncompatibleDependency(Component::DiagnosticContract),
        }
    );
    let target = Graph::new(2, &signer);
    rollback.signed[0].metadata.dependencies[1].supported = bad;
    rollback.resign(0, &signer);
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW).unwrap_err(),
        Rejected {
            side: Side::Rollback,
            component: Some(Component::Runtime),
            reason: Reason::IncompatibleDependency(Component::SignalSchema),
        }
    );
}

#[test]
fn cannot_omit_duplicate_or_invent_graph_nodes_and_dependencies() {
    let (signer, key) = key();
    let mut target = Graph::new(2, &signer);
    let rollback = Graph::new(1, &signer);
    let partial = Candidate {
        expected: &target.expected,
        evidence: &target.signed[..2],
    };
    assert_eq!(
        dry_run(ENV, partial, rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::WrongCardinality
    );
    target.expected[0] = target.expected[1];
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::MissingOrDuplicateComponent
    );
    let mut target = Graph::new(2, &signer);
    let duplicate = target.signed[0].metadata.dependencies[0].clone();
    target.signed[0].metadata.dependencies[1] = duplicate;
    target.resign(0, &signer);
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::MissingOrDuplicateDependency
    );
    let mut target = Graph::new(2, &signer);
    target.signed[0].metadata.dependencies[1].component = Component::Runtime;
    target.resign(0, &signer);
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::MissingOrDuplicateDependency
    );
    let mut target = Graph::new(2, &signer);
    target.signed[0].metadata.dependencies[1].supported.min = Version(3, 0, 0);
    target.resign(0, &signer);
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::InvalidMetadata
    );
}

#[test]
fn binds_digest_version_and_env_before_approving_any_graph() {
    let (signer, key) = key();
    let mut target = Graph::new(2, &signer);
    let rollback = Graph::new(1, &signer);
    target.expected[0].sha256 = digest(b"different inert fixture");
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::WrongIdentity
    );
    let mut target = Graph::new(2, &signer);
    target.expected[0].version = Version(3, 0, 0);
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::WrongIdentity
    );
    let mut target = Graph::new(2, &signer);
    assert_eq!(
        dry_run(
            "other-env",
            target.candidate(),
            rollback.candidate(),
            &key,
            NOW
        )
        .unwrap_err()
        .reason,
        Reason::WrongIdentity
    );
    target.signed[0].metadata.expires_utc += 1;
    assert_eq!(
        dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::InvalidSignature
    );
}

#[test]
fn verifies_key_role_status_and_entire_clock_interval() {
    let (signer, mut key) = key();
    let target = Graph::new(2, &signer);
    let rollback = Graph::new(1, &signer);
    let check =
        |key: &TrustKey, time| dry_run(ENV, target.candidate(), rollback.candidate(), key, time);
    key.role = KeyRole::LocalPolicy;
    assert_eq!(check(&key, NOW).unwrap_err().reason, Reason::WrongRole);
    key.role = KeyRole::CompatibilityEvidence;
    key.status = KeyStatus::Retiring;
    assert!(check(&key, NOW).is_ok());
    key.status = KeyStatus::Revoked;
    assert_eq!(check(&key, NOW).unwrap_err().reason, Reason::Revoked);
    key.status = KeyStatus::Active;
    assert_eq!(check(&key, None).unwrap_err().reason, Reason::TimeUnknown);
    assert_eq!(
        check(
            &key,
            Some(TrustedTime {
                earliest_utc: 31,
                latest_utc: 29
            })
        )
        .unwrap_err()
        .reason,
        Reason::TimeUnknown
    );
    assert_eq!(
        check(
            &key,
            Some(TrustedTime {
                earliest_utc: 20,
                latest_utc: 90
            })
        )
        .unwrap_err()
        .reason,
        Reason::OutsideValidityWindow
    );
    key.valid_until = 30;
    assert_eq!(
        check(&key, NOW).unwrap_err().reason,
        Reason::OutsideValidityWindow
    );
}

#[test]
fn rejects_higher_unchanged_and_same_version_substituted_rollback() {
    let (signer, key) = key();
    let target = Graph::new(2, &signer);
    let upgrade = Graph::new(3, &signer);
    assert_eq!(
        dry_run(ENV, target.candidate(), upgrade.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::RollbackUpgradesComponent
    );
    assert_eq!(
        dry_run(ENV, target.candidate(), target.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::RollbackMatchesTarget
    );
    let mut substituted = Graph::new(2, &signer);
    substituted.expected[0].sha256 = digest(b"same-version different fixture");
    substituted.signed[0].metadata.artifact = substituted.expected[0];
    substituted.resign(0, &signer);
    assert_eq!(
        dry_run(ENV, target.candidate(), substituted.candidate(), &key, NOW)
            .unwrap_err()
            .reason,
        Reason::RollbackSubstitutesSameVersion
    );
}

#[test]
fn allows_unchanged_component_when_the_signed_bounds_support_partial_rollback() {
    let (signer, key) = key();
    let mut target = Graph::new(2, &signer);
    let rollback = Graph::new(1, &signer);
    let schema = rollback.expected[2];
    target.expected[2] = schema;
    target.signed[2].metadata.artifact = schema;
    target.resign(2, &signer);
    for (idx, dep) in [(0, 1), (1, 0)] {
        target.signed[idx].metadata.dependencies[dep].supported.min = Version(1, 0, 0);
        target.resign(idx, &signer);
    }
    assert!(dry_run(ENV, target.candidate(), rollback.candidate(), &key, NOW).is_ok());
}
