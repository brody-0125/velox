#![forbid(unsafe_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kl30State {
    Normal,
    BrownOut,
    LowVoltCutoff,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BearerState {
    Offline,
    WifiOffload,
    CellularActive,
    CellularCappedSoft,
    CellularCappedHard,
}
#[derive(Debug, Clone)]
pub struct ArbiterConfig {
    pub wifi_connect_rssi_dbm: f64,
    pub wifi_disconnect_rssi_dbm: f64,
    pub wifi_up_hold_ms: u64,
    pub wifi_down_hold_ms: u64,
    pub cell_up_hold_ms: u64,
    pub switch_cooldown_ms: u64,
    pub cellular_soft_cap_mb: f64,
    pub cellular_hard_cap_mb: f64,
    pub allow_emergency_over_hard_cap: bool,
}
impl Default for ArbiterConfig {
    fn default() -> Self {
        Self {
            wifi_connect_rssi_dbm: -65.,
            wifi_disconnect_rssi_dbm: -75.,
            wifi_up_hold_ms: 5000,
            wifi_down_hold_ms: 15000,
            cell_up_hold_ms: 10000,
            switch_cooldown_ms: 30000,
            cellular_soft_cap_mb: 4096.,
            cellular_hard_cap_mb: 5120.,
            allow_emergency_over_hard_cap: true,
        }
    }
}
#[derive(Debug, Clone)]
pub struct LinkObservation<'a> {
    pub now_boot_ms: u64,
    pub kl30_state: Kl30State,
    pub time_trusted: bool,
    pub wifi_verified: bool,
    pub wifi_rssi_dbm: f64,
    pub cell_available: bool,
    pub cell_roaming: bool,
    pub cell_used_mb_month: f64,
    pub billing_cycle_id: &'a str,
}
pub struct BearerArbiter {
    cfg: ArbiterConfig,
    state: BearerState,
    cycle: String,
    hard: bool,
    wifi_up: Option<u64>,
    wifi_down: Option<u64>,
    cell_up: Option<u64>,
    last_switch: Option<u64>,
    last_observation: Option<u64>,
    current_roaming: bool,
}
impl BearerArbiter {
    pub fn new(cfg: ArbiterConfig) -> Self {
        Self {
            cfg,
            state: BearerState::Offline,
            cycle: String::new(),
            hard: false,
            wifi_up: None,
            wifi_down: None,
            cell_up: None,
            last_switch: None,
            last_observation: None,
            current_roaming: false,
        }
    }
    pub fn state(&self) -> BearerState {
        self.state
    }
    fn transition(&mut self, state: BearerState, now: u64) -> BearerState {
        if self.state != state {
            self.state = state;
            self.last_switch = Some(now)
        }
        self.state
    }
    fn reset_dwell(&mut self) {
        self.wifi_up = None;
        self.wifi_down = None;
        self.cell_up = None;
    }
    fn cooldown(&self, now: u64) -> bool {
        self.last_switch
            .is_none_or(|v| now.saturating_sub(v) >= self.cfg.switch_cooldown_ms)
    }
    fn cell(&self, o: &LinkObservation<'_>) -> BearerState {
        if !o.cell_available {
            return BearerState::Offline;
        }
        if self.hard {
            BearerState::CellularCappedHard
        } else if o.cell_used_mb_month >= self.cfg.cellular_soft_cap_mb {
            BearerState::CellularCappedSoft
        } else {
            BearerState::CellularActive
        }
    }
    pub fn step(&mut self, o: &LinkObservation<'_>) -> BearerState {
        let now = o.now_boot_ms;
        self.current_roaming = o.cell_roaming;
        // Invalid or stale observations cannot establish a usable bearer or advance timers.
        let invalid_config = !self.cfg.wifi_connect_rssi_dbm.is_finite()
            || !self.cfg.wifi_disconnect_rssi_dbm.is_finite()
            || self.cfg.wifi_connect_rssi_dbm < self.cfg.wifi_disconnect_rssi_dbm
            || !self.cfg.cellular_soft_cap_mb.is_finite()
            || !self.cfg.cellular_hard_cap_mb.is_finite()
            || self.cfg.cellular_soft_cap_mb < 0.
            || self.cfg.cellular_hard_cap_mb < self.cfg.cellular_soft_cap_mb;
        if invalid_config
            || self.last_observation.is_some_and(|p| now < p)
            || !o.cell_used_mb_month.is_finite()
            || o.cell_used_mb_month < 0.
            || o.billing_cycle_id.is_empty()
        {
            self.reset_dwell();
            return self.transition(BearerState::Offline, now);
        }
        self.last_observation = Some(now);
        // A billing reset requires trusted time and a nonempty changed cycle identifier.
        if o.time_trusted && self.cycle != o.billing_cycle_id {
            self.cycle = o.billing_cycle_id.into();
            self.hard = false;
            self.reset_dwell();
            self.last_switch = None;
            self.state = BearerState::Offline;
        }
        if o.cell_used_mb_month >= self.cfg.cellular_hard_cap_mb {
            self.hard = true;
        }
        if o.kl30_state == Kl30State::LowVoltCutoff || !o.time_trusted {
            self.reset_dwell();
            return self.transition(BearerState::Offline, now);
        }
        // A verified Wi-Fi association is distinct from signal strength.
        let good = o.wifi_verified
            && o.wifi_rssi_dbm.is_finite()
            && o.wifi_rssi_dbm >= self.cfg.wifi_connect_rssi_dbm;
        let bad = !o.wifi_verified
            || !o.wifi_rssi_dbm.is_finite()
            || o.wifi_rssi_dbm < self.cfg.wifi_disconnect_rssi_dbm;
        if o.cell_available {
            self.cell_up.get_or_insert(now);
        } else {
            self.cell_up = None;
        }
        let cell_ready = self
            .cell_up
            .is_some_and(|t| now.saturating_sub(t) >= self.cfg.cell_up_hold_ms);
        if self.state == BearerState::WifiOffload {
            // Loss of verification means immediate stop; weak RSSI retains hysteresis.
            if !o.wifi_verified || !o.wifi_rssi_dbm.is_finite() {
                self.wifi_down = None;
                let next = if cell_ready {
                    self.cell(o)
                } else {
                    BearerState::Offline
                };
                return self.transition(next, now);
            }
            if bad {
                let since = *self.wifi_down.get_or_insert(now);
                if now.saturating_sub(since) >= self.cfg.wifi_down_hold_ms && self.cooldown(now) {
                    self.wifi_down = None;
                    let next = if cell_ready {
                        self.cell(o)
                    } else {
                        BearerState::Offline
                    };
                    return self.transition(next, now);
                }
            } else {
                self.wifi_down = None;
            }
            return self.state;
        }
        if good {
            let since = *self.wifi_up.get_or_insert(now);
            if now.saturating_sub(since) >= self.cfg.wifi_up_hold_ms && self.cooldown(now) {
                self.wifi_up = None;
                return self.transition(BearerState::WifiOffload, now);
            }
        } else {
            self.wifi_up = None;
        }
        let next = if cell_ready {
            self.cell(o)
        } else {
            BearerState::Offline
        };
        self.transition(next, now)
    }
    pub fn allowed_classes(&self, cell_roaming: bool, kl30_state: Kl30State) -> Vec<&'static str> {
        if kl30_state == Kl30State::LowVoltCutoff {
            return vec![];
        }
        let emergency = vec!["critical_dcas_sotif", "ota_transition", "security_audit"];
        match self.state {
            BearerState::Offline => vec![],
            BearerState::WifiOffload => vec![
                "audit_long",
                "critical_dcas_sotif",
                "medium_window",
                "ota_bundle",
                "ota_transition",
                "security_audit",
                "short_raw",
            ],
            BearerState::CellularActive if !cell_roaming && !self.current_roaming => vec![
                "critical_dcas_sotif",
                "medium_window",
                "ota_transition",
                "security_audit",
            ],
            BearerState::CellularActive | BearerState::CellularCappedSoft => emergency,
            BearerState::CellularCappedHard if self.cfg.allow_emergency_over_hard_cap => {
                vec!["critical_dcas_sotif", "security_audit"]
            }
            BearerState::CellularCappedHard => vec![],
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn obs(now: u64) -> LinkObservation<'static> {
        LinkObservation {
            now_boot_ms: now,
            kl30_state: Kl30State::Normal,
            time_trusted: true,
            wifi_verified: false,
            wifi_rssi_dbm: -100.,
            cell_available: true,
            cell_roaming: false,
            cell_used_mb_month: 3.,
            billing_cycle_id: "sample-cycle",
        }
    }
    #[test]
    fn dwell_and_interlock() {
        let mut a = BearerArbiter::new(ArbiterConfig::default());
        assert_eq!(a.step(&obs(0)), BearerState::Offline);
        assert_eq!(a.step(&obs(10000)), BearerState::CellularActive);
        let mut o = obs(10001);
        o.time_trusted = false;
        assert_eq!(a.step(&o), BearerState::Offline);
        assert!(a.allowed_classes(false, Kl30State::Normal).is_empty());
        assert_eq!(a.step(&obs(10002)), BearerState::Offline);
    }

