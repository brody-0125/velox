//! Offline release-evidence verification. This crate does not install software,
//! issue vehicle commands, change boot slots, or control a production trust store.
pub mod compatibility_report;
pub mod local_policy;

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_LEDGER: usize = 4 * 1024 * 1024;
const MAX_ARTIFACT: usize = 64 * 1024 * 1024;
const MAX_ID: usize = 128;
const DOMAIN: &[u8] = b"velox:offline-release-evidence:v1\0";

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Signature,
    Digest,
    Revoked,
    Retiring,
    TimeUnknown,
    Expired,
    WrongRole,
    Incompatible,
    Replay,
    Rollback,
    Limit,
    Decode,
    Io,
    DurabilityUnknown,
    Ledger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version(pub u32, pub u32, pub u32);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub min: Version,
    pub max: Version,
}
impl Range {
    fn contains(&self, v: Version) -> bool {
        self.min <= v && v <= self.max
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compatibility {
    pub target: String,
    pub base: Range,
    pub canonical: Range,
    pub registry: Range,
    pub wasm: Range,
}

#[derive(Clone, Debug)]
pub struct Runtime {
    pub target: String,
    pub base: Version,
    pub canonical: Version,
    pub registry: Version,
    pub wasm: Version,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DictionaryBinding {
    pub id: u32,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub key_id: String,
    pub module_id: String,
    pub campaign: String,
    pub nonce: String,
    pub counter: u64,
    pub expires_utc: u64,
    pub compatibility: Compatibility,
    pub compressed_sha256: [u8; 32],
    pub decompressed_sha256: [u8; 32],
    pub decompressed_len: usize,
    pub dictionary: Option<DictionaryBinding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStatus {
    Active,
    Retiring,
    Revoked,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRole {
    ReleaseEvidence,
    WasmCompiler,
    LocalPolicy,
    CompatibilityEvidence,
}
pub struct TrustKey {
    pub id: String,
    pub key: VerifyingKey,
    pub status: KeyStatus,
    pub role: KeyRole,
    pub valid_from: u64,
    pub valid_until: u64,
}

/// The caller supplies independently established UTC or None. Missing trusted
/// time cannot establish validity of a release-evidence signature.
pub struct Policy {
    pub max_compressed: usize,
    pub max_decompressed: usize,
    pub max_window_log: u32,
    pub trusted_utc: Option<u64>,
}

pub fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Signing representation uses a versioned typed struct and fixed domain,
/// not arbitrary JSON-object ordering. No production signing key is provided.
pub fn signed_bytes(m: &Manifest) -> Result<Vec<u8>, Error> {
    let mut bytes = DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(m).map_err(|_| Error::Invalid)?);
    Ok(bytes)
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub struct Verified<'a> {
    manifest: &'a Manifest,
    compressed: &'a [u8],
    dictionary: Option<&'a [u8]>,
    limit: usize,
    window_log: u32,
}

pub fn verify<'a>(
    m: &'a Manifest,
    sig: &[u8; 64],
    compressed: &'a [u8],
    key: &TrustKey,
    runtime: &Runtime,
    policy: &Policy,
) -> Result<Verified<'a>, Error> {
    verify_with_dictionary(m, sig, compressed, None, key, runtime, policy)
}

pub fn verify_with_dictionary<'a>(
    m: &'a Manifest,
    sig: &[u8; 64],
    compressed: &'a [u8],
    dictionary: Option<&'a [u8]>,
    key: &TrustKey,
    runtime: &Runtime,
    policy: &Policy,
) -> Result<Verified<'a>, Error> {
    if m.schema != 1
        || m.counter == 0
        || [
            &m.key_id,
            &m.module_id,
            &m.campaign,
            &m.nonce,
            &m.compatibility.target,
        ]
        .iter()
        .any(|s| !valid_id(s))
    {
        return Err(Error::Invalid);
    }
    if key.id != m.key_id || key.role != KeyRole::ReleaseEvidence {
        return Err(Error::WrongRole);
    }
    if key.status == KeyStatus::Revoked {
        return Err(Error::Revoked);
    }
    let now = policy.trusted_utc.ok_or(Error::TimeUnknown)?;
    if now < key.valid_from || now > key.valid_until || now > m.expires_utc {
        return Err(Error::Expired);
    }
    if m.compatibility.target != runtime.target
        || !m.compatibility.base.contains(runtime.base)
        || !m.compatibility.canonical.contains(runtime.canonical)
        || !m.compatibility.registry.contains(runtime.registry)
        || !m.compatibility.wasm.contains(runtime.wasm)
    {
        return Err(Error::Incompatible);
    }
    if policy.max_compressed == 0
        || policy.max_decompressed == 0
        || policy.max_compressed > MAX_ARTIFACT
        || policy.max_decompressed > MAX_ARTIFACT
        || !(10..=26).contains(&policy.max_window_log)
        || compressed.len() > policy.max_compressed
        || m.decompressed_len > policy.max_decompressed
    {
        return Err(Error::Limit);
    }
    key.key
        .verify_strict(&signed_bytes(m)?, &Signature::from_bytes(sig))
        .map_err(|_| Error::Signature)?;
    if digest(compressed) != m.compressed_sha256 {
        return Err(Error::Digest);
    }
    match (&m.dictionary, dictionary) {
        (None, None) => {}
        (Some(binding), Some(d))
            if d.len() <= 65536
                && digest(d) == binding.sha256
                && zstd::zstd_safe::get_dict_id_from_dict(d)
                    .is_some_and(|id| id.get() == binding.id) => {}
        _ => return Err(Error::Digest),
    }
    Ok(Verified {
        manifest: m,
        compressed,
        dictionary,
        limit: policy.max_decompressed,
        window_log: policy.max_window_log,
    })
}

