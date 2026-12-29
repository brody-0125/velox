use super::{check_directory, checked_metadata, SpoolClass, WriteFailure};
use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

/// Exclusive logical byte allowances, in [SpoolClass::ALL] order, in each
/// spool directory. One shared fixed window bounds write attempts across
/// directories, including temporary copies and recovery.
#[derive(Debug, Clone, Copy)]
pub struct SpoolWriteLimits {
    pub class_bytes: [u64; SpoolClass::ALL.len()],
    pub max_attempt_bytes: u64,
    pub window: Duration,
}

/// Counters for one bounded queue instance, not filesystem usage metrics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpoolWriteStats {
    pub attempted_bytes: u64,
    pub quota_rejections: u64,
    pub rate_rejections: u64,
    pub write_failures: u64,
}

pub(crate) struct WriteBudget {
    limits: SpoolWriteLimits,
    since: Instant,
    used: u64,
    pub(crate) stats: SpoolWriteStats,
}

impl WriteBudget {
    pub(crate) fn new(limits: SpoolWriteLimits) -> io::Result<Self> {
        if limits.window.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "zero spool write window",
            ));
        }
        Ok(Self {
            limits,
            since: Instant::now(),
            used: 0,
            stats: SpoolWriteStats::default(),
        })
    }

    pub(crate) fn admit(
        &mut self,
        dir: &Path,
        class: SpoolClass,
        bytes: u64,
    ) -> Result<(), WriteFailure> {
        let usage = scan_usage(dir, class, Scan::Budget).map_err(|error| WriteFailure {
            error,
            committed: false,
            disallow_fallback: true,
        })?;
        self.admit_counted(class, bytes, usage.resident)
    }

    pub(super) fn admit_counted(
        &mut self,
        class: SpoolClass,
        bytes: u64,
        resident: u64,
    ) -> Result<(), WriteFailure> {
        if resident
            .checked_add(bytes)
            .is_none_or(|v| v > self.limits.class_bytes[class as usize])
        {
            self.stats.quota_rejections = self.stats.quota_rejections.saturating_add(1);
            return Err(rejected(
                io::ErrorKind::StorageFull,
                "spool class byte quota exhausted",
            ));
        }
        self.charge(bytes, Instant::now())
    }

    fn charge(&mut self, bytes: u64, now: Instant) -> Result<(), WriteFailure> {
        if now.saturating_duration_since(self.since) >= self.limits.window {
            self.since = now;
            self.used = 0;
        }
        let Some(next) = self
            .used
            .checked_add(bytes)
            .filter(|n| *n <= self.limits.max_attempt_bytes)
        else {
            self.stats.rate_rejections = self.stats.rate_rejections.saturating_add(1);
            return Err(rejected(
                io::ErrorKind::WouldBlock,
                "spool write-attempt window exhausted",
            ));
        };
        self.used = next;
        self.stats.attempted_bytes = self.stats.attempted_bytes.saturating_add(bytes);
        Ok(())
    }
}

fn rejected(kind: io::ErrorKind, message: &'static str) -> WriteFailure {
    WriteFailure {
        error: io::Error::new(kind, message),
        committed: false,
        disallow_fallback: true,
    }
}

pub(crate) fn pending_prefix(class: SpoolClass) -> String {
    format!(".pending-{}.", class.file_name())
}

#[derive(Default)]
pub(super) struct Usage {
    pub(super) slots: usize,
    pub(super) journal: u64,
    pub(super) resident: u64,
}

pub(super) enum Scan {
    Budget,
    Stage { with_budget: bool },
}

fn counted_len(meta: fs::Metadata, private: bool) -> io::Result<u64> {
    if private {
        return Ok(checked_metadata(meta)?.len());
    }
    // Temporary files count toward the byte budget even when they could
    // never be published. They still have to be regular files.
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid pending spool entry",
        ));
    }
    Ok(meta.len())
}

/// A fresh snapshot for one admission. Do not retain it across lock releases.
/// Directory-entry metadata does not follow symbolic links. No global index
/// can outlive a failed replacement, process restart or another queue's write.
pub(super) fn scan_usage(dir: &Path, class: SpoolClass, mode: Scan) -> io::Result<Usage> {
    let include_budget = !matches!(mode, Scan::Stage { with_budget: false });
    check_directory(dir)?;
    let journal = super::delivery::prefix(class);
    let segment = format!("{}.", class.file_name());
    let pending = pending_prefix(class);
    let mut usage = Usage::default();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let raw = entry.file_name();
        let name = raw.as_encoded_bytes();
        if name.starts_with(journal.as_bytes()) {
            let len = counted_len(entry.metadata()?, matches!(mode, Scan::Stage { .. }))?;
            usage.slots += 1;
            usage.journal = checked_sum(usage.journal, len)?;
        } else if include_budget {
            if name.starts_with(segment.as_bytes()) || name.starts_with(pending.as_bytes()) {
                let len = counted_len(entry.metadata()?, name.starts_with(segment.as_bytes()))?;
                usage.resident = checked_sum(usage.resident, len)?;
            } else if name.starts_with(b".pending-")
                && !SpoolClass::ALL
                    .iter()
                    .any(|c| name.starts_with(pending_prefix(*c).as_bytes()))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unclassified pending spool entry",
                ));
            }
        }
    }
    usage.resident = checked_sum(usage.resident, usage.journal)?;
    Ok(usage)
}

fn checked_sum(a: u64, b: u64) -> io::Result<u64> {
    a.checked_add(b).ok_or_else(super::no_space)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_resets_without_refunding_failed_attempts() {
        let mut budget = WriteBudget::new(SpoolWriteLimits {
            class_bytes: [100; 6],
            max_attempt_bytes: 8,
            window: Duration::from_secs(1),
        })
        .unwrap();
        let start = budget.since;
        budget.charge(8, start).unwrap();
        let error = budget
            .charge(1, start + Duration::from_millis(999))
            .unwrap_err();
        assert_eq!(error.error.kind(), io::ErrorKind::WouldBlock);
        assert!(error.disallow_fallback);
        budget.charge(8, start + Duration::from_secs(1)).unwrap();
        assert_eq!(budget.stats.attempted_bytes, 16);
        assert_eq!(budget.stats.rate_rejections, 1);
    }
}
