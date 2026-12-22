#![cfg(all(target_os = "linux", target_has_atomic = "64"))]
use velox_shm_ipc::{ConsumerSlot, PosixSpmrMapping, RingError, TracedCanonicalFrame};
static TEST_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn name() -> String {
    format!(
        "/velox-test-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        TEST_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}
fn frame(n: u64) -> TracedCanonicalFrame {
    TracedCanonicalFrame::new_root(9, n, n, 1, n as f64, 0, true).unwrap()
}
fn reopen(n: &str) -> PosixSpmrMapping {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match PosixSpmrMapping::open_producer(n) {
            Ok(p) => return p,
            Err(RingError::LeaseHeld) if std::time::Instant::now() < deadline => {
                std::thread::yield_now()
            }
            Err(e) => panic!("{e:?}"),
        }
    }
}
fn unlink(n: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match PosixSpmrMapping::unlink_after_shutdown(n) {
            Ok(()) => return,
            Err(RingError::LeaseHeld) if std::time::Instant::now() < deadline => {
                std::thread::yield_now()
            }
            Err(e) => panic!("{e:?}"),
        }
    }
}
#[test]
fn leased_roles_and_reopen() {
    let n = name();
    let mut p = PosixSpmrMapping::create(&n, 2).unwrap();
    let mut c = PosixSpmrMapping::open_consumer(&n, ConsumerSlot::SignalSentinel).unwrap();
    assert!(matches!(
        PosixSpmrMapping::open_producer(&n),
        Err(RingError::LeaseHeld)
    ));
    assert!(matches!(
        PosixSpmrMapping::open_consumer(&n, ConsumerSlot::SignalSentinel),
        Err(RingError::LeaseHeld)
    ));
    assert!(matches!(
        PosixSpmrMapping::unlink_after_shutdown(&n),
        Err(RingError::LeaseHeld)
    ));
    assert!(matches!(c.push_frame(frame(0)), Err(RingError::WrongRole)));
    for i in 0..3 {
        p.push_frame(frame(i)).unwrap();
    }
    let (f, d) = c
        .pop_frame_for(ConsumerSlot::SignalSentinel)
        .unwrap()
        .unwrap();
    assert_eq!((f.frame_seq, d), (1, 1));
    drop(p);
    let mut p = reopen(&n);
    p.push_frame(frame(3)).unwrap();
    assert_eq!(
        c.pop_frame_for(ConsumerSlot::SignalSentinel)
            .unwrap()
            .unwrap()
            .0
            .frame_seq,
        2
    );
    drop(p);
    drop(c);
    unlink(&n);
}
#[test]
#[ignore = "invoked only by subprocess integration test"]
fn child_fixture() {
    let Ok(n) = std::env::var("VELOX_SHM_TEST_CHILD") else {
        return;
    };
    let mut c = PosixSpmrMapping::open_consumer(&n, ConsumerSlot::MetricsExporter).unwrap();
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let shm_path = format!("/dev/shm{n}");
    let mut mappings: Vec<_> = maps
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            let (start, end) = fields.next()?.split_once('-')?;
            let len =
                usize::from_str_radix(end, 16).ok()? - usize::from_str_radix(start, 16).ok()?;
            let permissions = fields.next()?;
            let offset = usize::from_str_radix(fields.next()?, 16).ok()?;
            (fields.nth(2)? == shm_path).then_some((offset, permissions, len))
        })
        .collect();
    mappings.sort_unstable();
    let [(0, "rw-s", control_len), (payload_offset, "r--s", _)] = mappings.as_slice() else {
        panic!("unexpected shared-memory mappings: {mappings:?}");
    };
    assert_eq!(control_len, payload_offset);
    println!("VELOX_CHILD_READY");
    let mut prev = None;
    for _ in 0..200000 {
        match c.pop_frame_for(ConsumerSlot::MetricsExporter) {
            Ok(Some((f, _))) => {
                assert_eq!(f.value, f.frame_seq as f64);
                assert_eq!(f.ingest_boot_ns, f.frame_seq);
                assert!(prev.is_none_or(|p| p < f.frame_seq));
                prev = Some(f.frame_seq);
                if f.frame_seq == 999 {
                    return;
                }
            }
            Ok(None) | Err(RingError::Busy) => std::thread::yield_now(),
            Err(e) => panic!("{e:?}"),
        }
    }
    panic!("child did not see final frame")
}
#[test]
fn actual_subprocess_shared_memory() {
    let n = name();
    let mut producer = PosixSpmrMapping::create(&n, 16).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_fixture", "--ignored", "--nocapture"])
        .env("VELOX_SHM_TEST_CHILD", &n)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let drain = std::thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
        {
            if line.contains("VELOX_CHILD_READY") {
                let _ = tx.send(());
            }
        }
    });
    if rx.recv_timeout(std::time::Duration::from_secs(5)).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        drop(producer);
        let _ = PosixSpmrMapping::unlink_after_shutdown(&n);
        panic!("child did not attach");
    }
    for i in 0..1000 {
        producer.push_frame(frame(i)).unwrap();
        if i % 64 == 0 {
            std::thread::yield_now();
        }
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let success = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.success();
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    drain.join().unwrap();
    drop(producer);
    unlink(&n);
    assert!(success);
}

