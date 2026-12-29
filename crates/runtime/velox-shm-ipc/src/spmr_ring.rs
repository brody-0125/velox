use crate::{FrameError, TracedCanonicalFrame};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
pub const MAX_CONSUMERS: usize = 8;
/// Revision 5 adds generation and rebind state to the POSIX control page.
pub const SHM_MAGIC_SPMR: u64 = 0x564c_5853_504d_5235;
pub const MAX_CAPACITY: usize = 1 << 18;
#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumerSlot {
    SignalSentinel = 0,
    MetricsExporter = 1,
    SpoolWriter = 2,
    VssAdapter = 3,
    LocalDiagCli = 4,
}
impl ConsumerSlot {
    pub fn index(self) -> usize {
        self as usize
    }
}
#[derive(Debug)]
pub enum RingError {
    Capacity,
    Full,
    Busy,
    LeaseHeld,
    WrongRole,
    SequenceExhausted,
    RebindRequired { previous: u64, current: u64 },
    CorruptFrame(FrameError),
    InvalidLayout,
    Io(std::io::Error),
}
impl From<std::io::Error> for RingError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<FrameError> for RingError {
    fn from(e: FrameError) -> Self {
        Self::CorruptFrame(e)
    }
}
#[repr(C, align(64))]
pub(crate) struct Padded(pub(crate) AtomicU64);
impl Padded {
    fn new() -> Self {
        Self(AtomicU64::new(0))
    }
}
#[repr(C, align(64))]
pub(crate) struct Header {
    pub(crate) magic: u64,
    pub(crate) capacity: u64,
    pub(crate) layout_bytes: u64,
    pub(crate) mode: u64,
    pub(crate) head: Padded,
    pub(crate) tails: [Padded; MAX_CONSUMERS],
    pub(crate) drops: [Padded; MAX_CONSUMERS],
    pub(crate) generation: AtomicU64,
    pub(crate) generation_start: [AtomicU64; 2],
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) bindings: [Binding; MAX_CONSUMERS],
}
// A single consumer lease owns this record. pending_generation publishes a
// redo record before any durable cursor field is changed.
#[repr(C)]
pub(crate) struct Binding {
    pub(crate) generation: AtomicU64,
    pub(crate) discarded: AtomicU64,
    pub(crate) pending_generation: AtomicU64,
    pub(crate) pending_tail: AtomicU64,
    pub(crate) pending_discarded: AtomicU64,
}
impl Header {
    pub(crate) fn new(cap: usize, layout_bytes: usize, overwrite: bool) -> Self {
        Self {
            magic: SHM_MAGIC_SPMR,
            capacity: cap as u64,
            layout_bytes: layout_bytes as u64,
            mode: u64::from(overwrite),
            head: Padded::new(),
            tails: std::array::from_fn(|_| Padded::new()),
            drops: std::array::from_fn(|_| Padded::new()),
            generation: AtomicU64::new(0),
            generation_start: [const { AtomicU64::new(0) }; 2],
            bindings: std::array::from_fn(|_| Binding {
                generation: AtomicU64::new(0),
                discarded: AtomicU64::new(0),
                pending_generation: AtomicU64::new(0),
                pending_tail: AtomicU64::new(0),
                pending_discarded: AtomicU64::new(0),
            }),
        }
    }
}
#[repr(C, align(64))]
pub(crate) struct AtomicFrame {
    version: AtomicU64,
    words: [AtomicU64; 8],
}
impl AtomicFrame {
    pub(crate) fn new() -> Self {
        Self {
            version: AtomicU64::new(0),
            words: std::array::from_fn(|_| AtomicU64::new(0)),
        }
    }
    fn write(&self, ticket: u64, frame: TracedCanonicalFrame) {
        // All fields are atomics. The odd/even version rejects a torn or overwritten snapshot.
        let even = ticket * 2;
        self.version.store(even - 1, Ordering::SeqCst);
        for (slot, word) in self.words.iter().zip(frame.to_words()) {
            slot.store(word, Ordering::SeqCst);
        }
        self.version.store(even, Ordering::SeqCst);
    }
    fn read(&self, ticket: u64) -> Result<TracedCanonicalFrame, RingError> {
        let expected = ticket * 2;
        if self.version.load(Ordering::SeqCst) != expected {
            return Err(RingError::Busy);
        }
        let words = std::array::from_fn(|i| self.words[i].load(Ordering::SeqCst));
        if self.version.load(Ordering::SeqCst) != expected {
            return Err(RingError::Busy);
        }
        Ok(TracedCanonicalFrame::from_words(words)?)
    }
}
pub(crate) fn valid_capacity(cap: usize) -> bool {
    cap.is_power_of_two() && cap <= MAX_CAPACITY
}
pub(crate) fn publish(
    header: &Header,
    slots: &[AtomicFrame],
    frame: TracedCanonicalFrame,
) -> Result<(), RingError> {
    frame.validate()?;
    let head = header.head.0.load(Ordering::SeqCst);
    if head >= u64::MAX / 2 {
        return Err(RingError::SequenceExhausted);
    }
    if header.mode == 0
        && head.saturating_sub(header.tails[0].0.load(Ordering::SeqCst)) >= header.capacity
    {
        header.drops[0].0.fetch_add(1, Ordering::Relaxed);
        return Err(RingError::Full);
    }
    slots[(head as usize) & (slots.len() - 1)].write(head + 1, frame);
    header.head.0.store(head + 1, Ordering::SeqCst);
    Ok(())
}
pub(crate) fn consume(
    header: &Header,
    slots: &[AtomicFrame],
    id: usize,
) -> Result<Option<(TracedCanonicalFrame, u64)>, RingError> {
    if header.mode == 0 && id != 0 {
        return Err(RingError::WrongRole);
    }
    let mut dropped = 0;
    // Retry a bounded number of times under active overwrite; never expose mixed payload.
    for _ in 0..4 {
        let head = header.head.0.load(Ordering::SeqCst);
        let mut tail = header.tails[id].0.load(Ordering::SeqCst);
        if tail == head {
            return Ok(None);
        }
        if tail > head {
            return Err(RingError::InvalidLayout);
        }
        let lag = head - tail;
        if lag > header.capacity {
            let skip = lag - header.capacity;
            dropped += skip;
            tail = head - header.capacity;
            header.tails[id].0.store(tail, Ordering::SeqCst);
            header.drops[id].0.fetch_add(skip, Ordering::Relaxed);
        }
        match slots[(tail as usize) & (slots.len() - 1)].read(tail + 1) {
            Ok(frame) => {
                header.tails[id].0.store(tail + 1, Ordering::SeqCst);
                return Ok(Some((frame, dropped)));
            }
            Err(RingError::Busy) => continue,
            Err(e) => return Err(e),
        }
    }
    Err(RingError::Busy)
}
pub struct SpmrRing {
    header: Header,
    slots: Vec<AtomicFrame>,
    producer: AtomicBool,
    consumers: [AtomicBool; MAX_CONSUMERS],
}
pub struct Producer<'a> {
    ring: &'a SpmrRing,
}
pub struct Consumer<'a> {
    ring: &'a SpmrRing,
    id: usize,
    reported_drops: u64,
}
impl SpmrRing {
    pub fn new(capacity: usize) -> Result<Self, RingError> {
        Self::with_mode(capacity, true)
    }
    pub fn spsc(capacity: usize) -> Result<Self, RingError> {
        Self::with_mode(capacity, false)
    }
    fn with_mode(cap: usize, overwrite: bool) -> Result<Self, RingError> {
        if !valid_capacity(cap) {
            return Err(RingError::Capacity);
        }
        Ok(Self {
            header: Header::new(cap, 0, overwrite),
            slots: (0..cap).map(|_| AtomicFrame::new()).collect(),
            producer: AtomicBool::new(false),
            consumers: std::array::from_fn(|_| AtomicBool::new(false)),
        })
    }
    pub fn producer(&self) -> Result<Producer<'_>, RingError> {
        self.producer
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .map_err(|_| RingError::LeaseHeld)?;
        Ok(Producer { ring: self })
    }
    pub fn consumer(&self, slot: ConsumerSlot) -> Result<Consumer<'_>, RingError> {
        let id = slot.index();
        if self.header.mode == 0 && id != 0 {
            return Err(RingError::WrongRole);
        }
        self.consumers[id]
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .map_err(|_| RingError::LeaseHeld)?;
        Ok(Consumer {
            ring: self,
            id,
            reported_drops: self.header.drops[id].0.load(Ordering::Relaxed),
        })
    }
}
impl Producer<'_> {
    pub fn push_frame(&mut self, f: TracedCanonicalFrame) -> Result<(), RingError> {
        publish(&self.ring.header, &self.ring.slots, f)
    }
}
impl Drop for Producer<'_> {
    fn drop(&mut self) {
        self.ring.producer.store(false, Ordering::Release)
    }
}
impl Consumer<'_> {
    pub fn pop_frame(&mut self) -> Result<Option<(TracedCanonicalFrame, u64)>, RingError> {
        let next = consume(&self.ring.header, &self.ring.slots, self.id)?;
        Ok(next.map(|(frame, _)| {
            let total = self.overrun_count();
            let skipped = if self.ring.header.mode == 1 {
                total.saturating_sub(self.reported_drops)
            } else {
                0
            };
            self.reported_drops = total;
            (frame, skipped)
        }))
    }
    pub fn overrun_count(&self) -> u64 {
        self.ring.header.drops[self.id].0.load(Ordering::Relaxed)
    }
}
impl Drop for Consumer<'_> {
    fn drop(&mut self) {
        self.ring.consumers[self.id].store(false, Ordering::Release)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn frame(n: u64) -> TracedCanonicalFrame {
        TracedCanonicalFrame::new_root(1, n, n, 2, n as f64, 0, true).unwrap()
    }
    #[test]
    fn independent_consumers_and_overrun() {
        let r = SpmrRing::new(2).unwrap();
        let mut p = r.producer().unwrap();
        let mut a = r.consumer(ConsumerSlot::SignalSentinel).unwrap();
        let mut b = r.consumer(ConsumerSlot::MetricsExporter).unwrap();
        assert!(r.consumer(ConsumerSlot::MetricsExporter).is_err());
        p.push_frame(frame(0)).unwrap();
        assert_eq!(a.pop_frame().unwrap().unwrap().0.frame_seq, 0);
        p.push_frame(frame(1)).unwrap();
        p.push_frame(frame(2)).unwrap();
        let (x, d) = b.pop_frame().unwrap().unwrap();
        assert_eq!((x.frame_seq, d), (1, 1));
        assert_eq!(a.pop_frame().unwrap().unwrap().0.frame_seq, 1);
        assert_eq!(a.overrun_count(), 0);
        assert_eq!(b.overrun_count(), 1);
    }
    #[test]
    fn retained_drop_delta_survives_a_previous_busy_return() {
        let r = SpmrRing::new(2).unwrap();
        let mut p = r.producer().unwrap();
        let mut c = r.consumer(ConsumerSlot::SignalSentinel).unwrap();
        // Model the state after consume advanced a cursor and counted loss, then
        // exhausted its bounded version retries. The next delivered frame reports it.
        r.header.drops[0].0.fetch_add(3, Ordering::Relaxed);
        p.push_frame(frame(1)).unwrap();
        let (_, lost) = c.pop_frame().unwrap().unwrap();
        assert_eq!(lost, 3);
        p.push_frame(frame(2)).unwrap();
        assert_eq!(c.pop_frame().unwrap().unwrap().1, 0);
    }
    #[test]
    fn spsc_drops_newest() {
        let r = SpmrRing::spsc(1).unwrap();
        let mut p = r.producer().unwrap();
        let mut c = r.consumer(ConsumerSlot::SignalSentinel).unwrap();
        p.push_frame(frame(1)).unwrap();
        assert!(matches!(p.push_frame(frame(2)), Err(RingError::Full)));
        assert_eq!(c.pop_frame().unwrap().unwrap().0.frame_seq, 1);
    }
    #[test]
    fn concurrent_overwrite_never_torn() {
        let r = SpmrRing::new(8).unwrap();
        let mut p = r.producer().unwrap();
        let mut c = r.consumer(ConsumerSlot::SignalSentinel).unwrap();
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            let w = s.spawn(|| {
                for n in 0..10000 {
                    p.push_frame(frame(n)).unwrap();
                }
                done.store(true, Ordering::Release);
            });
            let reader = s.spawn(|| {
                let mut previous = None;
                loop {
                    match c.pop_frame() {
                        Ok(Some((f, _))) => {
                            assert_eq!(f.frame_seq, f.ingest_boot_ns);
                            assert_eq!(f.value, f.frame_seq as f64);
                            assert!(previous.is_none_or(|n| n < f.frame_seq));
                            previous = Some(f.frame_seq);
                        }
                        Ok(None) if done.load(Ordering::Acquire) => break,
                        Ok(None) | Err(RingError::Busy) => std::thread::yield_now(),
                        Err(e) => panic!("{e:?}"),
                    }
                }
                assert!(previous.is_some());
            });
            w.join().unwrap();
            reader.join().unwrap();
        });
    }
}