/// Creates an evidence value only after checking both authenticated hashes.
/// It contains no installable payload or actuator interface.
pub struct Evidence {
    module: String,
    campaign: String,
    nonce: String,
    counter: u64,
    sha: [u8; 32],
}
impl Evidence {
    pub fn module(&self) -> &str {
        &self.module
    }
    pub fn counter(&self) -> u64 {
        self.counter
    }
    pub fn artifact_digest(&self) -> [u8; 32] {
        self.sha
    }
}

impl Verified<'_> {
    pub fn inspect(self) -> Result<Evidence, Error> {
        let mut decoder = zstd::stream::read::Decoder::with_dictionary(
            self.compressed,
            self.dictionary.unwrap_or(&[]),
        )
        .map_err(|_| Error::Decode)?;
        decoder
            .window_log_max(self.window_log)
            .map_err(|_| Error::Decode)?;
        let limit = self.limit.min(self.manifest.decompressed_len);
        let mut limited = decoder.take(limit as u64 + 1);
        let mut hasher = Sha256::new();
        let mut total = 0;
        let mut chunk = [0u8; 8192];
        loop {
            let n = limited.read(&mut chunk).map_err(|_| Error::Decode)?;
            if n == 0 {
                break;
            }
            total += n;
            if total > limit {
                return Err(Error::Limit);
            }
            hasher.update(&chunk[..n]);
        }
        let actual: [u8; 32] = hasher.finalize().into();
        if total != self.manifest.decompressed_len || actual != self.manifest.decompressed_sha256 {
            return Err(Error::Digest);
        }
        Ok(Evidence {
            module: self.manifest.module_id.clone(),
            campaign: self.manifest.campaign.clone(),
            nonce: self.manifest.nonce.clone(),
            counter: self.manifest.counter,
            sha: self.manifest.decompressed_sha256,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema: u32,
    high_water: u64,
    seen: BTreeSet<(String, String)>,
}

/// One audit scope per owner-controlled directory. The file lock coordinates
/// cooperating processes; this is not an HSM or tamper-resistant counter.
pub struct AuditLedger {
    directory: PathBuf,
}
impl AuditLedger {
    pub fn initialize(dir: &Path, initial_counter: u64) -> Result<Self, Error> {
        fs::create_dir_all(dir).map_err(|_| Error::Io)?;
        let this = Self {
            directory: dir.to_owned(),
        };
        let _lock = this.lock()?;
        // Once initialized, a missing state is never silently recreated by record().
        if this.path().exists() {
            return Err(Error::Ledger);
        }
        this.persist(&Ledger {
            schema: 1,
            high_water: initial_counter,
            seen: BTreeSet::new(),
        })?;
        Ok(this)
    }
    pub fn open(dir: &Path) -> Result<Self, Error> {
        let this = Self {
            directory: dir.to_owned(),
        };
        let _lock = this.lock()?;
        this.read()?;
        Ok(this)
    }
    fn path(&self) -> PathBuf {
        self.directory.join("audit-ledger.json")
    }
    fn lock(&self) -> Result<File, Error> {
        lock_file(&self.directory.join("audit-ledger.lock"))
    }
    fn read(&self) -> Result<Ledger, Error> {
        let mut bytes = Vec::new();
        File::open(self.path())
            .map_err(|_| Error::Ledger)?
            .take(MAX_LEDGER as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Io)?;
        if bytes.len() > MAX_LEDGER {
            return Err(Error::Limit);
        }
        let data: Ledger = serde_json::from_slice(&bytes).map_err(|_| Error::Ledger)?;
        if data.schema != 1 || data.seen.iter().any(|(c, n)| !valid_id(c) || !valid_id(n)) {
            return Err(Error::Ledger);
        }
        Ok(data)
    }
    fn persist(&self, ledger: &Ledger) -> Result<(), Error> {
        let bytes = serde_json::to_vec(ledger).map_err(|_| Error::Ledger)?;
        if bytes.len() > MAX_LEDGER {
            return Err(Error::Limit);
        }
        persist_atomic(
            &self.directory,
            &self.directory.join("audit-ledger.pending"),
            &self.path(),
            &bytes,
        )
        .map_err(|err| {
            if err == Error::DurabilityUnknown {
                Error::Io
            } else {
                err
            }
        })
    }
    /// Counters may jump forward but never backwards. Nonces stay recorded until
    /// bounded storage fills; no automatic eviction or rollback to old backups.
    pub fn record(&self, evidence: &Evidence) -> Result<(), Error> {
        let _lock = self.lock()?;
        let mut ledger = self.read()?;
        let pair = (evidence.campaign.clone(), evidence.nonce.clone());
        if ledger.seen.contains(&pair) {
            return Err(Error::Replay);
        }
        if evidence.counter <= ledger.high_water {
            return Err(Error::Rollback);
        }
        ledger.high_water = evidence.counter;
        ledger.seen.insert(pair);
        self.persist(&ledger)
    }
}

fn lock_file(path: &Path) -> Result<File, Error> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|_| Error::Io)?;
    file.lock().map_err(|_| Error::Io)?;
    Ok(file)
}

