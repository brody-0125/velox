//! Test-only wire vocabulary and deterministic virtual clock.
use super::{
    session::{Session, Sessions, Transition},
    stream::Stream,
    wire::SourceSample,
    Binding, BoundSource, Fault, Measurement, RawResult, Sample,
};
use crate::{
    io_error,
    subscription::{Position, SubscriptionPolicy},
    Catalog, MAX_REPLAY,
};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use std::{collections::BTreeMap, io};
use velox_os_adapters::clock::{BootStamp, CaptureTime, ClockPolicy, ClockTracker, FrameTime};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    contract: String,
    profile: String,
    registry_version: String,
    recovery_samples: u32,
    sessions: Vec<Session>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Capture {
    Measured {
        epoch: String,
        ns: u64,
        uncertainty_ns: u64,
    },
    Bounded {
        max_delay_ns: u64,
    },
    Unknown {},
}

// An explicit null means unknown. An omitted field is a contract error.
fn uncertainty<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Option::deserialize(d)
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Event {
    Tick {
        contract: String,
        event_index: u64,
        gateway_epoch: String,
        now_ns: u64,
        #[serde(deserialize_with = "uncertainty")]
        now_uncertainty_ns: Option<u64>,
    },
    Deliver {
        contract: String,
        event_index: u64,
        gateway_epoch: String,
        now_ns: u64,
        #[serde(deserialize_with = "uncertainty")]
        now_uncertainty_ns: Option<u64>,
        clock_basis: String,
        ingest_ns: u64,
        capture: Capture,
        session: Session,
        sample: Box<SourceSample>,
    },
}

fn stamp(epoch: &str, ns: u64) -> io::Result<BootStamp> {
    // The simulation admits exactly two virtual domains. No UTC is inferred.
    let domain = match epoch {
        "sim-a" => 1,
        "sim-b" => 2,
        _ => return Err(io_error("unknown virtual clock")),
    };
    let policy = ClockPolicy {
        max_sample_age_ns: 0,
        max_holdover_age_ns: 0,
        max_uncertainty_ns: 0,
        holdover_drift_ppb: 0,
        history_capacity: 0,
    };
    Ok(ClockTracker::new([domain; 16], policy)
        .map_err(io_error)?
        .stamp(ns))
}

struct Receiver {
    sessions: Sessions,
    channels: BTreeMap<(u64, &'static str), Stream>,
    previous: u64,
    bindings: BTreeMap<String, BoundSource>,
}

impl Receiver {
    fn new(yaml: &str, m: Manifest) -> io::Result<Self> {
        if m.contract != "measurement-replay/1" || m.registry_version != "1.1" {
            return Err(io_error("unsupported replay or registry"));
        }
        let sessions = Sessions::new(m.sessions)?;
        let mut channels = BTreeMap::new();
        let registry = crate::catalog::ValidatedRegistry::parse(yaml).map_err(io_error)?;
        let catalog = Catalog::from_registry(&registry)?;
        if catalog.registry_version != m.registry_version {
            return Err(io_error("registry version mismatch"));
        }
        let mut bindings = BTreeMap::new();
        let wheels = [
            ("front_left", 105),
            ("front_right", 106),
            ("rear_left", 107),
            ("rear_right", 108),
        ]
        .map(|(channel, signal_id)| Binding {
            channel,
            signal_id,
            unit: "m/s",
            scale: -3,
        });
        for entry in sessions.entries() {
            let source = entry.source_id;
            let mut add = |channel, signal_id, min, max, ttl_ns| -> io::Result<()> {
                let policy = SubscriptionPolicy {
                    source,
                    signal_id,
                    min,
                    max,
                    ttl_ns,
                    unit: "m/s".into(),
                    recovery_samples: m.recovery_samples,
                    max_rate: None,
                };
                channels.insert((source, channel), Stream::new(policy)?);
                Ok(())
            };
            if m.profile == "wheel-reference" {
                let binding = BoundSource::from_registry(
                    &registry,
                    &m.registry_version,
                    "eit-source/1",
                    source,
                    entry.generation,
                    &wheels,
                )
                .map_err(io_error)?;
                bindings.insert(entry.session_id.clone(), binding);
                for wheel in wheels {
                    let (min, max, ttl) = catalog.measurement_limits(wheel.signal_id)?;
                    add(wheel.channel, wheel.signal_id, min, max, ttl)?;
                }
            } else if m.profile == "native-gnss-fixture" {
                // Local subscription only. Zero is never a canonical registry ID.
                add("GroundSpeed", 0, 0.0, 100.0, 100_000_000)?;
            } else {
                return Err(io_error("unknown binding profile"));
            }
        }
        Ok(Self {
            sessions,
            channels,
            previous: 0,
            bindings,
        })
    }

