#![forbid(unsafe_code)]
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
pub mod compressed_spool;
pub use compressed_spool::CompressedSpoolWriter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpoolClass {
    SecurityAudit,
    CriticalDcasSotif,
    OtaTransition,
    MediumWindow,
    ShortRaw,
    AuditLong,
}
impl SpoolClass {
    pub const ALL: [Self; 6] = [
        Self::SecurityAudit,
        Self::CriticalDcasSotif,
        Self::OtaTransition,
        Self::MediumWindow,
        Self::ShortRaw,
        Self::AuditLong,
    ];
    pub fn file_name(self) -> &'static str {
        match self {
            Self::SecurityAudit => "security_audit.ndjson",
            Self::CriticalDcasSotif => "critical_dcas_sotif.ndjson",
            Self::OtaTransition => "ota_transition.ndjson",
            Self::MediumWindow => "medium_window.ndjson",
            Self::ShortRaw => "short_raw.ndjson",
            Self::AuditLong => "audit_long.ndjson",
        }
    }
    pub fn requires_immediate_fsync(self) -> bool {
        matches!(
            self,
            Self::SecurityAudit | Self::CriticalDcasSotif | Self::OtaTransition
        )
    }
}
#[derive(Debug, Clone, Copy)]
pub struct SpoolRetentionPolicy {
    pub max_file_bytes: u64,
    pub max_rotated_files: usize,
}
impl Default for SpoolRetentionPolicy {
    fn default() -> Self {
        Self {
            max_file_bytes: 16 * 1024 * 1024,
            max_rotated_files: 4,
        }
    }
}

