//! Finite providers end at EOF. A clock read is never part of parsing.
use crate::{io_error, Catalog, ReplayRecord};
use std::io;
use velox_shm_ipc::TracedCanonicalFrame;

pub(crate) fn jsonl(bytes: &[u8]) -> impl Iterator<Item = io::Result<ReplayRecord>> + '_ {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).map_err(Into::into))
}

pub(crate) fn prepare(
    catalog: &Catalog,
    input: impl Iterator<Item = io::Result<ReplayRecord>>,
    nonce: u64,
    limit: usize,
    mut stamp: impl FnMut() -> io::Result<u64>,
) -> io::Result<Vec<TracedCanonicalFrame>> {
    if nonce == 0 {
        return Err(io_error("zero boot nonce"));
    }
    let mut records = Vec::new();
    for row in input {
        let row = row?;
        let (v, q) = catalog.normalize(row.signal_id, row.value, row.quality)?;
        if records.len() >= limit {
            return Err(io_error("record count exceeds limit"));
        }
        records.push((row.signal_id, v, q));
    }
    if records.is_empty() {
        return Err(io_error("empty replay"));
    }
    let mut frames = Vec::with_capacity(records.len());
    for (i, (id, value, quality)) in records.into_iter().enumerate() {
        let now = stamp()?;
        let frame =
            TracedCanonicalFrame::new_root(nonce, (i + 1) as u64, now, id, value, quality, false)
                .map_err(io_error)?;
        frames.push(frame);
    }
    Ok(frames)
}

// Physical fixture bindings are static and one-to-one. Input never selects an ID.
pub(crate) const WHEELS: [(&str, u32, &str); 4] = [
    ("front_left", 105, "wheel_speed_fl_mps"),
    ("front_right", 106, "wheel_speed_fr_mps"),
    ("rear_left", 107, "wheel_speed_rl_mps"),
    ("rear_right", 108, "wheel_speed_rr_mps"),
];

pub(crate) fn wheel(catalog: &Catalog, channel: &str, id: u32) -> io::Result<()> {
    let signal = catalog.signals.get(&id).ok_or(io_error("unknown wheel"))?;
    if catalog.registry_version != "1.1"
        || signal.unit != "m/s"
        || signal.value_type != "float64"
        || !WHEELS.contains(&(channel, id, signal.name.as_str()))
    {
        return Err(io_error("wheel binding mismatch"));
    }
    Ok(())
}

pub(crate) fn scaled(raw: i32, scale: i8) -> f64 {
    let factor = 10_f64.powi(i32::from(scale).abs());
    if scale < 0 {
        f64::from(raw) / factor
    } else {
        f64::from(raw) * factor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = include_str!("../../../../canonical_model/signals.yaml");

    #[test]
    fn preflight_never_spends_ttl_on_parsing() {
        let c = Catalog::from_yaml(MODEL).unwrap();
        let row = r#"{"signal_id":105,"value":12.5,"quality":0}"#;
        for (data, nonce, limit) in [
            (String::new(), 1, 1),
            (row.to_owned(), 0, 1),
            (format!("{row}\n{row}"), 1, 1),
            (format!("{row}\n{{"), 1, 2),
        ] {
            let result = prepare(&c, jsonl(data.as_bytes()), nonce, limit, || panic!());
            assert!(result.is_err());
        }
    }

    #[test]
    fn fixed_clock_wheel_fixture_matches_v1() {
        let c = Catalog::from_yaml(MODEL).unwrap();
        let mut lines = String::new();
        for (_, id, _) in WHEELS {
            lines.push_str(&format!("{{\"signal_id\":{id},\"value\":12.5,\"quality\":0}}\n"));
        }
        let legacy = prepare(&c, jsonl(lines.as_bytes()), 7, 4, || Ok(42)).unwrap();
        let sensor = WHEELS.into_iter().map(|(channel, id, _)| {
            wheel(&c, channel, id)?;
            Ok(ReplayRecord {
                signal_id: id,
                value: scaled(12500, -3),
                quality: 0,
            })
        });
        let physical = prepare(&c, sensor, 7, 4, || Ok(42)).unwrap();
        assert_eq!(legacy, physical);
        for (a, b) in legacy.iter().zip(&physical) {
            assert_eq!(c.local_record(a, 42, 0).unwrap(), c.local_record(b, 42, 0).unwrap());
        }
        assert!(wheel(&c, "GroundSpeed", 101).is_err());
        assert!(wheel(&c, "front_left", 106).is_err());
        assert_eq!(c.normalize(105, scaled(100001, -3), 0).unwrap(), (0.0, 2));
        let other = Catalog::from_yaml(&MODEL.replace("1.1", "1.2")).unwrap();
        assert!(wheel(&other, "front_left", 105).is_err());
    }
}
