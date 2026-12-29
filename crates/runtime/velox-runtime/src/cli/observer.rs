use super::report_service_state;
use crate::lifecycle::{service_state, DependencyHealth, RecoveryBudget, RecoveryDecision};
use crate::{io_error, Catalog};
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    time::{Duration, Instant},
};
use velox_os_adapters::VehicleOsAdapter;
use velox_shm_ipc::sealed::ObserverInput;
use velox_shm_ipc::{ConsumerSlot, RingError};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};
use velox_wasm_host::PooledWasmHost;

mod metrics;
mod sentinel;

const RING: DependencyHealth = DependencyHealth {
    required: true,
    available: true,
};

pub(super) struct Observer {
    pub(super) slot: ConsumerSlot,
    pub(super) catalog: Catalog,
    pub(super) count: usize,
    pub(super) idle: Duration,
    pub(super) queue: PersistentTelemetryQueue,
    pub(super) host: Option<PooledWasmHost>,
}

impl Observer {
    pub(super) fn run(mut self, name: &str, role: &str) -> io::Result<()> {
        let mut ring = attach_observer(name, self.slot, role)?;
        report_service_state(role, service_state(false, false, &[RING]));
        let mut metrics = metrics::Metrics::new();
        let mut processed = 0;
        let mut lost_total = 0u64;
        let mut last = Instant::now();
        let mut output = io::stdout().lock();
        while processed < self.count {
            let (frame, lost) = match ring.pop_frame_for(self.slot) {
                Ok(Some(pair)) => pair,
                Ok(None) | Err(RingError::Busy) => {
                    if last.elapsed() >= self.idle {
                        return Err(io_error("idle timeout before requested frame count"));
                    }
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(e) => return Err(io_error(e)),
            };
            processed += 1;
            last = Instant::now();
            lost_total = lost_total.saturating_add(lost);
            let now = VehicleOsAdapter::read_boottime_ns().map_err(io_error)?;
            let record = match self.slot {
                ConsumerSlot::MetricsExporter => {
                    let (record, quality) =
                        self.catalog.local_record_with_quality(&frame, now, lost)?;
                    metrics.record(&mut self.queue, &frame, now, lost, record, quality)?;
                    continue;
                }
                ConsumerSlot::SignalSentinel => {
                    let host = self
                        .host
                        .as_mut()
                        .ok_or_else(|| io_error("missing sentinel host"))?;
                    sentinel::record(&self.catalog, host, &mut self.queue, &frame, now, lost)?
                }
                ConsumerSlot::SpoolWriter | ConsumerSlot::LocalDiagCli => {
                    self.catalog.local_record(&frame, now, lost)?
                }
                ConsumerSlot::VssAdapter => unreachable!("VSS uses a separate executable"),
            };
            if self.slot == ConsumerSlot::SpoolWriter {
                self.queue
                    .append_record(SpoolClass::MediumWindow, &record, Some(true))?;
            }
            write_line(&mut output, &record)?;
        }
        if self.slot == ConsumerSlot::MetricsExporter {
            let report = metrics.summary(processed, lost_total);
            self.queue
                .append_record(SpoolClass::AuditLong, &report, Some(true))?;
            write_line(&mut output, &report)?;
        }
        Ok(())
    }
}

fn write_line(output: &mut impl Write, record: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *output, record)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn attach_observer(name: &str, slot: ConsumerSlot, role: &str) -> io::Result<ObserverInput> {
    let started = Instant::now();
    let seed = role
        .bytes()
        .fold(u64::from(std::process::id()), |seed, byte| {
            seed.wrapping_mul(31).wrapping_add(u64::from(byte))
        });
    let mut budget = RecoveryBudget::startup(seed);
    loop {
        match ObserverInput::open(name, slot) {
            Ok(mapping) => return Ok(mapping),
            // Only wait for a producer that has not created its object yet.
            // Invalid layouts, permission errors and duplicate leases fail immediately.
            Err(RingError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(e)),
        }
        let mut decision = budget.failed(started.elapsed());
        loop {
            match decision {
                RecoveryDecision::WaitUntil(due) => {
                    std::thread::sleep(due.saturating_sub(started.elapsed()));
                    decision = budget.poll(started.elapsed());
                }
                RecoveryDecision::Attempt => break,
                RecoveryDecision::Exhausted => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "required shared-memory dependency unavailable after three retries",
                    ));
                }
                RecoveryDecision::ClockRegression => {
                    return Err(io_error("observer monotonic clock regressed"));
                }
            }
        }
    }
}
