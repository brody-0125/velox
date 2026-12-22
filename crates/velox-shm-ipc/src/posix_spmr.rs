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
fn size(cap: usize) -> Result<usize, RingError> {
    if !valid_capacity(cap) || !size_of::<Header>().is_multiple_of(align_of::<AtomicFrame>()) {
        return Err(RingError::Capacity);
    }
    size_of::<Header>()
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
fn open(name: &CString, create: bool) -> Result<OwnedFd, RingError> {
    let mut flags = libc::O_RDWR | libc::O_CLOEXEC;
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
fn checked_len(fd: &OwnedFd) -> Result<usize, RingError> {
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
    let n = usize::try_from(s.st_size).map_err(|_| RingError::InvalidLayout)?;
    if n < size_of::<Header>() || n > size(crate::spmr_ring::MAX_CAPACITY)? {
        return Err(RingError::InvalidLayout);
    }
    Ok(n)
}
struct Mapping {
    ptr: NonNull<u8>,
    len: usize,
}
impl Mapping {
    fn map(fd: &OwnedFd, len: usize) -> Result<Self, RingError> {
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error().into());
        }
        let ptr = NonNull::new(ptr.cast::<u8>()).ok_or(RingError::InvalidLayout)?;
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
        // Callers validate the exact mapping size and capacity under initialization lock.
        unsafe {
            std::slice::from_raw_parts(
                self.ptr
                    .as_ptr()
                    .add(size_of::<Header>())
                    .cast::<AtomicFrame>(),
                cap,
            )
        }
    }
    fn initialize(&mut self, cap: usize, overwrite: bool) {
        // Only exclusive creator under initialization lock calls this, before exposure to attachers.
        unsafe {
            self.ptr
                .as_ptr()
                .cast::<Header>()
                .write(Header::new(cap, self.len, overwrite));
            let slots = self
                .ptr
                .as_ptr()
                .add(size_of::<Header>())
                .cast::<AtomicFrame>();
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
    mapping: Mapping,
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
        let len = size(capacity)?;
        let name = name_c(name)?;
        let fd = open(&name, true)?;
        let result = (|| {
            lock(&fd, INIT_LOCK, libc::F_WRLCK as _)?;
            if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
                return Err(io::Error::last_os_error().into());
            }
            let mut mapping = Mapping::map(&fd, len)?;
            mapping.initialize(capacity, overwrite);
            lock(&fd, PRODUCER_LOCK, libc::F_WRLCK as _)?;
            lock(&fd, INIT_LOCK, libc::F_UNLCK as _)?;
            Ok(Self {
                mapping,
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
        let fd = open(&name, false)?;
        lock(&fd, INIT_LOCK, libc::F_RDLCK as _)?;
        let len = checked_len(&fd)?;
        let mapping = Mapping::map(&fd, len)?;
        let h = mapping.header();
        let cap = usize::try_from(h.capacity).map_err(|_| RingError::InvalidLayout)?;
        if h.magic != SHM_MAGIC_SPMR
            || h.layout_bytes != len as u64
            || size(cap)? != len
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
        lock(&fd, INIT_LOCK, libc::F_UNLCK as _)?;
        let reported_drops = match role {
            Role::Producer => 0,
            Role::Consumer(id) => h.drops[id].0.load(Ordering::Relaxed),
        };
        Ok(Self {
            mapping,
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
        publish(self.mapping.header(), self.mapping.slots(self.cap), frame)
    }
    pub fn pop_frame_for(
        &mut self,
        slot: ConsumerSlot,
    ) -> Result<Option<(TracedCanonicalFrame, u64)>, RingError> {
        if self.role != Role::Consumer(slot.index()) {
            return Err(RingError::WrongRole);
        }
        let next = consume(
            self.mapping.header(),
            self.mapping.slots(self.cap),
            slot.index(),
        )?;
        Ok(next.map(|(frame, _)| {
            let total = self.overrun_count(slot);
            let skipped = if self.mapping.header().mode == 1 {
                total.saturating_sub(self.reported_drops)
            } else {
                0
            };
            self.reported_drops = total;
            (frame, skipped)
        }))
    }
    pub fn overrun_count(&self, slot: ConsumerSlot) -> u64 {
        self.mapping.header().drops[slot.index()]
            .0
            .load(Ordering::Relaxed)
    }
    /// Call only after all producers and consumers have stopped. Unlinking a live name
    /// could otherwise create split-brain mappings under the same name.
    pub fn unlink_after_shutdown(name: &str) -> Result<(), RingError> {
        let n = name_c(name)?;
        let fd = open(&n, false)?;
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
