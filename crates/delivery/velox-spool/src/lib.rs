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
mod delivery;
mod write_budget;
pub use compressed_spool::CompressedSpoolWriter;
pub use delivery::{DeliveryRecord, DeliveryState, PendingDelivery};
use write_budget::{pending_prefix, WriteBudget};
pub use write_budget::{SpoolWriteLimits, SpoolWriteStats};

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
    disallow_fallback: bool,
}
fn fail(e: io::Error) -> WriteFailure {
    WriteFailure {
        error: e,
        committed: false,
        disallow_fallback: false,
    }
}
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}
fn ensure_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if !dir.try_exists()? {
        let parent = dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        if !parent.try_exists()? {
            ensure_dir(parent)?;
        }
        if let Err(e) = builder.create(dir) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
        }
        sync_dir(parent)?;
    }
    check_directory(dir)
}
// Existing stores must meet the same isolation policy as new ones. Never
// take ownership of or silently change permissions on an operator's files.
fn check_private(meta: &fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o077 != 0
            || (meta.is_file() && meta.nlink() != 1)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    Ok(())
}
fn check_directory(dir: &Path) -> io::Result<()> {
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    check_private(&meta)
}
fn checked_file(path: &Path) -> io::Result<fs::Metadata> {
    checked_metadata(path.symlink_metadata()?)
}

fn checked_metadata(meta: fs::Metadata) -> io::Result<fs::Metadata> {
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    check_private(&meta)?;
    Ok(meta)
}
fn private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.write(true).create_new(true).open(path)
}
/// Each atomic replacement either retains the old file or installs a complete new file.
/// A post-rename sync failure is ambiguous and never causes automatic fallback.
fn atomic_replace(
    class: SpoolClass,
    dir: &Path,
    target: &Path,
    data: &[u8],
    durable: bool,
) -> Result<(), WriteFailure> {
    atomic_replace_with(class, dir, target, data, durable, File::write_all)
}

