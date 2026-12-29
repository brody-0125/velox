//! Numeric signal rules for the v1 ingestion clock. Capture age and VSS
//! conversion are separate decisions made by their respective consumers.
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Ok,
    Stale,
    Invalid,
}

impl Quality {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Stale => "STALE",
            Self::Invalid => "INVALID",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SignalLimits {
    min: f64,
    max: f64,
    ttl_ns: u64,
}

impl SignalLimits {
    /// Extract the numeric limits of one validated registry entry.
    pub fn from_definition(signal: &Value) -> Result<Self, &'static str> {
        let range = signal["valid_range"].as_array().ok_or("range")?;
        let [lower, upper] = range.as_slice() else {
            return Err("range");
        };
        let min = lower.as_f64().ok_or("range")?;
        let max = upper.as_f64().ok_or("range")?;
        if !min.is_finite() || !max.is_finite() || min >= max {
            return Err("range");
        }
        let ttl_ns = signal["default_ttl_ms"]
            .as_u64()
            .filter(|ms| *ms > 0)
            .and_then(|ms| ms.checked_mul(1_000_000))
            .ok_or("ttl")?;
        Ok(Self { min, max, ttl_ns })
    }

    /// Inclusive numeric endpoints, independent of the clock used by the reader.
    pub fn range(&self) -> (f64, f64) {
        (self.min, self.max)
    }

    /// The configured duration. Capture-age users supply their own time evidence.
    pub fn ttl_ns(&self) -> u64 {
        self.ttl_ns
    }

    pub fn contains(&self, value: f64) -> bool {
        value >= self.min && value <= self.max
    }

    /// Call after frame validation. None indicates boot-clock regression.
    #[inline]
    pub fn evaluate(
        &self,
        value: f64,
        code: u8,
        ingest_ns: u64,
        now_ns: u64,
    ) -> Option<(Quality, u64)> {
        let age = now_ns.checked_sub(ingest_ns)?;
        let quality = if code >= 2 || !self.contains(value) {
            Quality::Invalid
        } else if code == 1 || age > self.ttl_ns {
            Quality::Stale
        } else {
            Quality::Ok
        };
        Some((quality, age))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn invalid_precedes_expiry_and_bounds_are_inclusive() {
        let signal = json!({"valid_range": [0, 100], "default_ttl_ms": 100});
        let limits = SignalLimits::from_definition(&signal).unwrap();
        let ttl = 100_000_000;
        for (value, code, age, expected) in [
            (0.0, 0, ttl, Quality::Ok),
            (100.0, 0, ttl, Quality::Ok),
            (0.0, 0, ttl + 1, Quality::Stale),
            (5.0, 1, 0, Quality::Stale),
            (0.0, 2, ttl + 1, Quality::Invalid),
            (-1.0, 1, ttl + 1, Quality::Invalid),
            (101.0, 0, ttl + 1, Quality::Invalid),
        ] {
            let result = limits.evaluate(value, code, 10, 10 + age);
            assert_eq!(result, Some((expected, age)));
        }
        assert_eq!(limits.evaluate(0.0, 2, 10, 9), None);
        assert!(!limits.contains(f64::NAN));
    }

    #[test]
    fn rejects_unrepresentable_ingestion_ttl() {
        let signal = json!({"valid_range": [0, 1], "default_ttl_ms": u64::MAX});
        assert_eq!(SignalLimits::from_definition(&signal).unwrap_err(), "ttl");
    }
}
