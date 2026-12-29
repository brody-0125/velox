//! Single-owner, bounded execution of HTTP journal I/O.
use super::{
    ClockEvidence, ExportOutcome, PersistentTelemetryQueue, ResilientOtlpHttpSink, SinkError,
    SinkReceipt,
};
use std::{
    io,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
        Arc,
    },
    thread,
    time::Instant,
};
use tokio::sync::{mpsc, oneshot};

type Command = Box<dyn FnOnce(&mut PersistentTelemetryQueue) + Send>;

/// Commands include staging, acknowledgements, expiry and local appends.
/// Totals cover the lifetime of one writer. Concurrent reads are approximate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct WriterMetrics {
    pub capacity: usize,
    /// Includes reserved slots, excludes the active command and blocked callers.
    pub depth: usize,
    pub high_water: usize,
    pub full_total: u64,
    pub submitted: u64,
    pub completed: u64,
    pub io_errors: u64,
    pub abandoned_replies: u64,
    pub closed_errors: u64,
    /// Time waiting for capacity before admission.
    pub admission_ns: u64,
    /// Time from admission until execution.
    pub queue_ns: u64,
    pub max_queue_ns: u64,
    pub service_ns: u64,
}
#[derive(Default)]
struct Counters {
    high_water: AtomicUsize,
    full: AtomicU64,
    submitted: AtomicU64,
    completed: AtomicU64,
    io_errors: AtomicU64,
    abandoned: AtomicU64,
    closed: AtomicU64,
    admission: AtomicU64,
    queue: AtomicU64,
    max_queue: AtomicU64,
    service: AtomicU64,
}
fn elapsed(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// Share with Arc for concurrent sends. Stop producers and await shutdown to
/// recover the queue. Dropping the owner closes admission without waiting.
pub struct SpoolWriter {
    tx: mpsc::Sender<Command>,
    thread: thread::JoinHandle<PersistentTelemetryQueue>,
    stats: Arc<Counters>,
}
impl SpoolWriter {
    pub const DEFAULT_CAPACITY: usize = 4;

    /// Capacity limits commands, not bytes held by tasks awaiting admission.
    pub fn start(mut queue: PersistentTelemetryQueue, capacity: usize) -> io::Result<Self> {
        if !(1..=tokio::sync::Semaphore::MAX_PERMITS).contains(&capacity) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid spool channel capacity",
            ));
        }
        let (tx, mut rx) = mpsc::channel::<Command>(capacity);
        let thread = thread::Builder::new()
            .name("velox-spool".into())
            .spawn(move || {
                while let Some(op) = rx.blocking_recv() {
                    op(&mut queue);
                }
                queue
            })?;
        Ok(Self {
            tx,
            thread,
            stats: Arc::default(),
        })
    }
    pub fn metrics(&self) -> WriterMetrics {
        let s = &self.stats;
        WriterMetrics {
            capacity: self.tx.max_capacity(),
            depth: self.tx.max_capacity() - self.tx.capacity(),
            high_water: s.high_water.load(Relaxed),
            full_total: s.full.load(Relaxed),
            submitted: s.submitted.load(Relaxed),
            completed: s.completed.load(Relaxed),
            io_errors: s.io_errors.load(Relaxed),
            abandoned_replies: s.abandoned.load(Relaxed),
            closed_errors: s.closed.load(Relaxed),
            admission_ns: s.admission.load(Relaxed),
            queue_ns: s.queue.load(Relaxed),
            max_queue_ns: s.max_queue.load(Relaxed),
            service_ns: s.service.load(Relaxed),
        }
    }
    fn stopped(&self) -> io::Error {
        self.stats.closed.fetch_add(1, Relaxed);
        io::Error::new(io::ErrorKind::BrokenPipe, "spool writer stopped")
    }

    /// An admitted operation runs even if the calling future is dropped.
    /// Only the operation result can authorize the next HTTP transition.
    async fn apply<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut PersistentTelemetryQueue) -> io::Result<R> + Send + 'static,
    ) -> io::Result<R> {
        let start = Instant::now();
        let s = self.stats.clone();
        let permit = match self.tx.try_reserve() {
            Ok(p) => p,
            Err(mpsc::error::TrySendError::Full(_)) => {
                s.full.fetch_add(1, Relaxed);
                self.tx.reserve().await.map_err(|_| self.stopped())?
            }
            Err(mpsc::error::TrySendError::Closed(_)) => return Err(self.stopped()),
        };
        s.admission.fetch_add(elapsed(start), Relaxed);
        s.high_water
            .fetch_max(self.tx.max_capacity() - self.tx.capacity(), Relaxed);
        let (reply, rx) = oneshot::channel();
        s.submitted.fetch_add(1, Relaxed);
        let enqueued = Instant::now();
        permit.send(Box::new(move |queue| {
            let wait = elapsed(enqueued);
            s.queue.fetch_add(wait, Relaxed);
            s.max_queue.fetch_max(wait, Relaxed);
            let servicing = Instant::now();
            let result = work(queue);
            s.service.fetch_add(elapsed(servicing), Relaxed);
            if result.is_err() {
                s.io_errors.fetch_add(1, Relaxed);
            }
            s.completed.fetch_add(1, Relaxed);
            if reply.send(result).is_err() {
                s.abandoned.fetch_add(1, Relaxed);
            }
        }));
        rx.await.map_err(|_| self.stopped())?
    }

    /// Close admission, drain admitted operations and join off the executor.
    pub async fn shutdown(self) -> io::Result<PersistentTelemetryQueue> {
        drop(self.tx);
        tokio::task::spawn_blocking(move || self.thread.join())
            .await
            .map_err(io::Error::other)?
            .map_err(|_| io::Error::other("spool writer panicked"))
    }
    pub async fn send(
        &self,
        sink: &ResilientOtlpHttpSink,
        outcome: ExportOutcome,
    ) -> Result<SinkReceipt, SinkError> {
        self.send_with_time(sink, outcome, None).await
    }
    pub async fn send_with_time(
        &self,
        sink: &ResilientOtlpHttpSink,
        outcome: ExportOutcome,
        current: Option<&ClockEvidence>,
    ) -> Result<SinkReceipt, SinkError> {
        sink.send_checked(outcome, Store::Dedicated(self), current, false)
            .await
    }
    pub async fn send_with_time_recheck(
        &self,
        sink: &ResilientOtlpHttpSink,
        outcome: ExportOutcome,
        current: &ClockEvidence,
    ) -> Result<SinkReceipt, SinkError> {
        sink.send_checked(outcome, Store::Dedicated(self), Some(current), true)
            .await
    }
}