static TEMP_ID: AtomicU64 = AtomicU64::new(0);
fn stamp() -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{t:032x}-{:08x}-{:016x}",
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::Relaxed)
    )
}
#[derive(Debug)]
struct WriteFailure {
    error: io::Error,
    committed: bool,
}
fn fail(e: io::Error) -> WriteFailure {
    WriteFailure {
        error: e,
        committed: false,
    }
}
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}
/// Each atomic replacement either retains the old file or installs a complete new file.
/// A post-rename sync failure is ambiguous and never causes automatic fallback.
fn atomic_replace(
    dir: &Path,
    target: &Path,
    data: &[u8],
    durable: bool,
) -> Result<(), WriteFailure> {
    let tmp = dir.join(format!(".pending-{}", stamp()));
    let prep = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(data)?;
        if durable {
            f.sync_all()?;
        }
        Ok::<_, io::Error>(())
    })();
    if let Err(e) = prep {
        let _ = fs::remove_file(&tmp);
        return Err(fail(e));
    }
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(fail(e));
    }
    if durable {
        sync_dir(dir).map_err(|e| WriteFailure {
            error: e,
            committed: true,
        })?;
    }
    Ok(())
}
fn segments(dir: &Path, class: SpoolClass) -> io::Result<Vec<PathBuf>> {
    let prefix = format!("{}.", class.file_name());
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name();
        if e.file_type()?.is_file() && name.to_string_lossy().starts_with(&prefix) {
            out.push(e.path());
        }
    }
    out.sort();
    Ok(out)
}
fn no_space() -> io::Error {
    io::Error::new(
        io::ErrorKind::StorageFull,
        "spool capacity exhausted; no unacknowledged data is pruned",
    )
}
pub struct PersistentTelemetryQueue {
    primary_dir: PathBuf,
    fallback_dir: PathBuf,
    policy: SpoolRetentionPolicy,
    pub fallback_active: bool,
    pub recovered_records: u64,
}
impl PersistentTelemetryQueue {
    pub fn new(primary_dir: impl Into<PathBuf>, fallback_dir: impl Into<PathBuf>) -> Self {
        Self::with_policy(primary_dir, fallback_dir, SpoolRetentionPolicy::default())
    }
    pub fn with_policy(
        primary_dir: impl Into<PathBuf>,
        fallback_dir: impl Into<PathBuf>,
        policy: SpoolRetentionPolicy,
    ) -> Self {
        let primary_dir = primary_dir.into();
        let fallback_dir = fallback_dir.into();
        let fallback_active = fs::read_dir(&fallback_dir).ok().is_some_and(|mut t| {
            t.any(|e| {
                e.ok().is_some_and(|e| {
                    SpoolClass::ALL.iter().any(|x| {
                        e.file_name()
                            .to_string_lossy()
                            .starts_with(&format!("{}.", x.file_name()))
                    })
                })
            })
        });
        Self {
            primary_dir,
            fallback_dir,
            policy,
            fallback_active,
            recovered_records: 0,
        }
    }
    pub fn append_security_audit(&mut self, record: &Value) -> io::Result<()> {
        self.append_record(SpoolClass::SecurityAudit, record, Some(true))
    }
    pub fn append_record(
        &mut self,
        class: SpoolClass,
        record: &Value,
        override_sync: Option<bool>,
    ) -> io::Result<()> {
        if self.primary_dir == self.fallback_dir {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "primary and fallback must differ",
            ));
        }
        let mut bytes = serde_json::to_vec(record)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > self.policy.max_file_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "record exceeds segment limit",
            ));
        }
        // An override cannot disable a critical record's durability contract.
        let durable = class.requires_immediate_fsync() || override_sync.unwrap_or(false);
        if !self.fallback_active {
            match self.write_with_rotation(&self.primary_dir, class, &bytes, durable) {
                Ok(()) => return Ok(()),
                Err(e) if e.committed => return Err(e.error),
                Err(_) => {
                    self.fallback_active = true;
                }
            }
        }
        self.write_with_rotation(&self.fallback_dir, class, &bytes, durable)
            .map_err(|e| e.error)
    }
    fn write_with_rotation(
        &self,
        dir: &Path,
        class: SpoolClass,
        line: &[u8],
        durable: bool,
    ) -> Result<(), WriteFailure> {
        fs::create_dir_all(dir).map_err(fail)?;
        let paths = segments(dir, class).map_err(fail)?;
        // An immutable recovered segment is never appended to: its name is a recovery identity.
        if let Some(active) = paths.last().filter(|p| {
            !p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .contains(".recovered-")
        }) {
            let size = fs::metadata(active).map_err(fail)?.len();
            if size.saturating_add(line.len() as u64) <= self.policy.max_file_bytes {
                let mut bytes = fs::read(active).map_err(fail)?;
                bytes.extend_from_slice(line);
                return atomic_replace(dir, active, &bytes, durable);
            }
        }
        if paths.len() >= self.policy.max_rotated_files.saturating_add(1) {
            return Err(fail(no_space()));
        }
        let target = dir.join(format!("{}.{}", class.file_name(), stamp()));
        atomic_replace(dir, &target, line, durable)
    }
    pub fn try_recover_from_tmpfs(&mut self) -> io::Result<u64> {
        if self.primary_dir == self.fallback_dir {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "primary and fallback must differ",
            ));
        }
        if !self.fallback_dir.exists() {
            self.fallback_active = false;
            return Ok(0);
        }
        fs::create_dir_all(&self.primary_dir)?;
        let mut count = 0u64;
        for class in SpoolClass::ALL {
            for src in segments(&self.fallback_dir, class)? {
                let bytes = fs::read(&src)?;
                if bytes.len() as u64 > self.policy.max_file_bytes
                    || (!bytes.is_empty() && !bytes.ends_with(b"\n"))
                    || bytes
                        .split(|b| *b == b'\n')
                        .filter(|l| !l.is_empty())
                        .any(|l| serde_json::from_slice::<Value>(l).is_err())
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid fallback segment",
                    ));
                }
                let digest = format!("{:x}", Sha256::digest(&bytes));
                let source_id = src
                    .file_name()
                    .ok_or(io::ErrorKind::InvalidData)?
                    .to_string_lossy();
                let dst = self.primary_dir.join(format!(
                    "{}.recovered-{}-{}",
                    class.file_name(),
                    source_id,
                    digest
                ));
                if dst.exists() {
                    if fs::read(&dst)? != bytes {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "recovery identity conflict",
                        ));
                    }
                } else {
                    if segments(&self.primary_dir, class)?.len()
                        >= self.policy.max_rotated_files.saturating_add(1)
                    {
                        return Err(no_space());
                    }
                    atomic_replace(&self.primary_dir, &dst, &bytes, true).map_err(|e| e.error)?;
                }
                sync_dir(&self.primary_dir)?;
                fs::remove_file(&src)?;
                sync_dir(&self.fallback_dir)?;
                count = count.saturating_add(bytes.iter().filter(|b| **b == b'\n').count() as u64);
            }
        }
        self.fallback_active = false;
        self.recovered_records = self.recovered_records.saturating_add(count);
        Ok(count)
    }
    pub fn segment_paths(&self, class: SpoolClass) -> io::Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        for dir in [&self.primary_dir, &self.fallback_dir] {
            if dir.exists() {
                out.extend(segments(dir, class)?);
            }
        }
        Ok(out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn roots() -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("velox-spool-{}", stamp()));
        fs::create_dir(&root).unwrap();
        (root.clone(), root.join("primary"), root.join("fallback"))
    }
    #[test]
    fn bounded_segment_rotation_without_pruning() {
        let (root, p, f) = roots();
        let mut q = PersistentTelemetryQueue::with_policy(
            &p,
            &f,
            SpoolRetentionPolicy {
                max_file_bytes: 18,
                max_rotated_files: 1,
            },
        );
        for i in 0..4 {
            q.append_record(SpoolClass::AuditLong, &json!({"seq":i}), None)
                .unwrap();
        }
        let paths = q.segment_paths(SpoolClass::AuditLong).unwrap();
        assert!(paths.len() >= 2);
        assert!(paths.iter().all(|p| fs::metadata(p).unwrap().len() <= 18));
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn fallback_recovery_after_restart() {
        let (root, p, f) = roots();
        fs::write(&p, b"not a directory").unwrap();
        let mut q = PersistentTelemetryQueue::new(&p, &f);
        q.append_security_audit(&json!({"seq":1})).unwrap();
        assert!(q.fallback_active);
        drop(q);
        fs::remove_file(&p).unwrap();
        let mut q = PersistentTelemetryQueue::new(&p, &f);
        assert!(q.fallback_active);
        assert_eq!(q.try_recover_from_tmpfs().unwrap(), 1);
        assert_eq!(q.try_recover_from_tmpfs().unwrap(), 0);
        assert_eq!(q.segment_paths(SpoolClass::SecurityAudit).unwrap().len(), 1);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn recovery_replay_is_idempotent_at_segment_boundary() {
        let (root, p, f) = roots();
        fs::write(&p, b"blocked").unwrap();
        let mut q = PersistentTelemetryQueue::new(&p, &f);
        q.append_security_audit(&json!({"seq":9})).unwrap();
        let old = segments(&f, SpoolClass::SecurityAudit)
            .unwrap()
            .pop()
            .unwrap();
        let bytes = fs::read(&old).unwrap();
        fs::remove_file(&p).unwrap();
        assert_eq!(q.try_recover_from_tmpfs().unwrap(), 1);
        // Simulate a crash after the destination is durable but before source deletion.
        fs::write(&old, &bytes).unwrap();
        let mut restarted = PersistentTelemetryQueue::new(&p, &f);
        assert_eq!(restarted.try_recover_from_tmpfs().unwrap(), 1);
        assert_eq!(
            restarted
                .segment_paths(SpoolClass::SecurityAudit)
                .unwrap()
                .len(),
            1
        );
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn oversize_rejected_before_write() {
        let (root, p, f) = roots();
        let mut q = PersistentTelemetryQueue::with_policy(
            &p,
            &f,
            SpoolRetentionPolicy {
                max_file_bytes: 4,
                max_rotated_files: 1,
            },
        );
        assert!(q.append_security_audit(&json!({"long":"value"})).is_err());
        assert!(!p.exists());
        assert!(!f.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
