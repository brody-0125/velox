use serde_json::{json, Value};
use std::{
    fs, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use velox_spool::{
    DeliveryState, PersistentTelemetryQueue as Queue,
    SpoolClass::{MediumWindow, SecurityAudit},
    SpoolRetentionPolicy, SpoolWriteLimits,
};

struct Rig(PathBuf);
impl Rig {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static DIR: AtomicU64 = AtomicU64::new(1);
        let path = std::env::temp_dir().join(format!(
            "velox-delivery-{}-{}-{}",
            std::process::id(),
            DIR.fetch_add(1, Ordering::Relaxed),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn queue(&self) -> Queue {
        Queue::new(self.0.join("store"), self.0.join("volatile"))
    }
}
impl Drop for Rig {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn events() -> [Value; 2] {
    [0, 1].map(|seq| json!({"key":"telemetry/host","event":{"seq":seq}}))
}

#[test]
fn batch_never_leaves_a_prefix_even_if_one_record_would_fit() {
    let rig = Rig::new();
    let mut q = Queue::with_policy(
        rig.0.join("store"),
        rig.0.join("volatile"),
        SpoolRetentionPolicy {
            max_file_bytes: 64,
            max_rotated_files: 0,
        },
    );
    q.append_record(MediumWindow, &events()[0], None).unwrap();
    let path = q.segment_paths(MediumWindow).unwrap().pop().unwrap();
    let before = fs::read(&path).unwrap();
    assert!(q
        .append_records(MediumWindow, &events(), Some(true))
        .is_err());
    assert!(q.append_records(MediumWindow, &[], Some(true)).is_err());
    assert!(q
        .stage_http(MediumWindow, &events(), b"url", b"body")
        .is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!q.fallback_active);
    assert_eq!(q.segment_paths(MediumWindow).unwrap(), [path]);
}

#[test]
fn lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send() {
    let rig = Rig::new();
    let mut q = rig.queue();
    let pending = q
        .stage_http(MediumWindow, &events(), b"endpoint", b"wire")
        .unwrap()
        .unwrap();
    let record = q.delivery_ledger(MediumWindow).unwrap().pop().unwrap();
    let size = fs::metadata(&record.path).unwrap().len();
    q = q
        .with_write_limits(SpoolWriteLimits {
            class_bytes: [size; 6],
            max_attempt_bytes: 4096,
            window: std::time::Duration::from_secs(1),
        })
        .unwrap();
    assert_eq!(
        q.acknowledge_http(pending, "1".repeat(64))
            .unwrap_err()
            .kind(),
        io::ErrorKind::StorageFull
    );
    let mut restarted = rig.queue();
    assert_eq!(
        restarted.delivery_ledger(MediumWindow).unwrap(),
        std::slice::from_ref(&record)
    );
    assert_eq!(record.state, DeliveryState::Unknown);
    assert!(
        matches!(restarted.stage_http(SecurityAudit,&events(),b"new-url",b"different-wire"),Err(e) if e.kind()==io::ErrorKind::AlreadyExists)
    );
    let mut tx = fs::read_to_string(&record.path).unwrap();
    tx = tx.replace("\"seq\":0", "\"seq\":4");
    fs::write(&record.path, tx).unwrap();
    assert!(restarted.delivery_ledger(MediumWindow).is_err());
    assert!(restarted
        .stage_http(MediumWindow, &events(), b"endpoint", b"wire")
        .is_err());
}

#[test]
fn expired_before_send_preserves_payload_and_blocks_replay_across_restart() {
    let rig = Rig::new();
    let mut q = rig.queue();
    let pending = q
        .stage_http(MediumWindow, &events(), b"endpoint", b"wire")
        .unwrap()
        .unwrap();
    let id = pending.id().to_owned();
    q.expire_http_before_send(pending).unwrap();
    let mut restarted = rig.queue();
    let row = restarted
        .delivery_ledger(MediumWindow)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(row.id, id);
    assert_eq!(row.count, 2);
    assert!(row.response_sha256.is_none());
    assert_eq!(row.state, DeliveryState::ClockExpired);
    assert_eq!(
        restarted.segment_paths(MediumWindow).unwrap(),
        std::slice::from_ref(&row.path)
    );
    let data = fs::read_to_string(&row.path).unwrap();
    let contents: Vec<Value> = data
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(contents.len(), 2);
    for (saved, original) in contents.iter().zip(events()) {
        assert_eq!(saved["event"], original["event"]);
        assert_eq!(saved["delivery"], "clock-expired");
    }
    assert!(
        matches!(restarted.stage_http(SecurityAudit, &events(), b"other", b"wire"),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists)
    );
    fs::write(&row.path, data.replace("clock-expired", "delivery-unknown")).unwrap();
    assert!(restarted.delivery_ledger(MediumWindow).is_err());
}

#[test]
fn concurrent_writers_admit_at_most_one_attempt() {
    let rig = Rig::new();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let mut q = rig.queue();
            std::thread::spawn(move || {
                q.stage_http(MediumWindow, &events(), b"url", b"data")
                    .is_ok()
            })
        })
        .collect();
    let admitted = handles
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(|ok| *ok)
        .count();
    assert_eq!(admitted, 1);
    assert_eq!(rig.queue().delivery_ledger(MediumWindow).unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn private_segments_reject_links_and_aliased_directories() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let rig = Rig::new();
    let mut q = rig.queue();
    q.append_records(SecurityAudit, &events(), Some(true))
        .unwrap();
    let path = q.segment_paths(SecurityAudit).unwrap().pop().unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    symlink(rig.0.join("store"), rig.0.join("volatile")).unwrap();
    assert!(q.append_records(SecurityAudit, &events(), None).is_err());
    assert!(q.try_recover_from_tmpfs().is_err());
    symlink(&path, path.with_file_name("security_audit.ndjson.link")).unwrap();
    assert!(q.segment_paths(SecurityAudit).is_err());
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a private 64 KiB tmpfs, see scripts/test-spool-enospc.sh"]
fn private_tmpfs_enospc() {
    let rig = Rig::new();
    let primary = PathBuf::from(std::env::var_os("VELOX_ENOSPC_ROOT").unwrap()).join("primary");
    let mut q = Queue::new(&primary, rig.0.join("volatile"));
    let data = [0, 1].map(|seq| json!({"seq":seq,"body":"s".repeat(40*1024)}));
    q.append_security_audit(&json!({"seq":-1})).unwrap();
    let committed = q.segment_paths(SecurityAudit).unwrap().pop().unwrap();
    let original = fs::read(&committed).unwrap();
    // Never attempt a host disk fill. This fixed ~80 KiB transaction cannot fit
    // on the private mount, even when it has no other writers.
    let mut attempt = Queue::new(&primary, rig.0.join("unsent"));
    let staged = attempt
        .stage_http(
            MediumWindow,
            &[
                json!({"key":"telemetry/x","event":data[0]}),
                json!({"key":"telemetry/x","event":data[1]}),
            ],
            b"url",
            b"data",
        )
        .unwrap();
    assert!(staged.is_none());
    let saved = attempt.segment_paths(MediumWindow).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(
        fs::read_to_string(&saved[0])
            .unwrap()
            .matches("not-sent")
            .count(),
        2
    );
    assert!(q.delivery_ledger(MediumWindow).unwrap().is_empty());
    q.append_records(SecurityAudit, &data, Some(true)).unwrap();
    assert!(q.fallback_active);
    assert_eq!(fs::read(&committed).unwrap(), original);
    assert_eq!(
        q.try_recover_from_tmpfs().unwrap_err().kind(),
        io::ErrorKind::StorageFull
    );
    // Recovery failed after freezing the first fallback batch. Later writes
    // must be separate and must not change the frozen bytes.
    q.append_security_audit(&json!({"seq":2})).unwrap();
    assert_eq!(q.segment_paths(SecurityAudit).unwrap().len(), 3);
    let mut recovered = Queue::new(rig.0.join("replacement"), rig.0.join("volatile"));
    assert_eq!(recovered.try_recover_from_tmpfs().unwrap(), 3);
    assert_eq!(recovered.try_recover_from_tmpfs().unwrap(), 0);
    let mut seqs = Vec::new();
    for path in recovered.segment_paths(SecurityAudit).unwrap() {
        for line in fs::read_to_string(path).unwrap().lines() {
            seqs.push(
                serde_json::from_str::<Value>(line).unwrap()["seq"]
                    .as_i64()
                    .unwrap(),
            );
        }
    }
    seqs.sort();
    assert_eq!(seqs, [0, 1, 2]);
    eprintln!("ENOSPC: original=1 pending=0 fallback=3 recovered=3 second_recovery=0");
}

#[cfg(unix)]
#[test]
fn reopening_shared_storage_never_grants_audit_or_delivery_authority() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    let dir = rig.0.join("store");
    let mut q = rig.queue();
    let pending = q
        .stage_http(MediumWindow, &events(), b"url", b"wire")
        .unwrap()
        .unwrap();
    let record = q.delivery_ledger(MediumWindow).unwrap().pop().unwrap();
    let saved = fs::read(&record.path).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o750)).unwrap();
    assert!(rig.queue().append_persistent_audit(&events()[0]).is_err());
    assert!(rig.queue().delivery_ledger(MediumWindow).is_err());
    assert!(q.acknowledge_http(pending, "2".repeat(64)).is_err());
    assert!(q
        .stage_http(SecurityAudit, &events(), b"url", b"wire")
        .is_err());
    assert!(!rig.0.join("volatile").exists());
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&record.path, fs::Permissions::from_mode(0o640)).unwrap();
    assert!(rig.queue().delivery_ledger(MediumWindow).is_err());
    fs::set_permissions(&record.path, fs::Permissions::from_mode(0o600)).unwrap();
    let alias = rig.0.join("alias");
    fs::hard_link(&record.path, &alias).unwrap();
    assert!(q.delivery_ledger(MediumWindow).is_err());
    fs::remove_file(alias).unwrap();
    assert_eq!(saved, fs::read(&record.path).unwrap());
    assert_eq!(q.delivery_ledger(MediumWindow).unwrap(), [record]);
}