pub(super) enum Store<'a> {
    Inline(&'a mut PersistentTelemetryQueue),
    Dedicated(&'a SpoolWriter),
}
impl Store<'_> {
    pub(super) async fn apply<R: Send + 'static>(
        &mut self,
        op: impl FnOnce(&mut PersistentTelemetryQueue) -> io::Result<R> + Send + 'static,
    ) -> io::Result<R> {
        match self {
            Self::Inline(q) => op(q),
            Self::Dedicated(w) => w.apply(op).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::sync::mpsc as gate;
    use std::task::{Context, Poll, Waker};

    fn queue() -> PersistentTelemetryQueue {
        PersistentTelemetryQueue::new("unused-writer-test-primary", "unused-writer-test-fallback")
    }
    #[tokio::test]
    async fn cancellation_on_either_side_of_admission_and_shutdown() {
        assert!(SpoolWriter::start(queue(), 0).is_err());
        let w = SpoolWriter::start(queue(), 1).unwrap();
        let (release, blocked) = gate::channel();
        let (started, active) = oneshot::channel();
        let mut first = Box::pin(w.apply(move |q| {
            started.send(()).unwrap();
            blocked.recv().unwrap();
            q.recovered_records += 1;
            Ok(())
        }));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(first.as_mut().poll(&mut cx).is_pending());
        active.await.unwrap();
        let mut second = Box::pin(w.apply(|q| {
            q.recovered_records += 10;
            Ok(())
        }));
        assert!(matches!(second.as_mut().poll(&mut cx), Poll::Pending));
        let mut third = Box::pin(w.apply(|_| -> io::Result<()> { panic!("unadmitted work ran") }));
        assert!(third.as_mut().poll(&mut cx).is_pending());
        assert_eq!(w.metrics().depth, 1);
        assert_eq!(w.metrics().full_total, 1);
        drop(third);
        drop(second);
        drop(first);
        let stats = w.stats.clone();
        release.send(()).unwrap();
        let q = w.shutdown().await.unwrap();
        assert_eq!(q.recovered_records, 11);
        assert_eq!(stats.abandoned.load(Relaxed), 2);
        assert_eq!(stats.completed.load(Relaxed), 2);
    }
    #[tokio::test]
    async fn worker_loss_never_returns_success() {
        let writer = SpoolWriter::start(queue(), 1).unwrap();
        let failure = writer
            .apply(|_| -> io::Result<()> { panic!("worker failure") })
            .await;
        assert_eq!(failure.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert!(writer.apply(|_| Ok(())).await.is_err());
        assert_eq!(writer.metrics().closed_errors, 2);
        assert!(writer.shutdown().await.is_err());
    }
}
