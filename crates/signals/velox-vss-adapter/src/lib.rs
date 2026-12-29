//! Read-only, local projection of validated canonical observations. The external
//! VSS catalog and mappings never become fields in the canonical model.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use velox_canonical_validate::quality::{Quality, SignalLimits};
use velox_shm_ipc::TracedCanonicalFrame;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    InvalidModel,
    InvalidOverlay,
    InvalidFrame,
    ClockRegression,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub canon_signal: String,
    pub vss_path: String,
    pub vss_unit: String,
    pub scale: f64,
    pub offset: f64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overlay {
    pub overlay_version: String,
    pub vss_release: String,
    pub signal_registry_version: String,
    pub direction: String,
    pub mappings: Vec<Mapping>,
}

#[derive(Clone, Debug)]
struct Entry {
    mapping: Mapping,
    limits: SignalLimits,
    integer: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Datapoint {
    pub vss_path: String,
    pub value: Option<f64>,
    pub unit: String,
    pub quality: &'static str,
    pub ingest_boot_ns: u64,
    pub time_trusted: bool,
    pub frame_seq: u64,
    pub observed_overruns: u64,
}

pub struct Adapter {
    by_id: BTreeMap<u32, Entry>,
}

impl Adapter {
    pub fn load(canonical_yaml: &str, overlay_yaml: &str) -> Result<Self, Error> {
        let canonical = velox_canonical_validate::validate_yaml(canonical_yaml)
            .map_err(|_| Error::InvalidModel)?;
        let overlay: Overlay = velox_canonical_validate::parse_config_yaml(overlay_yaml)
            .map_err(|_| Error::InvalidOverlay)?;
        Self::new(&canonical, &overlay)
    }

    pub fn new(canonical: &Value, overlay: &Overlay) -> Result<Self, Error> {
        velox_canonical_validate::validate_canonical_model(canonical)
            .map_err(|_| Error::InvalidModel)?;
        if overlay.overlay_version != "1.0"
            || overlay.vss_release != "4.2"
            || overlay.direction != "canonical_to_vss_read_only"
            || overlay.mappings.is_empty()
            || overlay.signal_registry_version.is_empty()
            || canonical["signal_registry_version"].as_str()
                != Some(overlay.signal_registry_version.as_str())
        {
            return Err(Error::InvalidOverlay);
        }
        let signals = canonical["signals"].as_array().ok_or(Error::InvalidModel)?;
        let mut ids = BTreeSet::new();
        for signal in signals {
            let id = u32::try_from(signal["signal_id"].as_u64().ok_or(Error::InvalidModel)?)
                .map_err(|_| Error::InvalidModel)?;
            if id == 0 || !ids.insert(id) {
                return Err(Error::InvalidModel);
            }
        }
        let mut by_id = BTreeMap::new();
        let mut paths = BTreeSet::new();
        for m in &overlay.mappings {
            if !paths.insert(&m.vss_path) || !m.scale.is_finite() || !m.offset.is_finite() {
                return Err(Error::InvalidOverlay);
            }
            let s = signals
                .iter()
                .find(|s| s["canon_signal"].as_str() == Some(&m.canon_signal))
                .ok_or(Error::InvalidOverlay)?;
            let unit = s["unit"].as_str().ok_or(Error::InvalidModel)?;
            // Explicit allowlist from the VSS v4.2 sensor catalog. An arbitrary
            // Vehicle.* path may be an actuator or a differently defined sensor.
            let integer = match (
                m.canon_signal.as_str(),
                unit,
                m.vss_path.as_str(),
                m.vss_unit.as_str(),
            ) {
                ("vehicle_speed_mps", "m/s", "Vehicle.Speed", "km/h")
                    if m.scale == 3.6 && m.offset == 0.0 =>
                {
                    false
                }
                ("steering_angle_rad", "rad", "Vehicle.Chassis.SteeringWheel.Angle", "degrees")
                    if (m.scale - 180.0 / std::f64::consts::PI).abs() < 1e-6
                        && m.offset == 0.0
                        && s["positive_direction"].as_str() == Some("left")
                        && s["quantity"].as_str() == Some("steering_wheel_angle") =>
                {
                    true
                }
                _ => return Err(Error::InvalidOverlay),
            };
            let id = s["signal_id"].as_u64().unwrap() as u32;
            let limits = SignalLimits::from_definition(s).map_err(|_| Error::InvalidModel)?;
            if !matches!(s["value_type"].as_str(), Some("float32" | "float64")) {
                return Err(Error::InvalidModel);
            }
            if by_id
                .insert(
                    id,
                    Entry {
                        mapping: m.clone(),
                        limits,
                        integer,
                    },
                )
                .is_some()
            {
                return Err(Error::InvalidOverlay);
            }
        }
        Ok(Self { by_id })
    }