#[test]
#[ignore = "invoked only by subprocess integration test"]
fn crashed_producer_fixture() {
    let Ok(n) = std::env::var("VELOX_SHM_CRASH_CHILD") else {
        return;
    };
    let mut p = PosixSpmrMapping::create(&n, 4).unwrap();
    p.push_frame(frame(11)).unwrap();
    std::process::exit(0)
}
#[test]
fn producer_exit_releases_lease_without_drop() {
    let n = name();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crashed_producer_fixture", "--ignored"])
        .env("VELOX_SHM_CRASH_CHILD", &n)
        .status()
        .unwrap();
    assert!(status.success());
    let mut p = reopen(&n);
    p.push_frame(frame(12)).unwrap();
    let mut c = PosixSpmrMapping::open_consumer(&n, ConsumerSlot::SignalSentinel).unwrap();
    assert_eq!(
        c.pop_frame_for(ConsumerSlot::SignalSentinel)
            .unwrap()
            .unwrap()
            .0
            .frame_seq,
        11
    );
    assert_eq!(
        c.pop_frame_for(ConsumerSlot::SignalSentinel)
            .unwrap()
            .unwrap()
            .0
            .frame_seq,
        12
    );
    drop(p);
    drop(c);
    unlink(&n);
}

fn start_generation(n: &str) -> PosixSpmrMapping {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match PosixSpmrMapping::open_producer_new_generation(n) {
            Ok(p) => return p,
            Err(RingError::LeaseHeld | RingError::Busy) if std::time::Instant::now() < deadline => {
                std::thread::yield_now();
            }
            Err(e) => panic!("{e:?}"),
        }
    }
}

#[test]
#[ignore = "invoked only by subprocess integration test"]
fn epoch_producer_fixture() {
    let Ok(n) = std::env::var("VELOX_SHM_EPOCH_CHILD") else {
        return;
    };
    let mut producer = PosixSpmrMapping::open_producer(&n).unwrap();
    producer.push_frame(frame(11)).unwrap();
    producer.push_frame(frame(12)).unwrap();
    std::process::exit(0);
}

