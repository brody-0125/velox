//! Time evidence for read-only telemetry on a single clock domain.

use std::collections::VecDeque;

/// A caller-supplied unique domain, paired with a tracker-managed generation.
/// Do not reuse a domain identifier across tracker restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockEpoch {
    domain: [u8; 16],
    generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootStamp {
    pub epoch: ClockEpoch,
    pub ns: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTime {
    Measured {
        at: BootStamp,
        uncertainty_ns: u64,
    },
    /// Capture occurred at most this long before ingest, according to a supplied bound.
    BoundedGatewayDelay {
        max_delay_ns: u64,
    },
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameTime {
    pub capture: CaptureTime,
    pub ingest: BootStamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgeBounds {
    pub min_ns: u64,
    pub max_ns: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgeError {
    UnknownCapture,
    EpochMismatch,
    FutureTimestamp,
    Overflow,
}

impl FrameTime {
    /// Return conservative capture-age bounds, not merely time since ingest.
    pub fn capture_age(
        self,
        now: BootStamp,
        now_uncertainty_ns: u64,
    ) -> Result<AgeBounds, AgeError> {
        if self.ingest.epoch != now.epoch {
            return Err(AgeError::EpochMismatch);
        }
        let ingest_age = now
            .ns
            .checked_sub(self.ingest.ns)
            .ok_or(AgeError::FutureTimestamp)?;
        let (min_age, max_age) = match self.capture {
            CaptureTime::Unknown => return Err(AgeError::UnknownCapture),
            CaptureTime::BoundedGatewayDelay { max_delay_ns } => {
                let max_age = ingest_age
                    .checked_add(max_delay_ns)
                    .ok_or(AgeError::Overflow)?;
                (ingest_age, max_age)
            }
            CaptureTime::Measured { at, uncertainty_ns } => {
                if at.epoch != now.epoch {
                    return Err(AgeError::EpochMismatch);
                }
                if at.ns > self.ingest.ns {
                    return Err(AgeError::FutureTimestamp);
                }
                let age = now.ns - at.ns;
                (
                    age.saturating_sub(uncertainty_ns),
                    age.checked_add(uncertainty_ns).ok_or(AgeError::Overflow)?,
                )
            }
        };
        Ok(AgeBounds {
            min_ns: min_age.saturating_sub(now_uncertainty_ns),
            max_ns: max_age
                .checked_add(now_uncertainty_ns)
                .ok_or(AgeError::Overflow)?,
        })
    }
}

/// Earlier variants take precedence when both supply usable evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClockSource {
    Reference,
    Network,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncState {
    Synchronized,
    Holdover,
    Unsynchronized,
}

/// A caller-supplied observation of UTC at a point in local boot time.
/// Only pass observations backed by a checked synchronization source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffsetObservation {
    pub source: ClockSource,
    pub at: BootStamp,
    pub utc_ns: u64,
    pub uncertainty_ns: u64,
}

impl OffsetObservation {
    fn offset_ns(self) -> i128 {
        i128::from(self.utc_ns) - i128::from(self.at.ns)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockPolicy {
    pub max_sample_age_ns: u64,
    /// Total age of the last observation beyond which holdover is not usable.
    pub max_holdover_age_ns: u64,
    pub max_uncertainty_ns: u64,
    pub holdover_drift_ppb: u32,
    pub history_capacity: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OffsetEvidence {
    pub observed_at: BootStamp,
    pub source: ClockSource,
    pub offset_ns: i128,
    pub uncertainty_ns: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockReading {
    pub now: BootStamp,
    pub state: SyncState,
    /// Current uncertainty, including growth since the last valid observation.
    pub offset: Option<OffsetEvidence>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockError {
    InvalidPolicy,
    EpochExhausted,
}

pub struct ClockTracker {
    epoch: ClockEpoch,
    epoch_start_ns: u64,
    policy: ClockPolicy,
    last_ns: Option<u64>,
    suspend_count: Option<u64>,
    selected: Option<OffsetObservation>,
    history: VecDeque<OffsetEvidence>,
}

impl ClockTracker {
    pub fn new(domain: [u8; 16], policy: ClockPolicy) -> Result<Self, ClockError> {
        if policy.max_sample_age_ns > policy.max_holdover_age_ns || policy.history_capacity > 1024 {
            return Err(ClockError::InvalidPolicy);
        }
        Ok(Self {
            epoch: ClockEpoch {
                domain,
                generation: 0,
            },
            epoch_start_ns: 0,
            policy,
            last_ns: None,
            suspend_count: None,
            selected: None,
            history: VecDeque::new(),
        })
    }

    pub fn stamp(&self, ns: u64) -> BootStamp {
        BootStamp {
            epoch: self.epoch,
            ns,
        }
    }

    /// Accepted observations, oldest first; prior epochs are retained until evicted.
    pub fn history(&self) -> impl Iterator<Item = &OffsetEvidence> {
        self.history.iter()
    }

    fn advance_epoch(&mut self, at_ns: u64) -> Result<(), ClockError> {
        self.epoch.generation = self
            .epoch
            .generation
            .checked_add(1)
            .ok_or(ClockError::EpochExhausted)?;
        self.epoch_start_ns = at_ns;
        self.selected = None;
        Ok(())
    }

    fn uncertainty(&self, obs: OffsetObservation, age_ns: u64) -> Option<u64> {
        let growth = (u128::from(age_ns) * u128::from(self.policy.holdover_drift_ppb))
            .div_ceil(1_000_000_000);
        let total = u128::from(obs.uncertainty_ns) + growth;
        (total <= u128::from(self.policy.max_uncertainty_ns)).then_some(total as u64)
    }

    fn evidence(&self, obs: OffsetObservation, uncertainty_ns: u64) -> OffsetEvidence {
        OffsetEvidence {
            observed_at: self.stamp(obs.at.ns),
            source: obs.source,
            offset_ns: obs.offset_ns(),
            uncertainty_ns,
        }
    }

    /// A suspend-count change, boot-clock rewind or expired continuity invalidates prior observations.
    /// A new preferred source or non-overlapping offset correction starts a new generation.
    pub fn update(
        &mut self,
        now_ns: u64,
        suspend_count: Option<u64>,
        observations: &[OffsetObservation],
    ) -> Result<ClockReading, ClockError> {
        let continuity_expired = self.selected.is_some_and(|obs| {
            now_ns.checked_sub(obs.at.ns).is_none_or(|age| {
                age > self.policy.max_holdover_age_ns || self.uncertainty(obs, age).is_none()
            })
        });
        if self.last_ns.is_some_and(|previous| now_ns < previous)
            || self
                .suspend_count
                .zip(suspend_count)
                .is_some_and(|(a, b)| a != b)
            || continuity_expired
        {
            self.advance_epoch(now_ns)?;
        }
        self.last_ns = Some(now_ns);
        if suspend_count.is_some() {
            self.suspend_count = suspend_count;
        }

        let current = observations
            .iter()
            .copied()
            .filter_map(|obs| {
                let age = now_ns.checked_sub(obs.at.ns)?;
                if obs.at.epoch != self.epoch
                    || age > self.policy.max_sample_age_ns
                    || obs.at.ns < self.epoch_start_ns
                    || self.selected.is_some_and(|prev| obs.at.ns <= prev.at.ns)
                {
                    return None;
                }
                let uncertainty = self.uncertainty(obs, age)?;
                Some((obs, uncertainty))
            })
            .min_by_key(|(obs, uncertainty)| {
                (
                    obs.source,
                    *uncertainty,
                    std::cmp::Reverse(obs.at.ns),
                    obs.utc_ns,
                )
            });

        let retained = self.selected.and_then(|obs| {
            let age = now_ns.checked_sub(obs.at.ns)?;
            self.uncertainty(obs, age).map(|u| (obs, age, u))
        });
        // Lower-priority updates do not displace a still-fresh source.
        let current = current.filter(|(obs, _)| {
            retained.is_none_or(|(previous, age, _)| {
                age > self.policy.max_sample_age_ns || obs.source <= previous.source
            })
        });

        let (state, offset) = if let Some((obs, uncertainty)) = current {
            if let Some(prev) = self.selected {
                let prev_uncertainty = self.uncertainty(prev, obs.at.ns - prev.at.ns);
                let disjoint = prev_uncertainty.is_some_and(|u| {
                    obs.offset_ns().abs_diff(prev.offset_ns())
                        > u128::from(u) + u128::from(obs.uncertainty_ns)
                });
                if obs.source != prev.source || disjoint {
                    self.advance_epoch(obs.at.ns)?;
                }
            }
            self.selected = Some(obs);
            if self.policy.history_capacity > 0 {
                if self.history.len() == self.policy.history_capacity {
                    self.history.pop_front();
                }
                self.history
                    .push_back(self.evidence(obs, obs.uncertainty_ns));
            }
            (
                SyncState::Synchronized,
                Some(self.evidence(obs, uncertainty)),
            )
        } else if let Some((obs, age, uncertainty)) = retained {
            let state = if age <= self.policy.max_sample_age_ns {
                SyncState::Synchronized
            } else {
                SyncState::Holdover
            };
            (state, Some(self.evidence(obs, uncertainty)))
        } else {
            (SyncState::Unsynchronized, None)
        };
        Ok(ClockReading {
            now: self.stamp(now_ns),
            state,
            offset,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracker() -> ClockTracker {
        ClockTracker::new(
            [1; 16],
            ClockPolicy {
                max_sample_age_ns: 100,
                max_holdover_age_ns: 1_000,
                max_uncertainty_ns: 100,
                holdover_drift_ppb: 10_000_000,
                history_capacity: 2,
            },
        )
        .unwrap()
    }

    fn observation(tracker: &ClockTracker, source: ClockSource, at_ns: u64) -> OffsetObservation {
        OffsetObservation {
            source,
            at: tracker.stamp(at_ns),
            utc_ns: 10_000 + at_ns,
            uncertainty_ns: 5,
        }
    }

    #[test]
    fn capture_age_is_not_ingest_age_and_unknown_stays_unknown() {
        let t = tracker();
        let ingest = t.stamp(120);
        let now = t.stamp(160);
        let measured = FrameTime {
            capture: CaptureTime::Measured {
                at: t.stamp(100),
                uncertainty_ns: 5,
            },
            ingest,
        };
        assert_eq!(
            measured.capture_age(now, 2),
            Ok(AgeBounds {
                min_ns: 53,
                max_ns: 67
            })
        );
        let gateway = FrameTime {
            capture: CaptureTime::BoundedGatewayDelay { max_delay_ns: 30 },
            ingest,
        };
        assert_eq!(
            gateway.capture_age(now, 2),
            Ok(AgeBounds {
                min_ns: 38,
                max_ns: 72
            })
        );
        assert_eq!(
            FrameTime {
                capture: CaptureTime::Unknown,
                ingest
            }
            .capture_age(now, 2),
            Err(AgeError::UnknownCapture)
        );
    }

    #[test]
    fn age_rejects_other_domains_future_events_and_overflow() {
        let t = tracker();
        let other = ClockTracker::new([2; 16], t.policy).unwrap();
        let mut f = FrameTime {
            capture: CaptureTime::BoundedGatewayDelay {
                max_delay_ns: u64::MAX,
            },
            ingest: t.stamp(1),
        };
        assert_eq!(
            f.capture_age(other.stamp(6), 0),
            Err(AgeError::EpochMismatch)
        );
        assert_eq!(f.capture_age(t.stamp(6), 0), Err(AgeError::Overflow));
        assert_eq!(f.capture_age(t.stamp(0), 0), Err(AgeError::FutureTimestamp));
        f.capture = CaptureTime::Measured {
            at: t.stamp(2),
            uncertainty_ns: 0,
        };
        assert_eq!(f.capture_age(t.stamp(6), 0), Err(AgeError::FutureTimestamp));
        f.capture = CaptureTime::Measured {
            at: other.stamp(0),
            uncertainty_ns: 0,
        };
        assert_eq!(f.capture_age(t.stamp(6), 0), Err(AgeError::EpochMismatch));
    }

    #[test]
    fn holdover_uncertainty_grows_and_expiry_does_not_reuse_old_sample() {
        let mut t = tracker();
        let obs = observation(&t, ClockSource::Network, 100);
        let initial = t.update(100, None, &[obs]).unwrap();
        assert_eq!(initial.state, SyncState::Synchronized);
        let later = t.update(501, None, &[obs]).unwrap();
        assert_eq!(later.state, SyncState::Holdover);
        assert_eq!(later.offset.unwrap().uncertainty_ns, 10);
        let expired = t.update(1101, None, &[obs]).unwrap();
        assert_eq!(expired.state, SyncState::Unsynchronized);
        assert_eq!(expired.offset, None);
        assert_ne!(initial.now.epoch, expired.now.epoch);
        assert_eq!(t.update(1102, None, &[obs]).unwrap().offset, None);
        assert_eq!(t.history().count(), 1);
        let fresh = observation(&t, ClockSource::Network, 1102);
        assert_eq!(
            t.update(1102, None, &[fresh]).unwrap().state,
            SyncState::Synchronized
        );
        let history: Vec<_> = t.history().map(|item| item.observed_at).collect();
        assert_eq!(history, [initial.now, t.stamp(1102)]);
    }

    #[test]
    fn source_priority_requires_fresh_bounded_evidence_and_switch_advances_epoch() {
        let mut t = tracker();
        let mut reference = observation(&t, ClockSource::Reference, 100);
        reference.uncertainty_ns = 101;
        let network = observation(&t, ClockSource::Network, 100);
        let first = t.update(100, None, &[reference, network]).unwrap();
        assert_eq!(first.offset.unwrap().source, ClockSource::Network);
        let reference = observation(&t, ClockSource::Reference, 120);
        let network = observation(&t, ClockSource::Network, 120);
        let second = t.update(120, None, &[network, reference]).unwrap();
        assert_eq!(second.offset.unwrap().source, ClockSource::Reference);
        assert_ne!(first.now.epoch, second.now.epoch);
        assert_eq!(second.offset.unwrap().observed_at.epoch, second.now.epoch);
    }

    #[test]
    fn correction_and_suspend_invalidate_old_evidence_and_history_is_bounded() {
        let mut t = tracker();
        let obs = observation(&t, ClockSource::Reference, 100);
        let a = t.update(100, Some(2), &[obs]).unwrap();
        let mut correction = observation(&t, ClockSource::Reference, 101);
        correction.utc_ns += 1_000;
        let b = t.update(101, Some(2), &[correction]).unwrap();
        assert_ne!(a.now.epoch, b.now.epoch);
        let pre_suspend = observation(&t, ClockSource::Reference, 102);
        let c = t.update(102, Some(3), &[pre_suspend]).unwrap();
        assert_ne!(b.now.epoch, c.now.epoch);
        assert_eq!(c.state, SyncState::Unsynchronized);
        let fresh = observation(&t, ClockSource::Reference, 103);
        let d = t.update(103, Some(3), &[fresh]).unwrap();
        assert_eq!(d.state, SyncState::Synchronized);
        assert_eq!(
            t.history().map(|e| e.observed_at.ns).collect::<Vec<_>>(),
            [101, 103]
        );
        let f = FrameTime {
            capture: CaptureTime::Unknown,
            ingest: b.now,
        };
        assert_eq!(f.capture_age(d.now, 0), Err(AgeError::EpochMismatch));
    }

    #[test]
    fn clock_rewind_discards_old_generation_and_future_observation() {
        let mut t = tracker();
        let obs = observation(&t, ClockSource::Reference, 100);
        let a = t.update(100, None, &[obs]).unwrap();
        let earlier = t.update(50, None, &[obs]).unwrap();
        assert_ne!(a.now.epoch, earlier.now.epoch);
        assert_eq!(earlier.state, SyncState::Unsynchronized);
        let future = observation(&t, ClockSource::Reference, 60);
        assert_eq!(
            t.update(55, None, &[future]).unwrap().state,
            SyncState::Unsynchronized
        );
    }

    #[test]
    fn bound_exceeded_during_holdover_fails_closed() {
        let mut t = tracker();
        let mut obs = observation(&t, ClockSource::Network, 100);
        obs.uncertainty_ns = 100;
        assert_eq!(
            t.update(100, None, &[obs]).unwrap().state,
            SyncState::Synchronized
        );
        assert_eq!(
            t.update(101, None, &[]).unwrap().state,
            SyncState::Unsynchronized
        );
    }

    #[test]
    fn polling_retains_fresh_priority_and_then_accepts_fallback() {
        let mut t = tracker();
        let reference = observation(&t, ClockSource::Reference, 100);
        let first = t.update(100, None, &[reference]).unwrap();
        let network = observation(&t, ClockSource::Network, 120);
        let retained = t.update(120, None, &[network]).unwrap();
        assert_eq!(retained.state, SyncState::Synchronized);
        assert_eq!(retained.offset.unwrap().source, ClockSource::Reference);
        assert_eq!(t.history().count(), 1);
        let repeated = t.update(130, None, &[reference, network]).unwrap();
        assert_eq!(repeated.now.epoch, first.now.epoch);
        assert_eq!(repeated.offset.unwrap().observed_at.ns, 100);
        let fallback = t.update(201, None, &[network]).unwrap();
        assert_ne!(fallback.now.epoch, first.now.epoch);
        assert_eq!(fallback.offset.unwrap().source, ClockSource::Network);
    }
}
