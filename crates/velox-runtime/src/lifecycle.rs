//! Readiness and bounded recovery for the offline observer.
use std::{collections::VecDeque, time::Duration};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServiceState {
    Starting,
    Ready,
    Degraded,
    Failed,
}

impl ServiceState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "STARTING",
            Self::Ready => "READY",
            Self::Degraded => "DEGRADED",
            Self::Failed => "FAILED",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DependencyHealth {
    pub required: bool,
    pub available: bool,
}

/// Readiness depends on observations, not on process creation or elapsed time.
pub fn service_state(
    was_ready: bool,
    terminal: bool,
    dependencies: &[DependencyHealth],
) -> ServiceState {
    if terminal {
        return ServiceState::Failed;
    }
    if dependencies.iter().any(|d| d.required && !d.available) {
        return if was_ready {
            ServiceState::Degraded
        } else {
            ServiceState::Starting
        };
    }
    if dependencies.iter().any(|d| !d.available) {
        ServiceState::Degraded
    } else {
        ServiceState::Ready
    }
}

/// Recovery decisions for a caller that supplies elapsed monotonic time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryDecision {
    WaitUntil(Duration),
    Attempt,
    Exhausted,
    ClockRegression,
}

pub struct RecoveryBudget {
    attempts: VecDeque<Duration>,
    remaining: Option<usize>,
    next_at: Duration,
    last: Duration,
    failures: u32,
    seed: u64,
}

impl RecoveryBudget {
    const LIMIT: usize = 3;
    const WINDOW: Duration = Duration::from_secs(10);

    pub fn new(seed: u64) -> Self {
        Self {
            attempts: VecDeque::new(),
            remaining: None,
            next_at: Duration::ZERO,
            last: Duration::ZERO,
            failures: 0,
            seed,
        }
    }

    /// During one observer startup, enforce an absolute cap as well as the
    /// rolling window so a long scheduling pause never refunds a retry.
    pub fn startup(seed: u64) -> Self {
        Self {
            remaining: Some(Self::LIMIT),
            ..Self::new(seed)
        }
    }

    fn exhausted(&self) -> bool {
        self.remaining == Some(0) || self.attempts.len() == Self::LIMIT
    }

    fn advance(&mut self, now: Duration) -> bool {
        if now < self.last {
            return false;
        }
        self.last = now;
        while self
            .attempts
            .front()
            .is_some_and(|t| now - *t >= Self::WINDOW)
        {
            self.attempts.pop_front();
        }
        true
    }

    // Jitter is deterministic for testability, with no random or wall-clock dependency.
    fn delay(&self) -> Duration {
        let base = 100 << self.failures.min(2);
        let mut mixed = self.seed.wrapping_add(u64::from(self.failures));
        mixed ^= mixed >> 30;
        mixed = mixed.wrapping_mul(0xbf58476d1ce4e5b9);
        mixed ^= mixed >> 27;
        let span = base / 5;
        Duration::from_millis(base - span / 2 + mixed % (span + 1))
    }

    /// Record a failed connection or restart and schedule the next attempt.
    pub fn failed(&mut self, now: Duration) -> RecoveryDecision {
        if !self.advance(now) {
            return RecoveryDecision::ClockRegression;
        }
        if self.exhausted() {
            return RecoveryDecision::Exhausted;
        }
        let Some(next) = now.checked_add(self.delay()) else {
            return RecoveryDecision::Exhausted;
        };
        self.next_at = next;
        self.failures = self.failures.saturating_add(1);
        RecoveryDecision::WaitUntil(next)
    }

    /// Reserve one retry from the rolling budget, never before its scheduled time.
    pub fn poll(&mut self, now: Duration) -> RecoveryDecision {
        if !self.advance(now) {
            return RecoveryDecision::ClockRegression;
        }
        if self.exhausted() {
            return RecoveryDecision::Exhausted;
        }
        if now < self.next_at {
            return RecoveryDecision::WaitUntil(self.next_at);
        }
        self.attempts.push_back(now);
        if let Some(remaining) = &mut self.remaining {
            *remaining -= 1;
        }
        RecoveryDecision::Attempt
    }

