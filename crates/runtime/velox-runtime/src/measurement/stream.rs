use super::{Accuracy, Fault, Measurement, Sample};
use crate::io_error;
use crate::subscription::{
    Ingest, Latest, Observation, Position, Subscription, SubscriptionPolicy, Unavailable,
};
use serde_json::{json, Value};
use std::io;
use velox_os_adapters::clock::{AgeError, BootStamp};

pub(super) struct Stream {
    sub: Subscription,
    ttl_ns: u64,
    accuracy: Option<Accuracy>,
    withdrawal: Option<&'static str>,
    fault: Option<String>,
    last: Option<Position>,
}

fn reason(why: Unavailable) -> &'static str {
    match why {
        Unavailable::Expired => "expired",
        Unavailable::CaptureAge(AgeError::UnknownCapture) => "unknown_capture",
        Unavailable::CaptureAge(AgeError::EpochMismatch) => "epoch_mismatch",
        Unavailable::CaptureAge(AgeError::FutureTimestamp) => "future_timestamp",
        Unavailable::CaptureAge(AgeError::Overflow) => "overflow",
        Unavailable::UnknownClockUncertainty => "unknown_clock_uncertainty",
        Unavailable::ClockDiscontinuity => "clock_discontinuity",
        Unavailable::InvalidUnit => "invalid_unit",
        Unavailable::InvalidValue => "invalid_value",
        Unavailable::LateCapture => "late_capture",
        Unavailable::RateUnproven => "rate_unproven",
        Unavailable::RateExceeded => "rate_exceeded",
    }
}

impl Stream {
    pub fn new(policy: SubscriptionPolicy) -> io::Result<Self> {
        Ok(Self {
            ttl_ns: policy.ttl_ns,
            sub: Subscription::new(policy).map_err(io_error)?,
            accuracy: None,
            withdrawal: None,
            fault: None,
            last: None,
        })
    }

    pub fn restart(&mut self) {
        self.sub.restart();
        self.accuracy = None;
        self.last = None;
        self.fault = None;
        self.withdrawal = Some("source_restarted");
    }

    fn detail(&self, why: Unavailable) -> &'static str {
        match why {
            Unavailable::InvalidValue => self.withdrawal.unwrap_or("invalid_value"),
            Unavailable::Expired if self.sub.bounds.is_some_and(|b| b.min_ns <= self.ttl_ns) => {
                "ttl_uncertain"
            }
            other => reason(other),
        }
    }

    pub fn accept(
        &mut self,
        input: Measurement,
        now: BootStamp,
        uncertainty: Option<u64>,
    ) -> Value {
        let mut withdrawal = None;
        let mut fault = None;
        let mut accuracy = None;
        let result = match input.sample {
            Sample::Reading { value, accuracy: a } => {
                accuracy = Some(a);
                self.sub.observe(
                    Observation {
                        source: input.source_id,
                        signal_id: input.signal_id,
                        position: input.position,
                        unit: input.unit,
                        value,
                        valid: true,
                        time: input.time,
                    },
                    now,
                    uncertainty,
                )
            }
            sample => {
                withdrawal = Some(match sample {
                    Sample::TemporarilyUnavailable => "temporarily_unavailable",
                    Sample::Disabled => "channel_disabled",
                    Sample::Invalid(Fault::Unit) => "invalid_unit",
                    Sample::Invalid(Fault::Scale) => "invalid_scale",
                    Sample::Invalid(Fault::Source(code)) => {
                        fault = Some(code);
                        "source_invalid"
                    }
                    Sample::Reading { .. } => unreachable!(),
                });
                self.sub
                    .withdraw(input.position, input.unit, now, uncertainty)
            }
        };
        if matches!(result, Ingest::Accepted | Ingest::Rejected(_))
            && result != Ingest::Rejected(Unavailable::ClockDiscontinuity)
        {
            self.last = Some(input.position);
            self.accuracy = accuracy;
            self.withdrawal = withdrawal;
            self.fault = fault;
        }
        match result {
            Ingest::Accepted => json!({"status":"accepted"}),
            Ingest::Rejected(why) => json!({"status":"rejected","reason":self.detail(why)}),
            Ingest::Duplicate => json!({"status":"ignored","reason":"duplicate"}),
            Ingest::OutOfOrder => json!({"status":"ignored","reason":"out_of_order"}),
            Ingest::WrongStream => json!({"status":"ignored","reason":"wrong_stream"}),
        }
    }

    pub fn view(&mut self, now: BootStamp, uncertainty: Option<u64>) -> Value {
        let latest = self.sub.advance(now, uncertainty);
        let accuracy = self.accuracy.map(|a| match a {
            Accuracy::Unknown => json!({"kind":"unknown"}),
            Accuracy::NoMeasurementError => json!({"kind":"no_measurement_error"}),
            Accuracy::Symmetric { bias, deviation } => {
                json!({"kind":"symmetric","bias":bias,"deviation":deviation})
            }
        });
        let mut row = json!({
            "value":null, "accuracy":accuracy,
            "position":self.last.map(|p| [p.generation, p.sequence]),
            "age_bounds_ns":self.sub.bounds.map(|b| [b.min_ns, b.max_ns])
        });
        let (state, quality) = match latest {
            Latest::NoData => ("no_data", None),
            Latest::Fresh { value, .. } => {
                row["value"] = json!(value);
                ("fresh", Some("OK"))
            }
            Latest::Recovering { good, required } => {
                row["recovery"] = json!([good, required]);
                ("recovering", Some("INVALID"))
            }
            Latest::Unavailable(why) => {
                row["reason"] = json!(self.detail(why));
                if self.detail(why) == "source_invalid" {
                    row["fault"] = json!(self.fault);
                }
                let quality = if why == Unavailable::Expired {
                    "STALE"
                } else {
                    "INVALID"
                };
                ("unavailable", Some(quality))
            }
        };
        row["state"] = json!(state);
        row["quality"] = json!(quality);
        row
    }
}