    fn assert_new_cycle_dwell(a: &mut BearerArbiter) {
        let mut next = LinkObservation {
            billing_cycle_id: "next",
            ..obs(24_000)
        };
        assert_eq!(a.step(&next), BearerState::Offline);
        next.now_boot_ms = 33_999;
        assert_eq!(a.step(&next), BearerState::Offline);
        next.now_boot_ms = 34_000;
        assert_eq!(a.step(&next), BearerState::CellularActive);
    }

    #[test]
    fn cellular_dwell_includes_the_exact_threshold() {
        let mut a = BearerArbiter::new(ArbiterConfig::default());
        assert_new_cycle_dwell(&mut a);
    }

    #[test]
    fn hard_cap_latched_until_trusted_cycle() {
        let mut a = BearerArbiter::new(ArbiterConfig::default());
        assert_eq!(a.step(&obs(0)), BearerState::Offline);
        let mut o = obs(10000);
        o.cell_used_mb_month = 6000.;
        assert_eq!(a.step(&o), BearerState::CellularCappedHard);
        assert_eq!(a.step(&obs(11000)), BearerState::CellularCappedHard);
        o = obs(12000);
        o.billing_cycle_id = "next";
        o.time_trusted = false;
        assert_eq!(a.step(&o), BearerState::Offline);
        o = obs(13000);
        assert_eq!(a.step(&o), BearerState::Offline);
        assert_eq!(a.step(&obs(23000)), BearerState::CellularCappedHard);
        assert_new_cycle_dwell(&mut a);
    }

    #[test]
    fn unverified_wifi_cannot_forward() {
        let mut a = BearerArbiter::new(ArbiterConfig::default());
        let mut o = obs(0);
        o.cell_available = false;
        o.wifi_verified = true;
        o.wifi_rssi_dbm = -50.;
        a.step(&o);
        o.now_boot_ms = 5000;
        assert_eq!(a.step(&o), BearerState::WifiOffload);
        o.now_boot_ms = 5100;
        o.wifi_verified = false;
        assert_eq!(a.step(&o), BearerState::Offline);
    }
    #[test]
    fn time_regression_blocks() {
        let mut a = BearerArbiter::new(ArbiterConfig::default());
        a.step(&obs(100));
        a.step(&obs(10100));
        assert_eq!(a.step(&obs(10)), BearerState::Offline);
    }
}