#[cfg(unix)]
#[test]
fn counted_admission_includes_pending_segments_and_external_changes() {
    use std::os::unix::fs::OpenOptionsExt;
    let rig = Rig::new();
    let mut q = rig.queue();
    let out = [json!({"key":"s","event":{"seq":0}})];
    q.stage_http(MediumWindow, &out, b"url", b"body")
        .unwrap()
        .unwrap();
    let ledger = q.delivery_ledger(MediumWindow).unwrap();
    let first = fs::metadata(&ledger[0].path).unwrap().len();
    let dir = rig.0.join("store");
    let mut q = q
        .with_write_limits(SpoolWriteLimits {
            class_bytes: [first * 2 + 9; 6],
            max_attempt_bytes: 65536,
            window: std::time::Duration::from_secs(60),
        })
        .unwrap();
    let add = |name: &str| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join(name))
            .unwrap()
            .set_len(5)
            .unwrap()
    };
    add("medium_window.ndjson.000");
    add(".pending-medium_window.ndjson.test");
    add(".pending-security_audit.ndjson.other");
    let next = [json!({"key":"s","event":{"seq":1}})];
    assert!(
        matches!(q.stage_http(MediumWindow,&next,b"url",b"body"),Err(e) if e.kind()==io::ErrorKind::StorageFull)
    );
    assert_eq!(q.delivery_ledger(MediumWindow).unwrap(), ledger);
    assert_eq!(q.write_stats().unwrap().attempted_bytes, 0);
    fs::remove_file(dir.join(".pending-medium_window.ndjson.test")).unwrap();
    q.stage_http(MediumWindow, &next, b"url", b"body")
        .unwrap()
        .unwrap();
    assert_eq!(q.write_stats().unwrap().attempted_bytes, first);
    assert_eq!(rig.queue().delivery_ledger(MediumWindow).unwrap().len(), 2);
}