    /// Age here is since local ingestion, not sensor capture time. No UTC
    /// timestamp can be synthesized from a boot-clock frame.
    pub fn project(
        &self,
        frame: &TracedCanonicalFrame,
        now_boot_ns: u64,
        overruns: u64,
    ) -> Result<Option<Datapoint>, Error> {
        frame.validate().map_err(|_| Error::InvalidFrame)?;
        let Some(e) = self.by_id.get(&frame.signal_id) else {
            return Ok(None);
        };
        let (mut quality, _) = e
            .limits
            .evaluate(
                frame.value,
                frame.quality,
                frame.ingest_boot_ns,
                now_boot_ns,
            )
            .ok_or(Error::ClockRegression)?;
        let mut value = None;
        if quality == Quality::Ok {
            let v = frame.value * e.mapping.scale + e.mapping.offset;
            if v.is_finite()
                && (!e.integer || (v.round() >= i16::MIN as f64 && v.round() <= i16::MAX as f64))
            {
                value = Some(if e.integer { v.round() } else { v });
            } else {
                quality = Quality::Invalid;
            }
        }
        Ok(Some(Datapoint {
            vss_path: e.mapping.vss_path.clone(),
            value,
            unit: e.mapping.vss_unit.clone(),
            quality: quality.label(),
            ingest_boot_ns: frame.ingest_boot_ns,
            time_trusted: frame.time_trusted == 1,
            frame_seq: frame.frame_seq,
            observed_overruns: overruns,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const C: &str = include_str!("../../../../canonical_model/signals.yaml");
    const O: &str = include_str!("../../../../adapters/vss/canonical_to_vss.yaml");
    fn frame(id: u32, value: f64, q: u8) -> TracedCanonicalFrame {
        TracedCanonicalFrame::new_root(1, 2, 1000, id, value, q, false).unwrap()
    }
    #[test]
    fn converts_speed_and_steering() {
        let a = Adapter::load(C, O).unwrap();
        let p = a.project(&frame(101, 10.0, 0), 1000, 3).unwrap().unwrap();
        assert_eq!(p.value, Some(36.0));
        assert_eq!(p.quality, "OK");
        assert!(!p.time_trusted);
        assert_eq!(p.observed_overruns, 3);
        let s = a
            .project(&frame(102, std::f64::consts::PI / 2.0, 0), 1000, 0)
            .unwrap()
            .unwrap();
        assert_eq!(s.value, Some(90.0));
        assert_eq!(s.unit, "degrees");
        let j = serde_json::to_value(p).unwrap();
        assert!(j.get("timestamp_utc").is_none());
    }
    #[test]
    fn projection_checks_the_canonical_range_before_scaling() {
        let a = Adapter::load(C, O).unwrap();
        let at_ttl = 100_001_000;
        let upper = frame(101, 100.0, 0);
        let p = a.project(&upper, at_ttl, 0).unwrap().unwrap();
        assert_eq!(p.quality, "OK");
        assert_eq!(p.value, Some(360.0));
        let expired = a.project(&upper, at_ttl + 1, 0).unwrap().unwrap();
        assert_eq!(expired.quality, "STALE");
        assert_eq!(expired.value, None);
        let bad = frame(101, 101.0, 1);
        let invalid = a.project(&bad, at_ttl + 1, 0).unwrap().unwrap();
        assert_eq!(invalid.quality, "INVALID");
        assert_eq!(invalid.value, None);
    }
    #[test]
    fn stale_invalid_and_future_never_project_as_ok() {
        let a = Adapter::load(C, O).unwrap();
        for (f, now, quality) in [
            (frame(101, 20.0, 1), 1000, "STALE"),
            (frame(101, 20.0, 2), 1000, "INVALID"),
            (frame(101, 999.0, 0), 1000, "INVALID"),
            (frame(101, 20.0, 0), 100_001_001, "STALE"),
        ] {
            let p = a.project(&f, now, 0).unwrap().unwrap();
            assert_eq!(p.quality, quality);
            assert_eq!(p.value, None);
        }
        assert_eq!(
            a.project(&frame(101, 20.0, 0), 999, 0),
            Err(Error::ClockRegression)
        );
        assert!(a.project(&frame(999, 20.0, 0), 1000, 0).unwrap().is_none());
    }
    #[test]
    fn rejects_reverse_actuator_wrong_units_and_wrong_sign() {
        for overlay in [
            O.replace("canonical_to_vss_read_only", "reverse"),
            O.replace("Vehicle.Speed", "Vehicle.Chassis.SteeringWheel.Tilt"),
            O.replace("km/h", "m/s"),
            O.replace("degrees", "deg"),
        ] {
            assert!(Adapter::load(C, &overlay).is_err());
        }
        assert!(Adapter::load(
            &C.replace("positive_direction: left", "positive_direction: right"),
            O
        )
        .is_err());
        assert!(Adapter::load(&C.replace("signal_id: 102", "signal_id: 101"), O).is_err());
    }

    #[test]
    fn registry_and_overlay_reject_ambiguous_configuration() {
        let duplicate_mode = format!("transport_mode: listen_only\n{C}");
        let duplicate_mapping = O.replace("scale: 3.6", "scale: 3.6\n    scale: 3.6");
        let anchored = O.replace("Vehicle.Speed", "&path Vehicle.Speed");
        assert!(matches!(
            Adapter::load(&duplicate_mode, O),
            Err(Error::InvalidModel)
        ));
        for overlay in [duplicate_mapping, anchored, format!("{O}\n---\n{O}")] {
            assert!(matches!(
                Adapter::load(C, &overlay),
                Err(Error::InvalidOverlay)
            ));
        }
    }

    #[test]
    fn registry_and_overlay_versions_match_and_wheel_speeds_remain_unmapped() {
        let a = Adapter::load(C, O).unwrap();
        let mut old = velox_canonical_validate::validate_yaml(C).unwrap();
        old["signal_registry_version"] = serde_json::json!("1.0");
        old["signals"]
            .as_array_mut()
            .unwrap()
            .retain(|signal| signal["signal_id"].as_u64().unwrap() <= 105);
        let old_c = serde_json::to_string(&old).unwrap();
        let old_o = O.replace(
            "signal_registry_version: \"1.1\"",
            "signal_registry_version: \"1.0\"",
        );
        let old_a = Adapter::load(&old_c, &old_o).unwrap();
        for id in [101, 102] {
            let f = frame(id, 1.0, 0);
            assert_eq!(
                old_a.project(&f, 1000, 0).unwrap(),
                a.project(&f, 1000, 0).unwrap()
            );
        }
        for id in 105..=108 {
            assert_eq!(a.project(&frame(id, 10.0, 0), 1000, 0).unwrap(), None);
        }
        for (c, o) in [(C, old_o.as_str()), (old_c.as_str(), O)] {
            assert!(matches!(Adapter::load(c, o), Err(Error::InvalidOverlay)));
        }
    }
}
