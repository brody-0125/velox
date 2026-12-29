#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HostRuleTelemetry {
    pub revision: u64,
    pub evaluations: u64,
    pub fallback_count: u64,
    pub fuel_consumed: u64,
    pub fuel_exhausted: u64,
    pub epoch_timeouts: u64,
    pub memory_violations: u64,
    pub traps: u64,
}
impl HostRuleTelemetry {
    pub fn reset_for(&mut self, revision: u64) {
        *self = Self {
            revision,
            ..Self::default()
        }
    }
}