fn atomic_replace_with(
    class: SpoolClass,
    dir: &Path,
    target: &Path,
    data: &[u8],
    durable: bool,
    write_data: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
) -> Result<(), WriteFailure> {
    let tmp = dir.join(format!("{}{}", pending_prefix(class), stamp()));
    let mut f = private_file(&tmp).map_err(fail)?;
    let prep = (|| {
        write_data(&mut f, data)?;
        if durable {
            f.sync_all()?;
        }
        Ok::<_, io::Error>(())
    })();
    drop(f);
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
            disallow_fallback: true,
        })?;
    }
    Ok(())
}
fn segments(dir: &Path, class: SpoolClass) -> io::Result<Vec<PathBuf>> {
    check_directory(dir)?;
    let prefix = format!("{}.", class.file_name());
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name();
        if name.to_string_lossy().starts_with(&prefix) {
            checked_file(&e.path())?;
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
type Replace = fn(SpoolClass, &Path, &Path, &[u8], bool) -> Result<(), WriteFailure>;

pub struct PersistentTelemetryQueue {
    primary_dir: PathBuf,
    fallback_dir: PathBuf,
    policy: SpoolRetentionPolicy,
    budget: Option<WriteBudget>,
    replace: Replace,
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
        let fallback_active = check_directory(&fallback_dir)
            .and_then(|_| fs::read_dir(&fallback_dir))
            .ok()
            .is_some_and(|mut t| {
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
            budget: None,
            replace: atomic_replace,
            fallback_active,
            recovered_records: 0,
        }
    }
    /// Enable per-class budgets for a queue that exclusively owns both directories.
    /// The limits account for staged copies before a rename and apply on recovery.
    pub fn with_write_limits(mut self, limits: SpoolWriteLimits) -> io::Result<Self> {
        if self.budget.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "spool write limits already enabled",
            ));
        }
        self.budget = Some(WriteBudget::new(limits)?);
        Ok(self)
    }

    pub fn write_stats(&self) -> Option<SpoolWriteStats> {
        self.budget.as_ref().map(|b| b.stats)
    }

    fn put(
        &mut self,
        class: SpoolClass,
        dir: &Path,
        target: &Path,
        bytes: &[u8],
        durable: bool,
    ) -> Result<(), WriteFailure> {
        if let Some(budget) = &mut self.budget {
            budget.admit(dir, class, bytes.len() as u64)?;
        }
        self.replace_admitted(class, dir, target, bytes, durable)
    }

    // Call only after checking any enabled budget under the same directory lock.
    fn replace_admitted(
        &mut self,
        class: SpoolClass,
        dir: &Path,
        target: &Path,
        bytes: &[u8],
        durable: bool,
    ) -> Result<(), WriteFailure> {
        let result = (self.replace)(class, dir, target, bytes, durable);
        if let (Err(_), Some(budget)) = (&result, &mut self.budget) {
            budget.stats.write_failures = budget.stats.write_failures.saturating_add(1);
        }
        result
    }

    pub fn append_security_audit(&mut self, record: &Value) -> io::Result<()> {
        self.append_record(SpoolClass::SecurityAudit, record, Some(true))
    }
    /// Privileged admission requires persistent audit storage. A volatile
    /// fallback cannot authorize it, even when ordinary spooling may continue.
    pub fn append_persistent_audit(&mut self, record: &Value) -> io::Result<()> {
        self.check_distinct()?;
        if self.fallback_active {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let data = encode_lines(std::slice::from_ref(record), self.policy.max_file_bytes)?;
        self.write_with_rotation(
            &self.primary_dir.clone(),
            SpoolClass::SecurityAudit,
            &data,
            true,
        )
        .map_err(|failure| failure.error)
    }
    pub fn append_record(
        &mut self,
        class: SpoolClass,
        record: &Value,
        override_sync: Option<bool>,
    ) -> io::Result<()> {
        self.append_records(class, std::slice::from_ref(record), override_sync)
    }

    /// A batch occupies one segment. Never publish a prefix, even across rotation.
    pub fn append_records(
        &mut self,
        class: SpoolClass,
        records: &[Value],
        override_sync: Option<bool>,
    ) -> io::Result<()> {
        self.check_distinct()?;
        let bytes = encode_lines(records, self.policy.max_file_bytes)?;
        // An override cannot disable a critical record's durability contract.
        let durable = class.requires_immediate_fsync() || override_sync.unwrap_or(false);
        if !self.fallback_active {
            match self.write_with_rotation(&self.primary_dir.clone(), class, &bytes, durable) {
                Ok(()) => return Ok(()),
                Err(e) if e.committed || e.disallow_fallback => return Err(e.error),
                Err(_) => {
                    self.fallback_active = true;
                }
            }
        }
        self.write_with_rotation(&self.fallback_dir.clone(), class, &bytes, durable)
            .map_err(|e| e.error)
    }
    fn write_with_rotation(
        &mut self,
        dir: &Path,
        class: SpoolClass,
        line: &[u8],
        durable: bool,
    ) -> Result<(), WriteFailure> {
        ensure_dir(dir).map_err(fail)?;
        let _lock = lock_directory(dir).map_err(|error| WriteFailure {
            error,
            committed: false,
            disallow_fallback: true,
        })?;
        let paths = segments(dir, class).map_err(fail)?;
        // An immutable recovered segment is never appended to: its name is a recovery identity.
        if let Some(active) = paths.iter().rev().find(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            !name.contains(".recovered-") && !name.contains(".frozen-")
        }) {
            let size = fs::metadata(active).map_err(fail)?.len();
            if size.saturating_add(line.len() as u64) <= self.policy.max_file_bytes {
                let mut bytes = fs::read(active).map_err(fail)?;
                bytes.extend_from_slice(line);
                return self.put(class, dir, active, &bytes, durable);
            }
        }
        if paths.len() >= self.policy.max_rotated_files.saturating_add(1) {
            return Err(fail(no_space()));
        }
        let target = dir.join(format!("{}.{}", class.file_name(), stamp()));
        self.put(class, dir, &target, line, durable)
    }
    pub fn try_recover_from_tmpfs(&mut self) -> io::Result<u64> {
        if self.primary_dir == self.fallback_dir {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "primary and fallback must differ",
            ));
        }
        if !self.fallback_dir.try_exists()? {
            self.fallback_active = false;
            return Ok(0);
        }
        ensure_dir(&self.primary_dir)?;
        ensure_dir(&self.fallback_dir)?;
        self.check_distinct()?;
        let _primary = lock_directory(&self.primary_dir)?;
        let _fallback = lock_directory(&self.fallback_dir)?;
        let mut count = 0u64;
        for class in SpoolClass::ALL {
            for src in segments(&self.fallback_dir, class)? {
                // Freeze before copying. After a crash between copy and unlink a
                // new fallback write must never extend the recovered source.
                let original = src
                    .file_name()
                    .ok_or(io::ErrorKind::InvalidData)?
                    .to_string_lossy();
                let prefix = format!("{}.frozen-", class.file_name());
                let src = if original.starts_with(&prefix) {
                    src.clone()
                } else {
                    let frozen = self.fallback_dir.join(format!("{prefix}{original}"));
                    if frozen.try_exists()? {
                        return Err(io::ErrorKind::AlreadyExists.into());
                    }
                    fs::rename(&src, &frozen)?;
                    frozen
                };
                sync_dir(&self.fallback_dir)?;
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
                let frozen_name = src
                    .file_name()
                    .ok_or(io::ErrorKind::InvalidData)?
                    .to_string_lossy();
                let source_id = frozen_name
                    .strip_prefix(&prefix)
                    .ok_or(io::ErrorKind::InvalidData)?;
                let dst = self.primary_dir.join(format!(
                    "{}.recovered-{}-{}",
                    class.file_name(),
                    source_id,
                    digest
                ));
                if dst.try_exists()? {
                    checked_file(&dst)?;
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
                    self.put(class, &self.primary_dir.clone(), &dst, &bytes, true)
                        .map_err(|e| e.error)?;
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
    /// List retained payloads for inspection, including HTTP attempts that
    /// expired before dispatch. These paths never authorize replay.
    pub fn segment_paths(&self, class: SpoolClass) -> io::Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        for dir in [&self.primary_dir, &self.fallback_dir] {
            if dir.try_exists()? {
                out.extend(segments(dir, class)?);
            }
        }
        if self.primary_dir.is_dir() {
            out.extend(
                self.delivery_ledger(class)?
                    .into_iter()
                    .filter(|r| r.state != DeliveryState::Accepted)
                    .map(|r| r.path),
            );
        }
        Ok(out)
    }
    /// Count abandoned staging bytes under the same exclusive directory lock
    /// as writers. They cannot be promoted to deliveries or acknowledged.
    pub fn interrupted_writes(&self, class: SpoolClass) -> io::Result<(u64, u64)> {
        self.check_distinct()?;
        let prefix = pending_prefix(class);
        let (mut count, mut bytes) = (0u64, 0u64);
        for dir in [&self.primary_dir, &self.fallback_dir] {
            if !dir.try_exists()? {
                continue;
            }
            if !dir.symlink_metadata()?.is_dir() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let _lock = lock_directory(dir)?;
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    if !entry.file_type()?.is_file() {
                        return Err(io::ErrorKind::InvalidData.into());
                    }
                    bytes = bytes
                        .checked_add(entry.metadata()?.len())
                        .ok_or_else(no_space)?;
                    count = count.checked_add(1).ok_or_else(no_space)?;
                }
            }
        }
        Ok((count, bytes))
    }
}
fn lock_directory(dir: &Path) -> io::Result<File> {
    check_directory(dir)?;
    let f = File::open(dir)?;
    // A fork can briefly retain the open description until exec closes it.
    // Bound contention. Never block a writer indefinitely or switch stores.
    for _ in 0..32 {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(std::fs::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(1))
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(io::ErrorKind::WouldBlock.into())
}
fn encode_lines(records: &[Value], limit: u64) -> io::Result<Vec<u8>> {
    if records.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::new();
    for record in records {
        serde_json::to_writer(&mut bytes, record)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "batch exceeds segment limit",
            ));
        }
    }
    Ok(bytes)
}
impl PersistentTelemetryQueue {
    fn check_distinct(&self) -> io::Result<()> {
        for dir in [&self.primary_dir, &self.fallback_dir] {
            if dir.is_dir() {
                check_directory(dir)?;
            }
        }
        if self.primary_dir == self.fallback_dir
            || (self.primary_dir.is_dir()
                && self.fallback_dir.is_dir()
                && self.primary_dir.canonicalize()? == self.fallback_dir.canonicalize()?)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(())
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
        private_file(&old).unwrap().write_all(&bytes).unwrap();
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

    fn limits(class_bytes: [u64; 6], max_attempt_bytes: u64) -> SpoolWriteLimits {
        SpoolWriteLimits {
            class_bytes,
            max_attempt_bytes,
            window: std::time::Duration::from_secs(60),
        }
    }

    #[test]
    fn class_quota_preserves_other_classes_and_counts_staging() {
        let (root, p, f) = roots();
        let mut q = PersistentTelemetryQueue::new(&p, &f)
            .with_write_limits(limits([25; 6], 100))
            .unwrap();
        q.append_record(SpoolClass::ShortRaw, &json!({"seq":1}), None)
            .unwrap();
        let e = q
            .append_record(SpoolClass::ShortRaw, &json!({"seq":2}), None)
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::StorageFull);
        assert!(!q.fallback_active && !f.exists());
        q.append_security_audit(&json!({"seq":3})).unwrap();
        let stored = q.segment_paths(SpoolClass::ShortRaw).unwrap();
        assert_eq!(fs::read(&stored[0]).unwrap(), b"{\"seq\":1}\n");
        assert_eq!(
            q.write_stats().unwrap(),
            SpoolWriteStats {
                attempted_bytes: 20,
                quota_rejections: 1,
                ..Default::default()
            }
        );
        let mut reopen = PersistentTelemetryQueue::new(&p, &f)
            .with_write_limits(limits([25; 6], 100))
            .unwrap();
        assert_eq!(
            reopen
                .append_record(SpoolClass::ShortRaw, &json!({"seq":4}), None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::StorageFull
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn write_rate_counts_full_replacement_and_refuses_without_fallback() {
        let (root, p, f) = roots();
        let mut q = PersistentTelemetryQueue::new(&p, &f)
            .with_write_limits(limits([100; 6], 30))
            .unwrap();
        q.append_security_audit(&json!({"seq":1})).unwrap();
        q.append_security_audit(&json!({"seq":2})).unwrap();
        let e = q.append_security_audit(&json!({"seq":3})).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        assert!(!f.exists());
        assert_eq!(
            q.write_stats().unwrap(),
            SpoolWriteStats {
                attempted_bytes: 30,
                rate_rejections: 1,
                ..Default::default()
            }
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn synthetic_disk_full(
        class: SpoolClass,
        dir: &Path,
        target: &Path,
        data: &[u8],
        durable: bool,
    ) -> Result<(), WriteFailure> {
        atomic_replace_with(class, dir, target, data, durable, |file, data| {
            if dir.ends_with("primary") {
                file.write_all(&data[..1])?;
                return Err(io::ErrorKind::StorageFull.into());
            }
            file.write_all(data)
        })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kill_mid_replacement_preserves_old_segment_and_quarantines_partial_bytes() {
        const CHILD: &str = "VELOX_TEST_INTERRUPTED_REPLACE";
        if let Some(root) = std::env::var_os(CHILD) {
            let root = PathBuf::from(root);
            let mut queue =
                PersistentTelemetryQueue::new(root.join("primary"), root.join("fallback"));
            queue.replace = |class, dir, target, bytes, durable| {
                atomic_replace_with(class, dir, target, bytes, durable, |file, bytes| {
                    file.write_all(&bytes[..7])?;
                    file.sync_all()?;
                    private_file(&dir.join("staged"))?;
                    std::thread::sleep(std::time::Duration::from_secs(15));
                    Err(io::ErrorKind::TimedOut.into())
                })
            };
            let _ = queue.append_records(
                SpoolClass::SecurityAudit,
                &[json!({"seq":1}), json!({"seq":2})],
                None,
            );
            panic!("test parent did not interrupt the writer");
        }
        let (root, p, f) = roots();
        let mut queue = PersistentTelemetryQueue::new(&p, &f);
        let class = SpoolClass::SecurityAudit;
        queue.append_security_audit(&json!({"seq":0})).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("kill_mid_replacement_preserves_old_segment")
            .env(CHILD, &root)
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        while !p.join("staged").exists() && start.elapsed() < std::time::Duration::from_secs(8) {
            assert!(child.try_wait().unwrap().is_none());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        let mut queue = PersistentTelemetryQueue::new(&p, &f);
        assert_eq!(queue.interrupted_writes(class).unwrap(), (1, 7));
        let paths = queue.segment_paths(class).unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(fs::read(&paths[0]).unwrap(), b"{\"seq\":0}\n");
        assert_eq!(queue.try_recover_from_tmpfs().unwrap(), 0);
        queue
            .append_records(class, &[json!({"seq":1}), json!({"seq":2})], None)
            .unwrap();
        assert_eq!(
            fs::read(&paths[0]).unwrap(),
            b"{\"seq\":0}\n{\"seq\":1}\n{\"seq\":2}\n"
        );
        eprintln!("interrupted replacement: previous=1 staged_files=1 staged_bytes=7 committed_after_restart=3");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn partial_disk_full_charges_attempt_and_cleans_temporary_file() {
        let (root, p, f) = roots();
        let mut q = PersistentTelemetryQueue::new(&p, &f)
            .with_write_limits(limits([100; 6], 20))
            .unwrap();
        q.replace = synthetic_disk_full;
        q.append_security_audit(&json!({"seq":1})).unwrap();
        assert!(q.fallback_active);
        assert_eq!(fs::read_dir(&p).unwrap().count(), 0);
        let stored = q.segment_paths(SpoolClass::SecurityAudit).unwrap();
        assert_eq!(fs::read(&stored[0]).unwrap(), b"{\"seq\":1}\n");
        assert_eq!(
            q.write_stats().unwrap(),
            SpoolWriteStats {
                attempted_bytes: 20,
                write_failures: 1,
                ..Default::default()
            }
        );
        let e = q.try_recover_from_tmpfs().unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::WouldBlock);
        let frozen = q.segment_paths(SpoolClass::SecurityAudit).unwrap();
        assert_eq!(frozen.len(), 1);
        assert_eq!(fs::read(&frozen[0]).unwrap(), b"{\"seq\":1}\n");
        drop(q);
        let mut q = PersistentTelemetryQueue::new(&p, &f)
            .with_write_limits(limits([100; 6], 20))
            .unwrap();
        assert_eq!(q.try_recover_from_tmpfs().unwrap(), 1);
        assert_eq!(q.write_stats().unwrap().attempted_bytes, 10);
        assert_eq!(q.try_recover_from_tmpfs().unwrap(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn pending_bytes_are_counted_without_becoming_visible_records() {
        let (root, p, f) = roots();
        ensure_dir(&p).unwrap();
        fs::write(
            p.join(format!(
                "{}leftover",
                pending_prefix(SpoolClass::SecurityAudit)
            )),
            b"0123456789",
        )
        .unwrap();
        let mut q = PersistentTelemetryQueue::new(&p, &f)
            .with_write_limits(limits([19; 6], 30))
            .unwrap();
        assert_eq!(
            q.append_security_audit(&json!({"seq":1}))
                .unwrap_err()
                .kind(),
            io::ErrorKind::StorageFull
        );
        assert!(q
            .segment_paths(SpoolClass::SecurityAudit)
            .unwrap()
            .is_empty());
        assert_eq!(q.write_stats().unwrap().attempted_bytes, 0);
        fs::remove_dir_all(root).unwrap();
    }
}
