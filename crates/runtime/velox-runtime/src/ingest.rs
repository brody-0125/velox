//! Finite v1 preparation. The caller publishes only a fully prepared batch.
use crate::{io_error, Catalog, ReplayRecord};
use std::io;
use velox_shm_ipc::TracedCanonicalFrame;

pub(crate) fn prepare_v1(
    catalog: &Catalog,
    input: impl IntoIterator<Item = io::Result<ReplayRecord>>,
    nonce: u64,
    limit: usize,
    mut clock: impl FnMut() -> io::Result<u64>,
) -> io::Result<Vec<TracedCanonicalFrame>> {
    if nonce == 0 {
        return Err(io_error("zero boot nonce"));
    }
    // Validate the entire finite input before creating a shared-memory object.
    let mut records = Vec::new();
    for record in input {
        let r = record?;
        let (v, q) = catalog.normalize(r.signal_id, r.value, r.quality)?;
        if records.len() >= limit {
            return Err(io_error("record count exceeds limit"));
        }
        records.push((r.signal_id, v, q));
    }
    if records.is_empty() {
        return Err(io_error("empty replay"));
    }
    let mut frames = Vec::with_capacity(records.len());
    for (i, (id, value, quality)) in records.into_iter().enumerate() {
        let now = clock()?;
        let frame =
            TracedCanonicalFrame::new_root(nonce, (i + 1) as u64, now, id, value, quality, false)
                .map_err(io_error)?;
        frames.push(frame);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::jsonl;

    const MODEL: &str = include_str!("../../../../canonical_model/signals.yaml");
    const ROW: &str = r#"{"signal_id":105,"value":0,"quality":0}"#;

    #[test]
    fn no_clock_reads_until_the_whole_batch_passes() {
        let catalog = Catalog::from_yaml(MODEL).unwrap();
        let two = format!("{ROW}\n{ROW}");
        let bad = format!("{ROW}\n{{");
        for (input, nonce, limit) in [("", 1, 2), (ROW, 0, 2), (&two[..], 1, 1), (&bad[..], 1, 2)] {
            let result = prepare_v1(&catalog, jsonl(input.as_bytes()), nonce, limit, || {
                panic!("invalid input reached frame construction")
            });
            assert!(result.is_err());
        }
    }

    #[test]
    fn count_boundary_is_inclusive_and_clock_failure_returns_no_batch() {
        let catalog = Catalog::from_yaml(MODEL).unwrap();
        let bytes = format!("\n{ROW}\n\n{ROW}\n");
        let mut times = [10, 20].into_iter();
        let frames = prepare_v1(&catalog, jsonl(bytes.as_bytes()), 1, 2, || {
            Ok(times.next().unwrap())
        })
        .unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].ingest_boot_ns, 10);
        assert_eq!(frames[1].ingest_boot_ns, 20);
        assert_eq!(frames[1].frame_seq, 2);
        let mut times = [10].into_iter();
        let error = prepare_v1(&catalog, jsonl(bytes.as_bytes()), 1, 2, || {
            times.next().ok_or_else(|| io_error("clock unavailable"))
        })
        .unwrap_err();
        assert!(error.to_string().contains("clock unavailable"));
    }
}