    /// Reset backoff after an observed recovery without erasing the rolling budget.
    pub fn recovered(&mut self, now: Duration) -> bool {
        if !self.advance(now) {
            return false;
        }
        self.failures = 0;
        self.next_at = now;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_distinguishes_required_optional_and_terminal() {
        let unavailable_required = DependencyHealth {
            required: true,
            available: false,
        };
        let unavailable_optional = DependencyHealth {
            required: false,
            available: false,
        };
        let deps = [unavailable_required, unavailable_optional];
        assert_eq!(service_state(false, false, &deps), ServiceState::Starting);
        assert_eq!(service_state(true, false, &deps), ServiceState::Degraded);
        assert_eq!(service_state(true, true, &deps), ServiceState::Failed);
        let required = DependencyHealth {
            available: true,
            ..unavailable_required
        };
        assert_eq!(
            service_state(false, false, &[required, unavailable_optional]),
            ServiceState::Degraded
        );
        assert_eq!(
            service_state(false, false, &[required]),
            ServiceState::Ready
        );
    }

    #[test]
    fn retries_are_delayed_reproducible_and_limited() {
        let mut budget = RecoveryBudget::new(17);
        let mut now = Duration::ZERO;
        for base in [100, 200, 400] {
            let RecoveryDecision::WaitUntil(due) = budget.failed(now) else {
                panic!("expected retry deadline");
            };
            let delay = (due - now).as_millis();
            assert!((base * 9 / 10..=base * 11 / 10).contains(&delay));
            assert_eq!(
                budget.poll(due - Duration::from_nanos(1)),
                RecoveryDecision::WaitUntil(due)
            );
            assert_eq!(budget.poll(due), RecoveryDecision::Attempt);
            now = due;
        }
        assert_eq!(
            budget.failed(Duration::ZERO),
            RecoveryDecision::ClockRegression
        );
        assert_eq!(budget.failed(now), RecoveryDecision::Exhausted);
        let mut same_seed = RecoveryBudget::new(17);
        let mut other = RecoveryBudget::new(17);
        assert_eq!(
            same_seed.failed(Duration::ZERO),
            other.failed(Duration::ZERO)
        );
    }

    #[test]
    fn startup_never_refunds_attempts_after_long_pauses() {
        let mut budget = RecoveryBudget::startup(17);
        for elapsed in [0, 60, 120] {
            let RecoveryDecision::WaitUntil(due) = budget.failed(Duration::from_secs(elapsed))
            else {
                panic!("expected retry deadline");
            };
            assert_eq!(budget.poll(due), RecoveryDecision::Attempt);
        }
        assert_eq!(
            budget.failed(Duration::from_secs(180)),
            RecoveryDecision::Exhausted
        );
        assert_eq!(
            budget.poll(Duration::from_secs(180)),
            RecoveryDecision::Exhausted
        );
    }

    #[test]
    fn recovery_keeps_attempts_until_window_boundary() {
        let mut budget = RecoveryBudget::new(0);
        for _ in 0..3 {
            assert_eq!(budget.poll(Duration::ZERO), RecoveryDecision::Attempt);
        }
        assert!(budget.recovered(Duration::from_secs(1)));
        assert_eq!(
            budget.poll(Duration::from_secs(10) - Duration::from_nanos(1)),
            RecoveryDecision::Exhausted
        );
        assert_eq!(
            budget.poll(Duration::from_secs(10)),
            RecoveryDecision::Attempt
        );
        let RecoveryDecision::WaitUntil(due) = budget.failed(Duration::from_secs(10)) else {
            panic!("expected reset retry deadline");
        };
        assert!((90..=110).contains(&(due - Duration::from_secs(10)).as_millis()));
    }
}
