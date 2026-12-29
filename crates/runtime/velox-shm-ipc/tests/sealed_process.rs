#![cfg(all(target_os = "linux", target_has_atomic = "64"))]
// Isolate fork/exec from in-process POSIX lease tests. Close-on-exec
// descriptors are still inherited during the brief interval before exec.
use std::{
    fs::OpenOptions,
    process::{Command, Stdio},
};
use std::{io, os::unix::fs::FileExt};
use velox_shm_ipc::{
    sealed::{seal, ObserverInput, SEALED_STDIN},
    ConsumerSlot, TracedCanonicalFrame as Frame,
};
const SLOT: ConsumerSlot = ConsumerSlot::SpoolWriter;
fn sample() -> Frame {
    Frame::new_root(7, 1, 1, 1, 5.0, 0, false).unwrap()
}
#[test]
fn same_uid_observer_cannot_modify_header_payload_or_length() {
    const CHILD: &str = "VELOX_SEALED_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let mut input = ObserverInput::open(SEALED_STDIN, SLOT).unwrap();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/proc/self/fd/0")
            .unwrap();
        for offset in [0, 8, 16, 79] {
            assert_eq!(
                file.write_at(&[0], offset).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        for len in [0, 81] {
            assert_eq!(
                file.set_len(len).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        assert_eq!(input.pop_frame_for(SLOT).unwrap(), Some((sample(), 0)));
        return;
    }
    let file = seal(&[sample()]).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .arg("same_uid_observer_cannot_modify_header_payload_or_length")
        .env(CHILD, "1")
        .stdin(Stdio::from(file.try_clone().unwrap()))
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(String::from_utf8_lossy(&status.stdout).contains("1 passed"));
}