#[test]
fn process_restart_fences_old_frames_for_live_and_reopened_consumers() {
    let n = name();
    let producer = PosixSpmrMapping::create(&n, 2).unwrap();
    let budget = producer.mapped_bytes();
    let slot = ConsumerSlot::SignalSentinel;
    let mut reader = PosixSpmrMapping::open_consumer(&n, slot).unwrap();
    assert!(matches!(
        PosixSpmrMapping::open_producer_new_generation(&n),
        Err(RingError::LeaseHeld)
    ));
    assert_eq!(reader.generation(), 0);
    drop(producer);
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "epoch_producer_fixture", "--ignored"])
        .env("VELOX_SHM_EPOCH_CHILD", &n)
        .status()
        .unwrap();
    assert!(status.success());

    let observed_exit = std::time::Instant::now();
    let mut producer = start_generation(&n);
    eprintln!(
        "post-wait lease acquisition plus generation commit: {:?}",
        observed_exit.elapsed()
    );
    assert_eq!(producer.mapped_bytes(), budget);
    // Reuse source sequence numbers. Epoch fencing uses internal ring tickets.
    for n in 11..14 {
        producer.push_frame(frame(n)).unwrap();
    }
    assert!(matches!(
        reader.pop_frame_for(slot),
        Err(RingError::RebindRequired {
            previous: 0,
            current: 1
        })
    ));
    drop(reader);
    let mut reader = PosixSpmrMapping::open_consumer(&n, slot).unwrap();
    assert!(matches!(
        reader.pop_frame_for(slot),
        Err(RingError::RebindRequired {
            previous: 0,
            current: 1
        })
    ));
    let report = reader.rebind(slot).unwrap().unwrap();
    assert_eq!(
        (
            report.previous,
            report.current,
            report.discarded,
            report.total_discarded
        ),
        (0, 1, 2, 2)
    );
    assert_eq!(reader.rebind(slot).unwrap(), None);
    let (f, lost) = reader.pop_frame_for(slot).unwrap().unwrap();
    assert_eq!((f.frame_seq, lost), (12, 1));
    assert_eq!(reader.overrun_count(slot), 1);
    drop(reader);

    let mut reader = PosixSpmrMapping::open_consumer(&n, slot).unwrap();
    assert_eq!(reader.generation_discards(slot).unwrap(), 2);
    assert_eq!(reader.rebind(slot).unwrap(), None);
    let (f, lost) = reader.pop_frame_for(slot).unwrap().unwrap();
    assert_eq!((f.frame_seq, lost), (13, 0));
    let other_slot = ConsumerSlot::MetricsExporter;
    let mut late = PosixSpmrMapping::open_consumer(&n, other_slot).unwrap();
    assert!(matches!(
        late.pop_frame_for(other_slot),
        Err(RingError::RebindRequired {
            previous: 0,
            current: 1
        })
    ));
    assert_eq!(late.rebind(other_slot).unwrap().unwrap().discarded, 2);
    assert_eq!(late.pop_frame_for(other_slot).unwrap().unwrap().1, 1);

    drop(producer);
    drop(start_generation(&n));
    let mut producer = start_generation(&n);
    producer.push_frame(frame(101)).unwrap();
    assert!(matches!(
        reader.pop_frame_for(slot),
        Err(RingError::RebindRequired {
            previous: 1,
            current: 3
        })
    ));
    assert_eq!(reader.rebind(slot).unwrap().unwrap().discarded, 0);
    assert_eq!(
        reader.pop_frame_for(slot).unwrap().unwrap().0.frame_seq,
        101
    );
    drop(producer);
    drop(reader);
    drop(late);
    unlink(&n);
}

#[test]
fn spsc_restart_keeps_drop_newest_and_distinguishes_generation_discards() {
    let n = name();
    let slot = ConsumerSlot::SignalSentinel;
    let mut producer = PosixSpmrMapping::create_spsc(&n, 1).unwrap();
    assert!(matches!(
        PosixSpmrMapping::open_consumer(&n, ConsumerSlot::MetricsExporter),
        Err(RingError::WrongRole)
    ));
    producer.push_frame(frame(1)).unwrap();
    assert!(matches!(
        producer.push_frame(frame(2)),
        Err(RingError::Full)
    ));
    drop(producer);

    let mut producer = start_generation(&n);
    // Old unconsumed data still occupies the slot until the consumer rebinds.
    assert!(matches!(
        producer.push_frame(frame(3)),
        Err(RingError::Full)
    ));
    let mut reader = PosixSpmrMapping::open_consumer(&n, slot).unwrap();
    assert!(matches!(
        reader.pop_frame_for(slot),
        Err(RingError::RebindRequired { .. })
    ));
    assert_eq!(reader.rebind(slot).unwrap().unwrap().discarded, 1);
    assert_eq!(reader.overrun_count(slot), 2);
    producer.push_frame(frame(4)).unwrap();
    assert!(matches!(
        producer.push_frame(frame(5)),
        Err(RingError::Full)
    ));
    let (f, skipped) = reader.pop_frame_for(slot).unwrap().unwrap();
    assert_eq!((f.frame_seq, skipped), (4, 0));
    assert_eq!(reader.overrun_count(slot), 3);
    assert_eq!(reader.generation_discards(slot).unwrap(), 1);
    drop(reader);
    drop(producer);
    unlink(&n);
}
