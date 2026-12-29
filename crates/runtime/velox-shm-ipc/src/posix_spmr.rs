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
const GENERATION_LOCK: i64 = 2 + crate::MAX_CONSUMERS as i64;

struct GenerationGuard<'a>(&'a OwnedFd);

impl<'a> GenerationGuard<'a> {
    fn new(fd: &'a OwnedFd, kind: libc::c_short) -> Result<Self, RingError> {
        lock(fd, GENERATION_LOCK, kind).map_err(|error| match error {
            RingError::LeaseHeld => RingError::Busy,
            other => other,
        })?;
        Ok(Self(fd))
    }
}
impl Drop for GenerationGuard<'_> {
    fn drop(&mut self) {
        // This open description and its lock remain live until this guard drops.
        let _ = lock(self.0, GENERATION_LOCK, libc::F_UNLCK as _);
    }
}

/// Result of moving a consumer's durable slot cursor to the active generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RebindReport {
    pub previous: u64,
    pub current: u64,
    /// Unconsumed tickets before generation start, including already overwritten ones.
    pub discarded: u64,
    /// Cumulative generation discards for this slot and object.
    pub total_discarded: u64,
}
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
    // SAFETY: _SC_PAGESIZE is a Linux sysconf selector with no pointer arguments.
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
    // SAFETY: F_OFD_SETLK takes a pointer to a live flock. Both l and fd outlive the call.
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
    // SAFETY: name is a NUL-terminated CString borrowed for this call.
    let fd = unsafe { libc::shm_open(name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: shm_open returned a fresh nonnegative descriptor. Transfer it once to OwnedFd.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}
fn checked_stat(fd: &OwnedFd) -> Result<libc::stat, RingError> {
    let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fd stays open and status provides aligned, writable space for one stat.
    if unsafe { libc::fstat(fd.as_raw_fd(), status.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    // SAFETY: fstat succeeded and initialized the stat fields.
    let s = unsafe { status.assume_init() };
    // SAFETY: geteuid takes no arguments and has no caller preconditions.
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
        // SAFETY: Callers size the object with ftruncate or check its length with fstat.
        // The live fd covers this region starting at offset zero or one page. Peers
        // must keep the object at that size for the lifetime of every mapping.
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
            // SAFETY: A successful mapping at address zero still needs unmapping.
            unsafe { libc::munmap(ptr, len) };
            return Err(RingError::InvalidLayout);
        };
        if !(ptr.as_ptr() as usize).is_multiple_of(align_of::<Header>()) {
            // SAFETY: No Mapping owns this region yet. Release the original address and length.
            unsafe { libc::munmap(ptr.as_ptr().cast(), len) };
            return Err(RingError::InvalidLayout);
        }
        Ok(Self { ptr, len })
    }
    fn header(&self) -> &Header {
        // SAFETY: control_len and map check the control page's size and alignment.
        // Header contains only u64 and atomic words, valid even before checking magic.
        // The init lock excludes initialization during attach. Peers must leave the
        // plain fields immutable, and the borrow ends before unmapping.
        unsafe { &*self.ptr.as_ptr().cast::<Header>() }
    }
    fn slots(&self, cap: usize) -> &[AtomicFrame] {
        // SAFETY: size bounds cap and attach checks the exact payload length. The
        // creator initializes all slots before releasing the init lock. AtomicFrame
        // shares Header's alignment. The slice borrows one live mapping, and peers
        // must access these slots only through atomics.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr().cast::<AtomicFrame>(), cap) }
    }
    fn initialize_header(&mut self, cap: usize, len: usize, overwrite: bool) {
        // SAFETY: The creator holds the exclusive init lock and owns a writable
        // control page checked for Header size and alignment by control_len and map.
        unsafe {
            self.ptr
                .as_ptr()
                .cast::<Header>()
                .write(Header::new(cap, len, overwrite))
        };
    }
    fn initialize_slots(&mut self, cap: usize) {
        // SAFETY: Under the exclusive init lock, create_mode maps exactly cap
        // writable slots. The page-aligned base and each stride align AtomicFrame.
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
        // SAFETY: This Mapping owns the original mmap range. No derived borrow
        // survives Drop, including when a later construction step fails.
        unsafe { libc::munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}
pub struct PosixSpmrMapping {
    control: Mapping,
    payload: Mapping,
    fd: OwnedFd,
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
            // SAFETY: This is the fresh writable descriptor, before any mappings exist.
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
                fd,
                cap: capacity,
                role: Role::Producer,
                reported_drops: 0,
            })
        })();
        if result.is_err() {
            // SAFETY: The creator's CString remains live through cleanup of the name.
            unsafe { libc::shm_unlink(name.as_ptr()) };
        }
        result
    }
    /// Reopen after producer exit; an active producer prevents acquiring the OFD lease.
    pub fn open_producer(name: &str) -> Result<Self, RingError> {
        Self::attach(name, Role::Producer)
    }
    /// Restart on the same object, fencing all pre-restart tickets. Both role and
    /// generation locks must be obtainable; retry Busy without changing the name.
    pub fn open_producer_new_generation(name: &str) -> Result<Self, RingError> {
        let producer = Self::open_producer(name)?;
        {
            let _guard = GenerationGuard::new(&producer.fd, libc::F_WRLCK as _)?;
            let h = producer.control.header();
            let next = h
                .generation
                .load(Ordering::SeqCst)
                .checked_add(1)
                .ok_or(RingError::SequenceExhausted)?;
            // Publish only after writing the inactive boundary. A producer that
            // exits between these stores leaves the active generation intact.
            h.generation_start[(next & 1) as usize]
                .store(h.head.0.load(Ordering::SeqCst), Ordering::SeqCst);
            h.generation.store(next, Ordering::SeqCst);
        }
        Ok(producer)
    }

    /// The allocated byte budget including one control page and all payload slots.
    pub fn mapped_bytes(&self) -> usize {
        self.control.len + self.payload.len
    }

    /// Check the published generation without changing the slot cursor.
    pub fn generation(&self) -> u64 {
        self.control.header().generation.load(Ordering::SeqCst)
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
        // An attacher may have opened its descriptor before shutdown unlinked
        // the name. Match it to a fresh descriptor while the init lease is held.
        // For consumers, O_RDONLY also prevents upgrading the payload VMA.
        let read_fd = open(&name, false, false)?;
        let read_stat = checked_stat(&read_fd)?;
        if (stat.st_dev, stat.st_ino, stat.st_size)
            != (read_stat.st_dev, read_stat.st_ino, read_stat.st_size)
        {
            return Err(RingError::InvalidLayout);
        }
        let payload = if role == Role::Producer {
            Mapping::map(&fd, len - control_len, control_len, true)?
        } else {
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
            fd,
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
    /// Return cumulative generation discards, distinct from overwrite/full counts.
    /// A reopened slot goes through the same redo path as pop or rebind.
    pub fn generation_discards(&mut self, slot: ConsumerSlot) -> Result<u64, RingError> {
        let id = self.check_slot(slot)?;
        let _guard = GenerationGuard::new(&self.fd, libc::F_RDLCK as _)?;
        let h = self.control.header();
        Self::complete_rebind(h, id);
        Ok(h.bindings[id].discarded.load(Ordering::SeqCst))
    }

    /// Explicitly discard pre-generation backlog and bind the leased slot.
    /// Repeating or reopening after this operation does not report the same delta.
    pub fn rebind(&mut self, slot: ConsumerSlot) -> Result<Option<RebindReport>, RingError> {
        let id = self.check_slot(slot)?;
        let _guard = GenerationGuard::new(&self.fd, libc::F_RDLCK as _)?;
        let h = self.control.header();
        Self::complete_rebind(h, id);
        let binding = &h.bindings[id];
        let previous = binding.generation.load(Ordering::SeqCst);
        let current = h.generation.load(Ordering::SeqCst);
        if previous == current {
            return Ok(None);
        }
        let start = h.generation_start[(current & 1) as usize].load(Ordering::SeqCst);
        let tail = h.tails[id].0.load(Ordering::SeqCst);
        let discarded = start.checked_sub(tail).ok_or(RingError::InvalidLayout)?;
        let total_discarded = binding
            .discarded
            .load(Ordering::SeqCst)
            .checked_add(discarded)
            .ok_or(RingError::SequenceExhausted)?;
        binding.pending_tail.store(start, Ordering::SeqCst);
        binding
            .pending_discarded
            .store(total_discarded, Ordering::SeqCst);
        binding.pending_generation.store(current, Ordering::SeqCst);
        Self::complete_rebind(h, id);
        Ok(Some(RebindReport {
            previous,
            current,
            discarded,
            total_discarded,
        }))
    }

    fn check_slot(&self, slot: ConsumerSlot) -> Result<usize, RingError> {
        let id = slot.index();
        if self.role != Role::Consumer(id) {
            return Err(RingError::WrongRole);
        }
        Ok(id)
    }

    fn complete_rebind(h: &Header, id: usize) {
        let binding = &h.bindings[id];
        let pending = binding.pending_generation.load(Ordering::SeqCst);
        if pending != 0 {
            // Absolute values make this idempotent if the prior slot holder
            // exited after applying only a subset of these stores.
            h.tails[id].0.store(
                binding.pending_tail.load(Ordering::SeqCst),
                Ordering::SeqCst,
            );
            binding.discarded.store(
                binding.pending_discarded.load(Ordering::SeqCst),
                Ordering::SeqCst,
            );
            binding.generation.store(pending, Ordering::SeqCst);
            binding.pending_generation.store(0, Ordering::SeqCst);
        }
    }

    pub fn pop_frame_for(
        &mut self,
        slot: ConsumerSlot,
    ) -> Result<Option<(TracedCanonicalFrame, u64)>, RingError> {
        let id = self.check_slot(slot)?;
        let _guard = GenerationGuard::new(&self.fd, libc::F_RDLCK as _)?;
        let h = self.control.header();
        Self::complete_rebind(h, id);
        let previous = h.bindings[id].generation.load(Ordering::SeqCst);
        let current = h.generation.load(Ordering::SeqCst);
        if previous != current {
            return Err(RingError::RebindRequired { previous, current });
        }
        let next = consume(h, self.payload.slots(self.cap), id)?;
        Ok(next.map(|(frame, _)| {
            let total = h.drops[id].0.load(Ordering::Relaxed);
            let skipped = if h.mode == 1 {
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
        // SAFETY: n stays NUL-terminated and live while the init and role locks are held.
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
    fn historical_layout_markers_are_rejected_without_resizing() {
        // Reconstruct the old header prefix and slot offsets. This fixture
        // does not depend on a prior binary or preserve a historical capture.
        let legacy_header_bytes = std::mem::offset_of!(Header, generation);
        let page = control_len().unwrap();
        let cap = (page / size_of::<AtomicFrame>()).next_power_of_two();
        for (version, magic, payload_offset) in [
            (3, 0x564c_5853_504d_5233, legacy_header_bytes),
            (4, 0x564c_5853_504d_5234, page),
        ] {
            let name = format!("/velox-rev{version}-{}", std::process::id());
            let cname = name_c(&name).unwrap();
            let fd = open(&cname, true, true).unwrap();
            let old_len = payload_offset + cap * size_of::<AtomicFrame>();
            assert_eq!(
                // SAFETY: The fixture owns a fresh writable fd with no mappings yet.
                unsafe { libc::ftruncate(fd.as_raw_fd(), old_len as libc::off_t) },
                0
            );
            let mapping = Mapping::map(&fd, old_len, 0, true).unwrap();
            let mut marker = Header::new(cap, old_len, true);
            marker.magic = magic;
            // SAFETY: The stack marker and fresh mapping are disjoint. The prefix
            // ends before the slots. Both historical offsets align AtomicFrame,
            // and old_len reserves space for every slot.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    std::ptr::from_ref(&marker).cast::<u8>(),
                    mapping.ptr.as_ptr(),
                    legacy_header_bytes,
                );
                let slots = mapping
                    .ptr
                    .as_ptr()
                    .add(payload_offset)
                    .cast::<AtomicFrame>();
                for i in 0..cap {
                    slots.add(i).write(AtomicFrame::new());
                }
            }
            drop(mapping);
            assert!(matches!(
                PosixSpmrMapping::open_producer(&name),
                Err(RingError::InvalidLayout)
            ));
            assert!(matches!(
                PosixSpmrMapping::open_consumer(&name, ConsumerSlot::SignalSentinel),
                Err(RingError::InvalidLayout)
            ));
            assert_eq!(checked_stat(&fd).unwrap().st_size as usize, old_len);
            drop(fd);
            PosixSpmrMapping::unlink_after_shutdown(&name).unwrap();
        }
    }

    #[test]
    fn interrupted_rebind_redoes_absolute_slot_values_once() {
        let name = format!("/velox-redo-{}", std::process::id());
        let slot = ConsumerSlot::SignalSentinel;
        let mut producer = PosixSpmrMapping::create(&name, 2).unwrap();
        producer
            .push_frame(TracedCanonicalFrame::new_root(1, 1, 1, 1, 1.0, 0, true).unwrap())
            .unwrap();
        drop(producer);
        let producer = PosixSpmrMapping::open_producer_new_generation(&name).unwrap();
        let consumer = PosixSpmrMapping::open_consumer(&name, slot).unwrap();
        let h = consumer.control.header();
        let b = &h.bindings[slot.index()];
        b.pending_tail.store(1, Ordering::SeqCst);
        b.pending_discarded.store(1, Ordering::SeqCst);
        b.pending_generation.store(1, Ordering::SeqCst);
        // Model interruption after a partial redo: cursor written, counter not yet written.
        h.tails[slot.index()].0.store(1, Ordering::SeqCst);
        drop(consumer);
        let mut consumer = PosixSpmrMapping::open_consumer(&name, slot).unwrap();
        assert_eq!(consumer.rebind(slot).unwrap(), None);
        assert_eq!(consumer.generation_discards(slot).unwrap(), 1);
        assert!(consumer.pop_frame_for(slot).unwrap().is_none());
        drop(consumer);
        drop(producer);
        PosixSpmrMapping::unlink_after_shutdown(&name).unwrap();
    }

    #[test]
    fn overlapping_consumer_prevents_generation_commit_then_allows_retry() {
        let name = format!("/velox-gen-contention-{}", std::process::id());
        let slot = ConsumerSlot::SignalSentinel;
        drop(PosixSpmrMapping::create(&name, 1).unwrap());
        let mut consumer = PosixSpmrMapping::open_consumer(&name, slot).unwrap();
        {
            let _in_flight = GenerationGuard::new(&consumer.fd, libc::F_RDLCK as _).unwrap();
            assert!(matches!(
                PosixSpmrMapping::open_producer_new_generation(&name),
                Err(RingError::Busy)
            ));
            assert_eq!(consumer.generation(), 0);
        }
        let producer = PosixSpmrMapping::open_producer_new_generation(&name).unwrap();
        assert_eq!(producer.generation(), 1);
        assert!(matches!(
            consumer.pop_frame_for(slot),
            Err(RingError::RebindRequired {
                previous: 0,
                current: 1
            })
        ));
        assert_eq!(consumer.rebind(slot).unwrap().unwrap().discarded, 0);
        drop(consumer);
        drop(producer);
        PosixSpmrMapping::unlink_after_shutdown(&name).unwrap();
    }
}
