//! Immutable finite replay. Only the parent produces frames. Observers inherit
//! a sealed anonymous file and keep all cursors in private process memory.
use crate::{
    spmr_ring::MAX_CAPACITY, ConsumerSlot, PosixSpmrMapping, RingError,
    TracedCanonicalFrame as Frame,
};
use rustix::fs::{fcntl_add_seals, fcntl_get_seals, memfd_create, MemfdFlags, SealFlags};
use std::{
    fs::File,
    io::{self, Write},
    os::{fd::AsFd, unix::fs::FileExt},
};

pub const SEALED_STDIN: &str = "--sealed-stdin";
const MAGIC: &[u8; 8] = b"VLXSNAP1";
const HEADER: u64 = 16;
const SIZE: u64 = 64;

fn required() -> SealFlags {
    SealFlags::SEAL | SealFlags::WRITE | SealFlags::SHRINK | SealFlags::GROW
}
fn validate(frame: &Frame, index: u64) -> Result<(), RingError> {
    frame.validate()?;
    if frame.frame_seq != index + 1 || frame.time_trusted != 0 {
        return Err(RingError::InvalidLayout);
    }
    Ok(())
}
fn binary(frame: &Frame) -> [u8; 64] {
    let mut data = [0; 64];
    for (chunk, word) in data.as_chunks_mut::<8>().0.iter_mut().zip(frame.to_words()) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
    data
}

/// Compare the sealed file against the validated input before handing out
/// descriptors. An intervening writer can at most make publication fail.
pub fn seal(frames: &[Frame]) -> Result<File, RingError> {
    if frames.is_empty() || frames.len() > MAX_CAPACITY {
        return Err(RingError::Capacity);
    }
    let mut file = File::from(
        memfd_create(
            "velox-replay",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )
        .map_err(io::Error::from)?,
    );
    file.write_all(MAGIC)?;
    file.write_all(&(frames.len() as u64).to_le_bytes())?;
    for (i, frame) in frames.iter().enumerate() {
        validate(frame, i as u64)?;
        file.write_all(&binary(frame))?;
    }
    fcntl_add_seals(&file, required()).map_err(io::Error::from)?;
    if check(&file)? != frames.len() as u64 {
        return Err(RingError::InvalidLayout);
    }
    for (i, frame) in frames.iter().enumerate() {
        let mut actual = [0; 64];
        file.read_exact_at(&mut actual, HEADER + SIZE * i as u64)?;
        if actual != binary(frame) {
            return Err(RingError::InvalidLayout);
        }
    }
    Ok(file)
}
fn check(file: &File) -> Result<u64, RingError> {
    if !fcntl_get_seals(file)
        .map_err(io::Error::from)?
        .contains(required())
    {
        return Err(RingError::InvalidLayout);
    }
    let mut header = [0; 16];
    file.read_exact_at(&mut header, 0)?;
    let count = u64::from_le_bytes(header[8..].try_into().expect("fixed header"));
    if &header[..8] != MAGIC
        || !(1..=MAX_CAPACITY as u64).contains(&count)
        || file.metadata()?.len() != HEADER + SIZE * count
    {
        return Err(RingError::InvalidLayout);
    }
    Ok(count)
}

pub struct ObserverInput(Source);
enum Source {
    Ring(PosixSpmrMapping),
    Replay {
        file: File,
        slot: ConsumerSlot,
        next: u64,
        count: u64,
    },
}
impl ObserverInput {
    pub fn open(name: &str, slot: ConsumerSlot) -> Result<Self, RingError> {
        if name != SEALED_STDIN {
            return PosixSpmrMapping::open_consumer(name, slot)
                .map(|ring| Self(Source::Ring(ring)));
        }
        let input = io::stdin().as_fd().try_clone_to_owned()?;
        Self::sealed(File::from(input), slot)
    }
    fn sealed(file: File, slot: ConsumerSlot) -> Result<Self, RingError> {
        let count = check(&file)?;
        Ok(Self(Source::Replay {
            file,
            slot,
            next: 0,
            count,
        }))
    }
    pub fn pop_frame_for(
        &mut self,
        consumer: ConsumerSlot,
    ) -> Result<Option<(Frame, u64)>, RingError> {
        match &mut self.0 {
            Source::Ring(ring) => ring.pop_frame_for(consumer),
            Source::Replay {
                file,
                slot,
                next,
                count,
            } => {
                if *slot != consumer {
                    return Err(RingError::WrongRole);
                }
                if *next == *count {
                    return Ok(None);
                }
                let mut bytes = [0; 64];
                file.read_exact_at(&mut bytes, HEADER + SIZE * *next)?;
                let words = std::array::from_fn(|i| {
                    u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().expect("fixed word"))
                });
                let frame = Frame::from_words(words)?;
                validate(&frame, *next)?;
                *next += 1;
                Ok(Some((frame, 0)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::OpenOptions,
        process::{Command, Stdio},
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
            .status()
            .unwrap();
        assert!(status.success());
        let mut input = ObserverInput::sealed(file, SLOT).unwrap();
        assert!(matches!(
            input.pop_frame_for(ConsumerSlot::VssAdapter),
            Err(RingError::WrongRole)
        ));
        assert_eq!(input.pop_frame_for(SLOT).unwrap(), Some((sample(), 0)));
        assert_eq!(input.pop_frame_for(SLOT).unwrap(), None);
    }

    #[test]
    fn rejects_mutable_partial_truncated_and_inconsistent_snapshots() {
        let mut file = File::from(memfd_create("bad-replay", MemfdFlags::ALLOW_SEALING).unwrap());
        file.write_all(MAGIC).unwrap();
        file.write_all(&1_u64.to_le_bytes()).unwrap();
        assert!(check(&file).is_err());
        fcntl_add_seals(&file, SealFlags::WRITE).unwrap();
        assert!(check(&file).is_err());
        fcntl_add_seals(&file, required()).unwrap();
        assert!(check(&file).is_err());
        assert!(seal(&[]).is_err());
        assert!(seal(&[sample(), sample()]).is_err());
        let mut bad = sample();
        bad.time_trusted = 1;
        assert!(seal(&[bad]).is_err());
    }
}
