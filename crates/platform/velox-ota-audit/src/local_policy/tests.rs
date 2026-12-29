use super::*;
use ed25519_dalek::{Signer, SigningKey};
use std::sync::atomic::{AtomicU64, Ordering};

const AUDIENCE: &str = "local-replay";
const NOW: Option<TrustedTime> = Some(TrustedTime {
    earliest_utc: 20,
    latest_utc: 22,
});

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "velox-local-policy-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("cannot reserve the fixture directory: {e}"),
            }
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn fixture_key(seed: u8, id: &str) -> (SigningKey, TrustKey) {
    let signing = SigningKey::from_bytes(&[seed; 32]);
    let key = TrustKey {
        id: id.into(),
        key: signing.verifying_key(),
        status: KeyStatus::Active,
        role: KeyRole::LocalPolicy,
        valid_from: 10,
        valid_until: 100,
    };
    (signing, key)
}

fn manifest(revision: u64, key: &TrustKey) -> Manifest {
    Manifest {
        schema: 1,
        scope: Scope::LocalReadOnly,
        audience: AUDIENCE.into(),
        key_id: key.id.clone(),
        revision,
        not_before_utc: 15,
        expires_utc: 90,
        audit_view: AuditView::Summary,
    }
}

fn sign(signing: &SigningKey, manifest: &Manifest) -> [u8; 64] {
    signing.sign(&signed_bytes(manifest).unwrap()).to_bytes()
}

#[test]
fn revision_survives_reopen_and_cannot_be_replayed_or_rolled_back() {
    let rig = Fixture::new();
    let (signing, key) = fixture_key(1, "primary");
    let m2 = manifest(2, &key);
    let m1 = manifest(1, &key);
    {
        let store = Store::initialize(&rig.0, AUDIENCE).unwrap();
        assert_eq!(store.current(&key, NOW), Ok(None));
        store.apply(&m2, &sign(&signing, &m2), &key, NOW).unwrap();
    }
    let store = Store::open(&rig.0, AUDIENCE).unwrap();
    assert!(matches!(Store::open(&rig.0, "other"), Err(Error::Ledger)));
    assert!(matches!(
        Store::initialize(&rig.0, AUDIENCE),
        Err(Error::Ledger)
    ));
    assert_eq!(
        store.apply(&m2, &sign(&signing, &m2), &key, NOW),
        Err(Error::Replay)
    );
    assert_eq!(
        store.apply(&m1, &sign(&signing, &m1), &key, NOW),
        Err(Error::Rollback)
    );
    assert_eq!(store.current(&key, NOW), Ok(Some(m2)));
}

#[test]
fn retirement_allows_existing_reads_but_new_active_key_must_raise_revision() {
    let rig = Fixture::new();
    let (old_sign, mut old) = fixture_key(1, "old");
    let (new_sign, new) = fixture_key(2, "new");
    let store = Store::initialize(&rig.0, AUDIENCE).unwrap();
    let m1 = manifest(1, &old);
    store.apply(&m1, &sign(&old_sign, &m1), &old, NOW).unwrap();
    old.status = KeyStatus::Retiring;
    let old_m2 = manifest(2, &old);
    assert_eq!(
        store.apply(&old_m2, &sign(&old_sign, &old_m2), &old, NOW),
        Err(Error::Retiring)
    );
    assert_eq!(store.current(&old, NOW), Ok(Some(m1)));
    old.status = KeyStatus::Revoked;
    assert_eq!(store.current(&old, NOW), Err(Error::Revoked));
    let blocked = manifest(3, &old);
    assert_eq!(
        store.apply(&blocked, &sign(&old_sign, &blocked), &old, NOW),
        Err(Error::Revoked)
    );
    let replay = manifest(1, &new);
    let m2 = manifest(2, &new);
    assert_eq!(
        store.apply(&replay, &sign(&new_sign, &replay), &new, NOW),
        Err(Error::Replay)
    );
    store.apply(&m2, &sign(&new_sign, &m2), &new, NOW).unwrap();
    assert_eq!(
        Store::open(&rig.0, AUDIENCE).unwrap().current(&new, NOW),
        Ok(Some(m2))
    );
}