    fn step(&mut self, event: Event) -> io::Result<Value> {
        let (contract, index, epoch, ns, uncertainty) = match &event {
            Event::Tick {
                contract,
                event_index,
                gateway_epoch,
                now_ns,
                now_uncertainty_ns,
            }
            | Event::Deliver {
                contract,
                event_index,
                gateway_epoch,
                now_ns,
                now_uncertainty_ns,
                ..
            } => (
                contract,
                *event_index,
                gateway_epoch,
                *now_ns,
                *now_uncertainty_ns,
            ),
        };
        if contract != "eit-event/1" || index <= self.previous {
            return Err(io_error("invalid event version or order"));
        }
        self.previous = index;
        let now = stamp(epoch, ns)?;
        let mut result = json!({
            "event_index":index, "now_ns":ns, "gateway_epoch":epoch,
            "input":null, "time_trusted":false, "views":{}
        });
        if let Event::Deliver {
            clock_basis,
            ingest_ns,
            capture,
            session,
            sample,
            ..
        } = event
        {
            if clock_basis != "simulation" {
                return Err(io_error("expected simulation clock"));
            }
            let source = session.source_id;
            let channel = self
                .channels
                .keys()
                .find(|(id, name)| *id == source && *name == sample.channel)
                .copied()
                .ok_or_else(|| io_error("unbound source or channel"))?;
            let position = Position {
                generation: session.generation,
                sequence: sample.sequence,
            };
            let capture = match capture {
                Capture::Measured {
                    epoch,
                    ns,
                    uncertainty_ns,
                } => CaptureTime::Measured {
                    at: stamp(&epoch, ns)?,
                    uncertainty_ns,
                },
                Capture::Bounded { max_delay_ns } => {
                    CaptureTime::BoundedGatewayDelay { max_delay_ns }
                }
                Capture::Unknown {} => CaptureTime::Unknown,
            };
            let ingest = BootStamp {
                epoch: now.epoch,
                ns: ingest_ns,
            };
            let raw = sample.raw()?;
            let scale = if self.bindings.is_empty() { -6 } else { -3 };
            if matches!(&raw, RawResult::Reading { scale: actual, .. } if *actual != scale) {
                return Err(io_error("channel representation mismatch"));
            }
            let input = if let Some(binding) = self.bindings.get(&session.session_id) {
                let captured = binding
                    .capture(&sample.channel, sample.sequence, &sample.unit, raw, capture)
                    .map_err(io_error)?;
                binding.receive(captured, ingest).map_err(io_error)?
            } else {
                if !self.bindings.is_empty() || sample.channel != "GroundSpeed" {
                    return Err(io_error("unbound session"));
                }
                Measurement {
                    source_id: source,
                    channel: "GroundSpeed",
                    signal_id: 0,
                    unit: "m/s",
                    position,
                    time: FrameTime { capture, ingest },
                    sample: if sample.unit == "m/s" {
                        super::convert(raw, -6)
                    } else {
                        Sample::Invalid(Fault::Unit)
                    },
                }
            };
            result["session"] = json!(session);
            result["channel"] = json!(sample.channel);
            result["sequence"] = json!(sample.sequence);
            result["ingest_ns"] = json!(ingest_ns);
            let transition = self.sessions.route(&session)?;
            if transition == Transition::Restart {
                for ((id, _), stream) in &mut self.channels {
                    if *id == source {
                        stream.restart();
                    }
                }
            }
            result["input"] = if transition == Transition::Old {
                json!({"status":"ignored","reason":"old_generation"})
            } else {
                self.channels
                    .get_mut(&channel)
                    .unwrap()
                    .accept(input, now, uncertainty)
            };
        }
        for ((source, channel), stream) in &mut self.channels {
            result["views"][format!("{source}/{channel}")] = stream.view(now, uncertainty);
        }
        Ok(result)
    }
}

/// Evaluate one bounded, finite P0 schedule in isolation. No partial results
/// escape on parse or validation failure. Only the caller writes the output.
pub fn measurement_replay(yaml: &str, bytes: &[u8]) -> io::Result<Vec<u8>> {
    if bytes.len() > MAX_REPLAY {
        return Err(io_error("measurement input too large"));
    }
    let mut lines = bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty());
    let header = lines
        .next()
        .ok_or_else(|| io_error("no measurement manifest"))?;
    if header.len() > 16384 {
        return Err(io_error("manifest too large"));
    }
    let mut receiver = Receiver::new(yaml, serde_json::from_slice(header)?)?;
    let mut output = Vec::new();
    for (i, line) in lines.enumerate() {
        if i >= 4096 || line.len() > 4096 {
            return Err(io_error("measurement event limit"));
        }
        let row = receiver.step(serde_json::from_slice(line)?)?;
        serde_json::to_writer(&mut output, &row)?;
        output.push(b'\n');
        if output.len() > MAX_REPLAY {
            return Err(io_error("measurement output too large"));
        }
    }
    if output.is_empty() {
        return Err(io_error("no measurement events"));
    }
    Ok(output)
}
