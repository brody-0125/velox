#![forbid(unsafe_code)]

pub mod clock;
pub mod host_clock;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use velox_bearer_arbiter::{Kl30State, LinkObservation};

pub const MIN_VALID_UTC_SECS: u64 = 1_767_225_600;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeTrustState {
    Trusted,
    RtcOnly,
    Untrusted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalState {
    Normal,
    Throttle,
    CriticalCutoff,
    Unknown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSnapshot {
    pub boot_ms: u64,
    pub utc_secs: Option<u64>,
    pub trust_state: TimeTrustState,
    pub time_trusted: bool,
    pub suspend_count: Option<u64>,
    pub resumed_from_suspend: bool,
}
#[derive(Debug, Clone)]
pub struct OsAdapterPaths {
    pub kl30_voltage_uv_path: PathBuf,
    pub suspend_success_path: PathBuf,
    /// Legacy diagnostic setting. A file can never grant clock trust.
    pub timesync_marker_path: PathBuf,
    pub thermal_temp_mc_path: PathBuf,
    pub wifi_operstate_path: PathBuf,
    pub proc_net_wireless_path: PathBuf,
    pub wifi_iface: String,
    pub emmc_lifetime_path: PathBuf,
}
impl Default for OsAdapterPaths {
    fn default() -> Self {
        Self {
            kl30_voltage_uv_path: "/sys/class/power_supply/kl30/voltage_now".into(),
            suspend_success_path: "/sys/power/suspend_stats/success".into(),
            timesync_marker_path: "/run/systemd/timesync/synchronized".into(),
            thermal_temp_mc_path: "/sys/class/thermal/thermal_zone0/temp".into(),
            wifi_operstate_path: "/sys/class/net/wlan0/operstate".into(),
            proc_net_wireless_path: "/proc/net/wireless".into(),
            wifi_iface: "wlan0".into(),
            emmc_lifetime_path: "/sys/block/mmcblk0/device/life_time".into(),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsError {
    UnsupportedClock,
    ClockOverflow,
    MissingVoltage,
    MissingThermal,
    MissingStorageWear,
    UnverifiedWifi,
}
impl std::fmt::Display for OsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for OsError {}
pub struct Kl30Monitor {
    state: Kl30State,
    pending: Option<(Kl30State, u64)>,
    debounce_ms: u64,
    last: Option<u64>,
}
impl Kl30Monitor {
    pub fn new(debounce_ms: u64) -> Self {
        Self {
            state: Kl30State::Normal,
            pending: None,
            debounce_ms,
            last: None,
        }
    }
    pub fn update_mv(&mut self, mv: u32, now: u64) -> Kl30State {
        if self.last.is_some_and(|p| now < p) {
            self.state = Kl30State::LowVoltCutoff;
            self.pending = None;
            return self.state;
        }
        self.last = Some(now);
        let target = match self.state {
            Kl30State::Normal if mv <= 9000 => Kl30State::LowVoltCutoff,
            Kl30State::Normal if mv <= 10500 => Kl30State::BrownOut,
            Kl30State::BrownOut if mv <= 9000 => Kl30State::LowVoltCutoff,
            Kl30State::BrownOut if mv >= 11200 => Kl30State::Normal,
            Kl30State::LowVoltCutoff if mv >= 11200 => Kl30State::Normal,
            Kl30State::LowVoltCutoff if mv >= 9800 => Kl30State::BrownOut,
            _ => self.state,
        };
        if target == self.state {
            self.pending = None;
        } else if let Some((p, t)) = self.pending {
            if p == target && now.saturating_sub(t) >= self.debounce_ms {
                self.state = target;
                self.pending = None;
            } else if p != target {
                self.pending = Some((target, now));
            }
        } else if self.debounce_ms == 0 {
            self.state = target;
        } else {
            self.pending = Some((target, now));
        }
        self.state
    }
}
fn read_num<T: std::str::FromStr>(p: &Path) -> Option<T> {
    fs::read_to_string(p).ok()?.trim().parse().ok()
}
fn rssi(path: &Path, iface: &str) -> Option<f64> {
    let data = fs::read_to_string(path).ok()?;
    for line in data.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name.trim() == iface {
            let v = rest
                .split_whitespace()
                .nth(2)?
                .trim_end_matches('.')
                .parse::<f64>()
                .ok()?;
            return v.is_finite().then_some(v);
        }
    }
    None
}
pub struct VehicleOsAdapter {
    paths: OsAdapterPaths,
    kl30: Kl30Monitor,
    last_suspend: Option<u64>,
}
impl VehicleOsAdapter {
    pub fn new(paths: OsAdapterPaths, debounce: u64) -> Self {
        let last_suspend = read_num(&paths.suspend_success_path);
        Self {
            paths,
            kl30: Kl30Monitor::new(debounce),
            last_suspend,
        }
    }
    pub fn read_boottime_ms() -> Result<u64, OsError> {
        Self::read_boottime_ns().map(|ns| ns / 1_000_000)
    }
    pub fn read_boottime_ns() -> Result<u64, OsError> {
        #[cfg(target_os = "linux")]
        {
            let ts = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
            let sec = u64::try_from(ts.tv_sec).map_err(|_| OsError::ClockOverflow)?;
            let ns = u64::try_from(ts.tv_nsec).map_err(|_| OsError::ClockOverflow)?;
            sec.checked_mul(1_000_000_000)
                .and_then(|s| s.checked_add(ns))
                .ok_or(OsError::ClockOverflow)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(OsError::UnsupportedClock)
        }
    }
    pub fn sample_time(&mut self) -> Result<TimeSnapshot, OsError> {
        self.sample_with_evidence().map(|(snapshot, _)| snapshot)
    }
    pub fn sample_with_evidence(
        &mut self,
    ) -> Result<(TimeSnapshot, Option<host_clock::ClockEvidence>), OsError> {
        let evidence = host_clock::measure();
        let boot_ms = Self::read_boottime_ms()?;
        let utc = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs());
        let trusted = evidence.as_ref().is_some_and(|e| e.trusted_now());
        let snapshot = self.classify_time(
            boot_ms,
            utc,
            trusted,
            read_num(&self.paths.suspend_success_path),
        );
        Ok((snapshot, evidence))
    }
    /// Caller must provide a trusted sync observation; a marker alone is not a proof of clock accuracy.
    pub fn classify_time(
        &mut self,
        boot_ms: u64,
        utc: Option<u64>,
        sync_observed: bool,
        suspend: Option<u64>,
    ) -> TimeSnapshot {
        let resumed = self.last_suspend.zip(suspend).is_some_and(|(a, b)| b > a);
        if suspend.is_some() {
            self.last_suspend = suspend;
        }
        let trust = if !utc.is_some_and(|v| v >= MIN_VALID_UTC_SECS) {
            TimeTrustState::Untrusted
        } else if sync_observed && !resumed {
            TimeTrustState::Trusted
        } else {
            TimeTrustState::RtcOnly
        };
        TimeSnapshot {
            boot_ms,
            utc_secs: if trust == TimeTrustState::Trusted {
                utc
            } else {
                None
            },
            trust_state: trust,
            time_trusted: trust == TimeTrustState::Trusted,
            suspend_count: suspend,
            resumed_from_suspend: resumed,
        }
    }
    pub fn sample_kl30(&mut self, now: u64) -> Result<Kl30State, OsError> {
        let uv =
            read_num::<u64>(&self.paths.kl30_voltage_uv_path).ok_or(OsError::MissingVoltage)?;
        let mv = u32::try_from(uv / 1000).map_err(|_| OsError::MissingVoltage)?;
        Ok(self.kl30.update_mv(mv, now))
    }
    pub fn sample_thermal(&self) -> Result<ThermalState, OsError> {
        let t = read_num::<i64>(&self.paths.thermal_temp_mc_path).ok_or(OsError::MissingThermal)?;
        Ok(if t >= 95000 {
            ThermalState::CriticalCutoff
        } else if t >= 80000 {
            ThermalState::Throttle
        } else {
            ThermalState::Normal
        })
    }
    /// Link state and RSSI alone do not establish network authentication.
    pub fn sample_wifi(&self) -> Result<f64, OsError> {
        if !fs::read_to_string(&self.paths.wifi_operstate_path).is_ok_and(|s| s.trim() == "up") {
            return Err(OsError::UnverifiedWifi);
        }
        rssi(&self.paths.proc_net_wireless_path, &self.paths.wifi_iface)
            .ok_or(OsError::UnverifiedWifi)
    }
    pub fn is_storage_wear_critical(&self) -> Result<bool, OsError> {
        let raw = fs::read_to_string(&self.paths.emmc_lifetime_path)
            .map_err(|_| OsError::MissingStorageWear)?;
        let levels: Result<Vec<u8>, _> = raw
            .split_whitespace()
            .map(|s| u8::from_str_radix(s.trim_start_matches("0x"), 16))
            .collect();
        let levels = levels.map_err(|_| OsError::MissingStorageWear)?;
        if levels.is_empty() || levels.iter().any(|v| *v == 0 || *v > 0x0b) {
            return Err(OsError::MissingStorageWear);
        }
        Ok(levels.iter().any(|v| *v >= 9))
    }
    pub fn build_link_observation<'a>(
        &mut self,
        authenticated_wifi: bool,
        cell_available: bool,
        cell_roaming: bool,
        cell_used_mb_month: f64,
        billing_cycle_id: &'a str,
    ) -> Result<(TimeSnapshot, ThermalState, LinkObservation<'a>), OsError> {
        let time = self.sample_time()?;
        let kl30 = self.sample_kl30(time.boot_ms)?;
        let thermal = self.sample_thermal()?;
        let observed_wifi = self.sample_wifi().ok();
        let allowed = thermal != ThermalState::CriticalCutoff;
        Ok((
            time,
            thermal,
            LinkObservation {
                now_boot_ms: time.boot_ms,
                kl30_state: kl30,
                time_trusted: time.time_trusted,
                wifi_verified: allowed && authenticated_wifi && observed_wifi.is_some(),
                wifi_rssi_dbm: observed_wifi.unwrap_or(-100.),
                cell_available: allowed && cell_available,
                cell_roaming,
                cell_used_mb_month,
                billing_cycle_id,
            },
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn debounce_and_hysteresis() {
        let mut m = Kl30Monitor::new(500);
        assert_eq!(m.update_mv(8800, 1000), Kl30State::Normal);
        assert_eq!(m.update_mv(8800, 1499), Kl30State::Normal);
        assert_eq!(m.update_mv(8800, 1500), Kl30State::LowVoltCutoff);
        assert_eq!(m.update_mv(9500, 2500), Kl30State::LowVoltCutoff);
        m.update_mv(11400, 3000);
        assert_eq!(m.update_mv(11400, 3500), Kl30State::Normal);
    }
    #[test]
    fn trust_requires_sync_and_valid_epoch() {
        let mut a = VehicleOsAdapter::new(OsAdapterPaths::default(), 500);
        assert_eq!(a.classify_time(1, Some(1), true, Some(1)).utc_secs, None);
        let t = a.classify_time(2, Some(MIN_VALID_UTC_SECS), false, Some(2));
        assert!(t.resumed_from_suspend);
        assert_eq!(t.trust_state, TimeTrustState::RtcOnly);
        assert_eq!(t.utc_secs, None);
        assert!(
            a.classify_time(3, Some(MIN_VALID_UTC_SECS), true, Some(2))
                .time_trusted
        );
    }
    #[test]
    fn missing_sysfs_is_not_healthy() {
        let mut p = OsAdapterPaths::default();
        let root = std::env::temp_dir().join(format!("velox-missing-{}", std::process::id()));
        p.kl30_voltage_uv_path = root.join("voltage");
        p.thermal_temp_mc_path = root.join("thermal");
        p.emmc_lifetime_path = root.join("wear");
        let mut a = VehicleOsAdapter::new(p, 500);
        assert_eq!(a.sample_kl30(0), Err(OsError::MissingVoltage));
        assert_eq!(a.sample_thermal(), Err(OsError::MissingThermal));
        assert_eq!(
            a.is_storage_wear_critical(),
            Err(OsError::MissingStorageWear)
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn boottime_non_decreasing() {
        let a = VehicleOsAdapter::read_boottime_ms().unwrap();
        let b = VehicleOsAdapter::read_boottime_ms().unwrap();
        assert!(b >= a);
    }
}