#[cfg(unix)]
#[test]
fn admission_rechecks_links_permissions_and_unknown_pending_files() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let rig = Rig::new();
    let mut q = rig
        .queue()
        .with_write_limits(SpoolWriteLimits {
            class_bytes: [65536; 6],
            max_attempt_bytes: 65536,
            window: std::time::Duration::from_secs(60),
        })
        .unwrap();
    q.stage_http(MediumWindow, &events(), b"url", b"wire")
        .unwrap()
        .unwrap();
    let record = q.delivery_ledger(MediumWindow).unwrap().pop().unwrap();
    let dir = rig.0.join("store");
    let next = [json!({"key":"s","event":{"seq":20}})];
    let reject =
        |q: &mut Queue| assert!(q.stage_http(MediumWindow, &next, b"url", b"wire").is_err());
    let tmp = dir.join(".pending-unknown");
    fs::write(&tmp, []).unwrap();
    reject(&mut q);
    fs::remove_file(tmp).unwrap();
    let link = dir.join(".http-v1-medium_window.ndjson-alias");
    symlink(&record.path, &link).unwrap();
    reject(&mut q);
    fs::remove_file(&link).unwrap();
    fs::hard_link(&record.path, &link).unwrap();
    reject(&mut q);
    fs::remove_file(link).unwrap();
    fs::set_permissions(&record.path, fs::Permissions::from_mode(0o644)).unwrap();
    reject(&mut q);
    fs::set_permissions(&record.path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(rig.queue().delivery_ledger(MediumWindow).unwrap(), [record]);
    assert!(!rig.0.join("volatile").exists());
    q.stage_http(MediumWindow, &next, b"url", b"wire")
        .unwrap()
        .unwrap();
}