#[test]
fn rejects_signed_wrong_context_and_tampering_without_replacing_state() {
    let rig = Fixture::new();
    let (signing, mut key) = fixture_key(1, "key");
    let (other_signing, _) = fixture_key(2, "other");
    let store = Store::initialize(&rig.0, AUDIENCE).unwrap();
    let m1 = manifest(1, &key);
    store.apply(&m1, &sign(&signing, &m1), &key, NOW).unwrap();
    let mut m2 = manifest(2, &key);
    m2.scope = Scope::ReleaseEvidence;
    assert_eq!(
        store.apply(&m2, &sign(&signing, &m2), &key, NOW),
        Err(Error::Incompatible)
    );
    m2.scope = Scope::LocalReadOnly;
    m2.audience = "other".into();
    assert_eq!(
        store.apply(&m2, &sign(&signing, &m2), &key, NOW),
        Err(Error::Incompatible)
    );
    m2.audience = AUDIENCE.into();
    let signature = sign(&signing, &m2);
    key.role = KeyRole::ReleaseEvidence;
    assert_eq!(
        store.apply(&m2, &signature, &key, NOW),
        Err(Error::WrongRole)
    );
    key.role = KeyRole::LocalPolicy;
    assert_eq!(
        store.apply(&m2, &sign(&other_signing, &m2), &key, NOW),
        Err(Error::Signature)
    );
    m2.audit_view = AuditView::Detailed;
    assert_eq!(
        store.apply(&m2, &signature, &key, NOW),
        Err(Error::Signature)
    );
    assert_eq!(store.current(&key, NOW), Ok(Some(m1)));
}

#[test]
fn validates_entire_time_interval_including_key_and_manifest_boundaries() {
    let rig = Fixture::new();
    let (signing, mut key) = fixture_key(1, "key");
    let store = Store::initialize(&rig.0, AUDIENCE).unwrap();
    let m = manifest(1, &key);
    let sig = sign(&signing, &m);
    for t in [
        None,
        Some(TrustedTime {
            earliest_utc: 22,
            latest_utc: 20,
        }),
    ] {
        assert_eq!(store.apply(&m, &sig, &key, t), Err(Error::TimeUnknown));
    }
    for (start, end) in [(14, 22), (22, 90), (90, 91), (0, 110)] {
        let t = Some(TrustedTime {
            earliest_utc: start,
            latest_utc: end,
        });
        assert_eq!(store.apply(&m, &sig, &key, t), Err(Error::Expired));
    }
    key.valid_from = 21;
    assert_eq!(store.apply(&m, &sig, &key, NOW), Err(Error::Expired));
    key.valid_from = 20;
    key.valid_until = 22;
    assert_eq!(store.apply(&m, &sig, &key, NOW), Err(Error::Expired));
    key.valid_until = 23;
    store.apply(&m, &sig, &key, NOW).unwrap();
    assert_eq!(store.current(&key, None), Err(Error::TimeUnknown));
    assert_eq!(
        store.current(
            &key,
            Some(TrustedTime {
                earliest_utc: 23,
                latest_utc: 23
            })
        ),
        Err(Error::Expired)
    );
}

#[test]
fn preserves_previous_manifest_when_pending_write_cannot_start() {
    let rig = Fixture::new();
    let (signing, key) = fixture_key(1, "key");
    let store = Store::initialize(&rig.0, AUDIENCE).unwrap();
    let first = manifest(1, &key);
    let next = manifest(2, &key);
    store
        .apply(&first, &sign(&signing, &first), &key, NOW)
        .unwrap();
    fs::create_dir(rig.0.join("local-policy.pending")).unwrap();
    assert_eq!(
        store.apply(&next, &sign(&signing, &next), &key, NOW),
        Err(Error::Io)
    );
    assert_eq!(
        Store::open(&rig.0, AUDIENCE).unwrap().current(&key, NOW),
        Ok(Some(first))
    );
}

#[test]
fn does_not_accept_tampered_state_or_recover_a_missing_file() {
    let rig = Fixture::new();
    let (signing, key) = fixture_key(1, "key");
    let store = Store::initialize(&rig.0, AUDIENCE).unwrap();
    let m = manifest(1, &key);
    store.apply(&m, &sign(&signing, &m), &key, NOW).unwrap();
    let path = rig.0.join("local-policy.json");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("summary", "detailed");
    fs::write(&path, text).unwrap();
    assert_eq!(store.current(&key, NOW), Err(Error::Signature));
    fs::write(&path, b"{}").unwrap();
    assert!(matches!(Store::open(&rig.0, AUDIENCE), Err(Error::Ledger)));
    fs::remove_file(&path).unwrap();
    assert!(matches!(Store::open(&rig.0, AUDIENCE), Err(Error::Ledger)));
    assert_eq!(
        store.apply(&m, &sign(&signing, &m), &key, NOW),
        Err(Error::Ledger)
    );
}

#[test]
fn concurrent_writes_cannot_accept_the_same_revision_twice() {
    let rig = Fixture::new();
    let (signing, key) = fixture_key(1, "key");
    Store::initialize(&rig.0, AUDIENCE).unwrap();
    let m = manifest(1, &key);
    let signature = sign(&signing, &m);
    let results = std::thread::scope(|scope| {
        let attempt = || {
            Store::open(&rig.0, AUDIENCE)
                .unwrap()
                .apply(&m, &signature, &key, NOW)
        };
        let a = scope.spawn(attempt);
        let b = scope.spawn(attempt);
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert!(results.contains(&Ok(())));
    assert!(results.contains(&Err(Error::Replay)));
}
