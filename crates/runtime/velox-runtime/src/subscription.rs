//! Bounded, read-only state for a single source and signal.

use velox_os_adapters::clock::{AgeBounds, AgeError, BootStamp, FrameTime};

#[derive(Debug, Clone)]
pub struct SubscriptionPolicy {
    pub source: u64,
    pub signal_id: u32,
    pub unit: String,
    pub min: f64,
    pub max: f64,
    pub ttl_ns: u64,
    pub recovery_samples: u32,
    /// Maximum change in the configured unit per second.
    pub max_rate: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidPolicy;

/// Source-assigned generation and sequence; independent of the local clock epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub generation: u64,
    pub sequence: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct Observation<'a> {
    pub source: u64,
    pub signal_id: u32,
    pub position: Position,
    pub unit: &'a str,
    pub value: f64,
    pub valid: bool,
    pub time: FrameTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    Expired,
    CaptureAge(AgeError),
    UnknownClockUncertainty,
    ClockDiscontinuity,
    InvalidUnit,
    InvalidValue,
    LateCapture,
    RateUnproven,
    RateExceeded,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Latest {
    NoData,
    Unavailable(Unavailable),
    Recovering {
        good: u32,
        required: u32,
    },
    Fresh {
        value: f64,
        position: Position,
        age: AgeBounds,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingest {
    Accepted,
    WrongStream,
    Duplicate,
    OutOfOrder,
    Rejected(Unavailable),
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    value: f64,
    position: Position,
    time: FrameTime,
}

pub struct Subscription {
    policy: SubscriptionPolicy,
    last_now: Option<BootStamp>,
    watermark: Option<Position>,
    candidate: Option<Sample>,
    good: u32,
    unavailable: Option<Unavailable>,
    pub(crate) bounds: Option<AgeBounds>,
}

impl Subscription {
    pub fn new(policy: SubscriptionPolicy) -> Result<Self, InvalidPolicy> {
        if policy.unit.trim().is_empty()
            || !policy.min.is_finite()
            || !policy.max.is_finite()
            || policy.min > policy.max
            || policy.ttl_ns == 0
            || policy.recovery_samples == 0
            || policy.max_rate.is_some_and(|x| !x.is_finite() || x <= 0.0)
        {
            return Err(InvalidPolicy);
        }
        Ok(Self {
            policy,
            last_now: None,
            watermark: None,
            candidate: None,
            good: 0,
            unavailable: None,
            bounds: None,
        })
    }

    fn invalidate(&mut self, why: Unavailable) {
        self.candidate = None;
        self.good = 0;
        if why != Unavailable::Expired {
            self.bounds = None;
        }
        self.unavailable = Some(why);
    }

    fn age(
        &mut self,
        time: FrameTime,
        now: BootStamp,
        uncertainty_ns: Option<u64>,
    ) -> Result<AgeBounds, Unavailable> {
        let age = time
            .capture_age(
                now,
                uncertainty_ns.ok_or(Unavailable::UnknownClockUncertainty)?,
            )
            .map_err(Unavailable::CaptureAge)?;
        self.bounds = Some(age);
        if age.max_ns > self.policy.ttl_ns {
            return Err(Unavailable::Expired);
        }
        Ok(age)
    }

    /// Call on a periodic tick or before reading. A quiet source still expires.
    /// Uncertainty concerns the supplied boot-clock observation, not UTC accuracy.
    pub fn advance(&mut self, now: BootStamp, uncertainty_ns: Option<u64>) -> Latest {
        if let Some(previous) = self.last_now {
            if previous.epoch != now.epoch {
                self.invalidate(Unavailable::ClockDiscontinuity);
            } else if now.ns < previous.ns {
                self.invalidate(Unavailable::ClockDiscontinuity);
                return Latest::Unavailable(Unavailable::ClockDiscontinuity);
            }
        }
        self.last_now = Some(now);
        let Some(sample) = self.candidate else {
            return self.unavailable.map_or(Latest::NoData, Latest::Unavailable);
        };
        let age = match self.age(sample.time, now, uncertainty_ns) {
            Ok(age) => age,
            Err(reason) => {
                self.invalidate(reason);
                return Latest::Unavailable(reason);
            }
        };
        if self.good < self.policy.recovery_samples {
            Latest::Recovering {
                good: self.good,
                required: self.policy.recovery_samples,
            }
        } else {
            Latest::Fresh {
                value: sample.value,
                position: sample.position,
                age,
            }
        }
    }

    fn check_observation(
        &mut self,
        obs: Observation<'_>,
        now: BootStamp,
        uncertainty_ns: Option<u64>,
    ) -> Result<(), Unavailable> {
        if obs.unit != self.policy.unit {
            return Err(Unavailable::InvalidUnit);
        }
        if !obs.valid
            || !obs.value.is_finite()
            || obs.value < self.policy.min
            || obs.value > self.policy.max
        {
            return Err(Unavailable::InvalidValue);
        }
        self.age(obs.time, now, uncertainty_ns)?;
        if let Some(previous) = self.candidate {
            // Compare the capture intervals at the same reference stamp. Reference
            // observation uncertainty cancels; capture uncertainty does not.
            let old = previous
                .time
                .capture_age(now, 0)
                .map_err(Unavailable::CaptureAge)?;
            let new = obs
                .time
                .capture_age(now, 0)
                .map_err(Unavailable::CaptureAge)?;
            if new.min_ns > old.max_ns {
                return Err(Unavailable::LateCapture);
            }
            if let Some(limit) = self.policy.max_rate {
                let elapsed = old.min_ns.saturating_sub(new.max_ns);
                if elapsed == 0 {
                    return Err(Unavailable::RateUnproven);
                }
                let rate = (obs.value - previous.value).abs() / (elapsed as f64 / 1e9);
                if !rate.is_finite() || rate > limit {
                    return Err(Unavailable::RateExceeded);
                }
            }
        }
        Ok(())
    }

    fn begin(
        &mut self,
        source: u64,
        signal_id: u32,
        position: Position,
        now: BootStamp,
        uncertainty_ns: Option<u64>,
    ) -> Result<(), Ingest> {
        let clock_regressed = self
            .last_now
            .is_some_and(|prev| prev.epoch == now.epoch && now.ns < prev.ns);
        self.advance(now, uncertainty_ns);
        if clock_regressed {
            return Err(Ingest::Rejected(Unavailable::ClockDiscontinuity));
        }
        if source != self.policy.source || signal_id != self.policy.signal_id {
            return Err(Ingest::WrongStream);
        }
        if let Some(previous) = self.watermark {
            if position == previous {
                return Err(Ingest::Duplicate);
            }
            if position < previous {
                return Err(Ingest::OutOfOrder);
            }
            if position.generation != previous.generation {
                self.candidate = None;
                self.good = 0;
            }
        }
        self.watermark = Some(position);
        Ok(())
    }

    // The session checks the old generation before dispatch. No synthetic
    // position is needed to revoke the other channels of a restarted source.
    pub(crate) fn restart(&mut self) {
        self.invalidate(Unavailable::InvalidValue);
        self.watermark = None;
    }

    pub(crate) fn withdraw(
        &mut self,
        position: Position,
        unit: &str,
        now: BootStamp,
        uncertainty_ns: Option<u64>,
    ) -> Ingest {
        if let Err(outcome) = self.begin(
            self.policy.source,
            self.policy.signal_id,
            position,
            now,
            uncertainty_ns,
        ) {
            return outcome;
        }
        let reason = if unit == self.policy.unit {
            Unavailable::InvalidValue
        } else {
            Unavailable::InvalidUnit
        };
        self.invalidate(reason);
        Ingest::Rejected(reason)
    }

    /// A matching newer position is consumed even if its value is rejected.
    /// Duplicate or older observations never restart expiry or count as recovery.
    pub fn observe(
        &mut self,
        obs: Observation<'_>,
        now: BootStamp,
        uncertainty_ns: Option<u64>,
    ) -> Ingest {
        if let Err(outcome) = self.begin(
            obs.source,
            obs.signal_id,
            obs.position,
            now,
            uncertainty_ns,
        ) {
            return outcome;
        }
        if let Err(reason) = self.check_observation(obs, now, uncertainty_ns) {
            self.invalidate(reason);
            return Ingest::Rejected(reason);
        }
        self.candidate = Some(Sample {
            value: obs.value,
            position: obs.position,
            time: obs.time,
        });
        self.good = self.good.saturating_add(1);
        self.unavailable = None;
        Ingest::Accepted
    }
}
