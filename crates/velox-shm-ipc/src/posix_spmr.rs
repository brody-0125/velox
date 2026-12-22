//! Linux POSIX shared memory adapter. The owner controls the name and all attachers.
//! A live mapping must never be truncated or unlinked/recreated by another process.
use crate::spmr_ring::{consume, publish, valid_capacity, AtomicFrame, Header};
use crate::{ConsumerSlot, RingError, TracedCanonicalFrame, SHM_MAGIC_SPMR};
use std::{
    ffi::CString,
    io,
    mem::{align_of, size_of},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr::NonNull,
    sync::atomic::Ordering,
};

const INIT_LOCK: i64 = 0;
const PRODUCER_LOCK: i64 = 1;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Producer,
    Consumer(usize),
}

fn name_c(name: &str) -> Result<CString, RingError> {
    let Some(inner) = name.strip_prefix('/') else {
        return Err(RingError::InvalidLayout);
    };
    if inner.is_empty()
        || inner.len() > 120
        || !inner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(RingError::InvalidLayout);
    }
    CString::new(name).map_err(|_| RingError::InvalidLayout)
}
fn control_len() -> Result<usize, RingError> {
    let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
        .map_err(|_| RingError::InvalidLayout)?;
    if !page.is_power_of_two() || page < size_of::<Header>() || page < align_of::<AtomicFrame>() {
        return Err(RingError::InvalidLayout);
    }
    Ok(page)
}
fn size(cap: usize, control_len: usize) -> Result<usize, RingError> {
    if !valid_capacity(cap) {
        return Err(RingError::Capacity);
    }
    control_len
        .checked_add(
            cap.checked_mul(size_of::<AtomicFrame>())
                .ok_or(RingError::Capacity)?,
        )
        .ok_or(RingError::Capacity)
}
fn lock(fd: &OwnedFd, offset: i64, kind: libc::c_short) -> Result<(), RingError> {
    // OFD locks are associated with each independently opened file description. Unlike
    // PID-only ownership, exiting or closing the last descriptor releases the lease.
    let mut l = libc::flock {
        l_type: kind,
        l_whence: libc::SEEK_SET as _,
        l_start: offset as _,
        l_len: 1,
        l_pid: 0,
    };
    let rc = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_OFD_SETLK, &mut l as *mut _) };
    if rc == 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if matches!(e.raw_os_error(), Some(libc::EACCES | libc::EAGAIN)) {
        Err(RingError::LeaseHeld)
    } else {
        Err(e.into())
    }
}
fn open(name: &CString, create: bool, writable: bool) -> Result<OwnedFd, RingError> {
    let mut flags = if writable {
        libc::O_RDWR
    } else {
        libc::O_RDONLY
    } | libc::O_CLOEXEC;
    if create {
        flags |= libc::O_CREAT | libc::O_EXCL
    }
    let fd = unsafe { libc::shm_open(name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    // The successful call owns a fresh descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}
fn checked_stat(fd: &OwnedFd) -> Result<libc::stat, RingError> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(fd.as_raw_fd(), status.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let s = unsafe { status.assume_init() };
    if s.st_uid != unsafe { libc::geteuid() }
        || s.st_mode & 0o077 != 0
        || s.st_mode & libc::S_IFMT != libc::S_IFREG
    {
        return Err(RingError::InvalidLayout);
    }
    Ok(s)
}
struct Mapping {
    ptr: NonNull<u8>,
    len: usize,
}
impl Mapping {
    fn map(fd: &OwnedFd, len: usize, offset: usize, writable: bool) -> Result<Self, RingError> {
        let protection = libc::PROT_READ | if writable { libc::PROT_WRITE } else { 0 };
        let offset = libc::off_t::try_from(offset).map_err(|_| RingError::InvalidLayout)?;
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                protection,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                offset,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().into());
        }
        let Some(ptr) = NonNull::new(ptr.cast::<u8>()) else {
            unsafe { libc::munmap(ptr, len) };
            return Err(RingError::InvalidLayout);
        };
        if !(ptr.as_ptr() as usize).is_multiple_of(align_of::<Header>()) {
            unsafe { libc::munmap(ptr.as_ptr().cast(), len) };
            return Err(RingError::InvalidLayout);
        }
        Ok(Self { ptr, len })
    }
    fn header(&self) -> &Header {
        unsafe { &*self.ptr.as_ptr().cast::<Header>() }
    }
    fn slots(&self, cap: usize) -> &[AtomicFrame] {
        // The payload mapping has exactly cap initialized AtomicFrame slots.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr().cast::<AtomicFrame>(), cap) }
    }
    fn initialize_header(&mut self, cap: usize, len: usize, overwrite: bool) {
        // Only the exclusive creator initializes mappings, under the init lock.
        unsafe {
            self.ptr
                .as_ptr()
                .cast::<Header>()
                .write(Header::new(cap, len, overwrite))
        };
    }
    fn initialize_slots(&mut self, cap: usize) {
        unsafe {
            let slots = self.ptr.as_ptr().cast::<AtomicFrame>();
            for i in 0..cap {
                slots.add(i).write(AtomicFrame::new());
            }
        }
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}
pub struct PosixSpmrMapping {
    control: Mapping,
    payload: Mapping,
    _fd: OwnedFd,
    cap: usize,
    role: Role,
    reported_drops: u64,
}
impl PosixSpmrMapping {
    /// Create an owner-only object and hold the producer lease. Existing names fail closed.
    pub fn create(name: &str, capacity: usize) -> Result<Self, RingError> {
        Self::create_mode(name, capacity, true)
    }
    pub fn create_spsc(name: &str, capacity: usize) -> Result<Self, RingError> {
        Self::create_mode(name, capacity, false)
    }
    fn create_mode(name: &str, capacity: usize, overwrite: bool) -> Result<Self, RingError> {
        let control_len = control_len()?;
        let len = size(capacity, control_len)?;
        let name = name_c(name)?;
        let fd = open(&name, true, true)?;
        let result = (|| {
            lock(&fd, INIT_LOCK, libc::F_WRLCK as _)?;
            if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
                return Err(io::Error::last_os_error().into());
            }
            let mut control = Mapping::map(&fd, control_len, 0, true)?;
            let mut payload = Mapping::map(&fd, len - control_len, control_len, true)?;
            payload.initialize_slots(capacity);
            control.initialize_header(capacity, len, overwrite);
            lock(&fd, PRODUCER_LOCK, libc::F_WRLCK as _)?;
            lock(&fd, INIT_LOCK, libc::F_UNLCK as _)?;
            Ok(Self {
                control,
                payload,
                _fd: fd,
                cap: capacity,
                role: Role::Producer,
                reported_drops: 0,
            })
        })();
        if result.is_err() {
            unsafe { libc::shm_unlink(name.as_ptr()) };
        }
        result
    }
    /// Reopen after producer exit; an active producer prevents acquiring the OFD lease.
    pub fn open_producer(name: &str) -> Result<Self, RingError> {
        Self::attach(name, Role::Producer)
    }
    pub fn open_consumer(name: &str, slot: ConsumerSlot) -> Result<Self, RingError> {
        Self::attach(name, Role::Consumer(slot.index()))
    }
    fn attach(name: &str, role: Role) -> Result<Self, RingError> {
        let name = name_c(name)?;
        let fd = open(&name, false, true)?;
        lock(&fd, INIT_LOCK, libc::F_RDLCK as _)?;
        let control_len = control_len()?;
        let stat = checked_stat(&fd)?;
        let len = usize::try_from(stat.st_size).map_err(|_| RingError::InvalidLayout)?;
        if len <= control_len || len > size(crate::spmr_ring::MAX_CAPACITY, control_len)? {
            return Err(RingError::InvalidLayout);
        }
        let control = Mapping::map(&fd, control_len, 0, true)?;
        let h = control.header();
        let cap = usize::try_from(h.capacity).map_err(|_| RingError::InvalidLayout)?;
        if h.magic != SHM_MAGIC_SPMR
            || h.layout_bytes != len as u64
            || size(cap, control_len)? != len
            || h.mode > 1
            || h.head.0.load(Ordering::SeqCst) > u64::MAX / 2
        {
            return Err(RingError::InvalidLayout);
        }
        let offset = match role {
            Role::Producer => PRODUCER_LOCK,
            Role::Consumer(id) => {
                if h.mode == 0 && id != 0 {
                    return Err(RingError::WrongRole);
                }
                2 + id as i64
            }
        };
        lock(&fd, offset, libc::F_WRLCK as _)?;
        let payload = if role == Role::Producer {
            Mapping::map(&fd, len - control_len, control_len, true)?
        } else {
            // An O_RDONLY descriptor also keeps this shared VMA from acquiring write
            // permission. Confirm it names the same object as the leased control fd.
            let read_fd = open(&name, false, false)?;
            let read_stat = checked_stat(&read_fd)?;
            if (stat.st_dev, stat.st_ino, stat.st_size)
                != (read_stat.st_dev, read_stat.st_ino, read_stat.st_size)
            {
                return Err(RingError::InvalidLayout);
            }
            Mapping::map(&read_fd, len - control_len, control_len, false)?
        };
        lock(&fd, INIT_LOCK, libc::F_UNLCK as _)?;
        let reported_drops = match role {
            Role::Producer => 0,
            Role::Consumer(id) => h.drops[id].0.load(Ordering::Relaxed),
        };
        Ok(Self {
            control,
            payload,
            _fd: fd,
            cap,
            role,
            reported_drops,
        })
    }
    pub fn push_frame(&mut self, frame: TracedCanonicalFrame) -> Result<(), RingError> {
        if self.role != Role::Producer {
            return Err(RingError::WrongRole);
        }
        publish(self.control.header(), self.payload.slots(self.cap), frame)
    }
    pub fn pop_frame_for(
        &mut self,
        slot: ConsumerSlot,
    ) -> Result<Option<(TracedCanonicalFrame, u64)>, RingError> {
        if self.role != Role::Consumer(slot.index()) {
            return Err(RingError::WrongRole);
        }
        let next = consume(
            self.control.header(),
            self.payload.slots(self.cap),
            slot.index(),
        )?;
        Ok(next.map(|(frame, _)| {
            let total = self.overrun_count(slot);
            let skipped = if self.control.header().mode == 1 {
                total.saturating_sub(self.reported_drops)
            } else {
                0
            };
            self.reported_drops = total;
            (frame, skipped)
        }))
    }
    pub fn overrun_count(&self, slot: ConsumerSlot) -> u64 {
        self.control.header().drops[slot.index()]
            .0
            .load(Ordering::Relaxed)
    }
    /// Call only after all producers and consumers have stopped. Unlinking a live name
    /// could otherwise create split-brain mappings under the same name.
    pub fn unlink_after_shutdown(name: &str) -> Result<(), RingError> {
        let n = name_c(name)?;
        let fd = open(&n, false, true)?;
        lock(&fd, INIT_LOCK, libc::F_WRLCK as _)?;
        lock(&fd, PRODUCER_LOCK, libc::F_WRLCK as _)?;
        for i in 0..crate::MAX_CONSUMERS {
            lock(&fd, 2 + i as i64, libc::F_WRLCK as _)?;
        }
        if unsafe { libc::shm_unlink(n.as_ptr()) } != 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revision_three_fixture_is_rejected_by_both_roles() {
        struct Fixture(CString);
        impl Drop for Fixture {
            fn drop(&mut self) {
                unsafe { libc::shm_unlink(self.0.as_ptr()) };
            }
        }

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!("/velox-rev3-{}-{nonce}", std::process::id());
        let cname = name_c(&name).unwrap();
        let fd = open(&cname, true, true).unwrap();
        let _fixture = Fixture(cname);
        let cap = (control_len().unwrap() / size_of::<AtomicFrame>()).next_power_of_two();
        let old_len = size_of::<Header>() + cap * size_of::<AtomicFrame>();
        assert_eq!(
            unsafe { libc::ftruncate(fd.as_raw_fd(), old_len as libc::off_t) },
            0
        );
        let mapping = Mapping::map(&fd, old_len, 0, true).unwrap();
        let mut header = Header::new(cap, old_len, true);
        header.magic = 0x564c_5853_504d_5233;
        // The test owns this new object exclusively. Revision 3 stored slots
        // immediately after the header, without page-width padding.
        unsafe {
            let header_ptr = mapping.ptr.as_ptr().cast::<Header>();
            header_ptr.write(header);
            let slots = header_ptr.add(1).cast::<AtomicFrame>();
            for i in 0..cap {
                slots.add(i).write(AtomicFrame::new());
            }
        }
        drop(mapping);
        drop(fd);

        assert!(matches!(
            PosixSpmrMapping::open_producer(&name),
            Err(RingError::InvalidLayout)
        ));
        assert!(matches!(
            PosixSpmrMapping::open_consumer(&name, ConsumerSlot::SignalSentinel),
            Err(RingError::InvalidLayout)
        ));
    }
}