fn persist_atomic(directory: &Path, temp: &Path, path: &Path, bytes: &[u8]) -> Result<(), Error> {
    // The caller holds a separate lock inode. Pending state is never evidence.
    match fs::remove_file(temp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Io),
    }
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(temp)
        .map_err(|_| Error::Io)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| Error::Io)?;
    fs::rename(temp, path).map_err(|_| Error::Io)?;
    File::open(directory)
        .and_then(|parent| parent.sync_all())
        .map_err(|_| Error::DurabilityUnknown)
}

#[derive(Debug, Serialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum TransitionEvidence {
    AbSlotRollbackObserved {
        from_slot: String,
        to_slot: String,
        reason: String,
        counter: u64,
        boot_ms: u64,
    },
    WasmQuarantineObserved {
        module: String,
        reason: String,
        fallback_observed: bool,
        boot_ms: u64,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Sample {
        signing: SigningKey,
        key: TrustKey,
        runtime: Runtime,
        policy: Policy,
        manifest: Manifest,
        compressed: Vec<u8>,
    }
    impl Sample {
        fn new() -> Self {
            let signing = SigningKey::from_bytes(&[91; 32]); // synthetic test key only
            let key = TrustKey {
                id: "test-key".into(),
                key: signing.verifying_key(),
                status: KeyStatus::Active,
                role: KeyRole::ReleaseEvidence,
                valid_from: 10,
                valid_until: 200,
            };
            let version = Version(1, 0, 0);
            let range = Range {
                min: version,
                max: Version(1, 2, 0),
            };
            let runtime = Runtime {
                target: "test-x86".into(),
                base: version,
                canonical: version,
                registry: version,
                wasm: version,
            };
            let policy = Policy {
                max_compressed: 8192,
                max_decompressed: 8192,
                max_window_log: 20,
                trusted_utc: Some(100),
            };
            let payload = vec![b'a'; 4096];
            let compressed = zstd::bulk::compress(&payload, 3).unwrap();
            let manifest = Manifest {
                schema: 1,
                key_id: key.id.clone(),
                module_id: "sample".into(),
                campaign: "c1".into(),
                nonce: "n1".into(),
                counter: 14,
                expires_utc: 180,
                compatibility: Compatibility {
                    target: runtime.target.clone(),
                    base: range.clone(),
                    canonical: range.clone(),
                    registry: range.clone(),
                    wasm: range,
                },
                compressed_sha256: digest(&compressed),
                decompressed_sha256: digest(&payload),
                decompressed_len: payload.len(),
                dictionary: None,
            };
            Self {
                signing,
                key,
                runtime,
                policy,
                manifest,
                compressed,
            }
        }
        fn sig(&self) -> [u8; 64] {
            self.signing
                .sign(&signed_bytes(&self.manifest).unwrap())
                .to_bytes()
        }
        fn check(&self) -> Result<Evidence, Error> {
            verify(
                &self.manifest,
                &self.sig(),
                &self.compressed,
                &self.key,
                &self.runtime,
                &self.policy,
            )?
            .inspect()
        }
    }
    fn dir() -> PathBuf {
        std::env::temp_dir().join(format!(
            "velox-audit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }
    #[test]
    fn rejects_signature_tamper_and_wrong_digest_before_decode() {
        let mut s = Sample::new();
        let sig = s.sig();
        s.manifest.counter += 1;
        assert_eq!(
            verify(
                &s.manifest,
                &sig,
                &s.compressed,
                &s.key,
                &s.runtime,
                &s.policy
            )
            .err(),
            Some(Error::Signature)
        );
        s.compressed[0] ^= 1;
        assert_eq!(s.check().err(), Some(Error::Digest));
    }
    #[test]
    fn retiring_revoked_wrong_role_and_unknown_time() {
        let mut s = Sample::new();
        s.key.status = KeyStatus::Retiring;
        assert!(s.check().is_ok());
        s.policy.trusted_utc = None;
        assert_eq!(s.check().err(), Some(Error::TimeUnknown));
        s.key.status = KeyStatus::Revoked;
        assert_eq!(s.check().err(), Some(Error::Revoked));
        s.key.status = KeyStatus::Active;
        s.policy.trusted_utc = Some(181);
        assert_eq!(s.check().err(), Some(Error::Expired));
        s.key.role = KeyRole::WasmCompiler;
        assert_eq!(s.check().err(), Some(Error::WrongRole));
    }
    #[test]
    fn validates_abi_and_strict_manifest_shape() {
        let mut s = Sample::new();
        s.runtime.registry = Version(2, 0, 0);
        assert_eq!(s.check().err(), Some(Error::Incompatible));
        s.runtime.registry = Version(1, 0, 0);
        s.runtime.wasm = Version(2, 0, 0);
        assert_eq!(s.check().err(), Some(Error::Incompatible));
        let mut json = serde_json::to_value(&s.manifest).unwrap();
        json["unknown"] = true.into();
        assert!(serde_json::from_value::<Manifest>(json).is_err());
    }
    #[test]
    fn bounds_decompression_even_when_signed_size_is_false() {
        let mut s = Sample::new();
        assert_eq!(
            s.check().unwrap().artifact_digest(),
            s.manifest.decompressed_sha256
        );
        s.policy.max_decompressed = 1024;
        assert_eq!(s.check().err(), Some(Error::Limit));
        s.manifest.decompressed_len = 1024;
        assert_eq!(s.check().err(), Some(Error::Limit));
        s.policy.max_decompressed = 8192;
        s.manifest.decompressed_len = 4096;
        s.manifest.decompressed_sha256 = [0; 32];
        assert_eq!(s.check().err(), Some(Error::Digest));
    }
    #[test]
    fn replay_and_counter_survive_reopen_and_stale_temp() {
        let mut s = Sample::new();
        let dir = dir();
        let ledger = AuditLedger::initialize(&dir, 10).unwrap();
        ledger.record(&s.check().unwrap()).unwrap(); // jump 10 -> 14
        fs::write(dir.join("audit-ledger.pending"), b"incomplete").unwrap();
        let ledger = AuditLedger::open(&dir).unwrap();
        assert_eq!(ledger.record(&s.check().unwrap()), Err(Error::Replay));
        s.manifest.nonce = "n2".into();
        s.manifest.counter = 12;
        assert_eq!(ledger.record(&s.check().unwrap()), Err(Error::Rollback));
        s.manifest.counter = 15;
        assert!(ledger.record(&s.check().unwrap()).is_ok());
        assert!(AuditLedger::initialize(&dir, 0).is_err());
        fs::remove_file(dir.join("audit-ledger.json")).unwrap();
        assert!(AuditLedger::open(&dir).is_err());
        assert_eq!(ledger.record(&s.check().unwrap()), Err(Error::Ledger));
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn cooperating_writers_cannot_record_same_nonce_twice() {
        let s = Sample::new();
        let d = dir();
        let ledger = AuditLedger::initialize(&d, 0).unwrap();
        let evidence = s.check().unwrap();
        let result = std::thread::scope(|scope| {
            let a = scope.spawn(|| ledger.record(&evidence));
            let b = scope.spawn(|| ledger.record(&evidence));
            [a.join().unwrap(), b.join().unwrap()]
        });
        assert_eq!(result.iter().filter(|v| v.is_ok()).count(), 1);
        assert_eq!(
            result.iter().filter(|v| **v == Err(Error::Replay)).count(),
            1
        );
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn signed_dictionary_identity_is_checked_before_inspection() {
        let mut s = Sample::new();
        let samples: Vec<_> = (0..1000)
            .map(|i| {
                format!(
                    "local observation sample {i}: synthetic data repeated marker value {}",
                    i % 19
                )
            })
            .collect();
        let dict = zstd::dict::from_samples(&samples, 2048).unwrap();
        let id = zstd::zstd_safe::get_dict_id_from_dict(&dict).unwrap().get();
        let payload = samples[72].as_bytes();
        s.compressed = zstd::bulk::Compressor::with_dictionary(1, &dict)
            .unwrap()
            .compress(payload)
            .unwrap();
        s.manifest.compressed_sha256 = digest(&s.compressed);
        s.manifest.decompressed_sha256 = digest(payload);
        s.manifest.decompressed_len = payload.len();
        s.manifest.dictionary = Some(DictionaryBinding {
            id,
            sha256: digest(&dict),
        });
        let sig = s.sig();
        assert_eq!(s.check().err(), Some(Error::Digest));
        let good = verify_with_dictionary(
            &s.manifest,
            &sig,
            &s.compressed,
            Some(&dict),
            &s.key,
            &s.runtime,
            &s.policy,
        )
        .unwrap();
        assert_eq!(good.inspect().unwrap().artifact_digest(), digest(payload));
        let mut wrong = dict.clone();
        wrong[12] ^= 1;
        assert_eq!(
            verify_with_dictionary(
                &s.manifest,
                &sig,
                &s.compressed,
                Some(&wrong),
                &s.key,
                &s.runtime,
                &s.policy
            )
            .err(),
            Some(Error::Digest)
        );
    }
    #[test]
    fn observed_transition_scope_is_not_an_action() {
        let slot = TransitionEvidence::AbSlotRollbackObserved {
            from_slot: "a".into(),
            to_slot: "b".into(),
            reason: "observed".into(),
            counter: 14,
            boot_ms: 10,
        };
        let module = TransitionEvidence::WasmQuarantineObserved {
            module: "sample".into(),
            reason: "fuel".into(),
            fallback_observed: true,
            boot_ms: 10,
        };
        assert_eq!(
            serde_json::to_value(slot).unwrap()["scope"],
            "ab_slot_rollback_observed"
        );
        assert_eq!(
            serde_json::to_value(module).unwrap()["scope"],
            "wasm_quarantine_observed"
        );
    }
}
