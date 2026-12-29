//! Train and benchmark a dictionary using synthetic canonical-event batches only.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf, time::Instant};
use velox_bridge::{
    EventPriority, GuardedBatch, GuardedTelemetryDispatcher, ZstdDictBatchCompressor,
};
fn next(x: &mut u64) -> u64 {
    *x ^= *x << 13;
    *x ^= *x >> 7;
    *x ^= *x << 17;
    *x
}
fn samples(seed: u64, count: usize) -> Vec<GuardedBatch> {
    let mut x = seed;
    (0..count)
        .map(|i| {
            let mut d = GuardedTelemetryDispatcher::new(16384, 500).unwrap();
            for j in 0..24 {
                let signal = [
                    "vehicle_speed_mps",
                    "steering_angle_rad",
                    "battery_pack_voltage_v",
                    "battery_cell_temp_max_c",
                ][(next(&mut x) % 4) as usize];
                let body = json!({"canon_signal":signal,"value":(next(&mut x)%20000)as f64/100.0,
                 "sequence":i*24+j,"quality":"OK","ingest_boot_ns":next(&mut x)%1000000000});
                let event = json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},
                "time":{"time_trusted":false,"ts_utc":null},
                "observation":body});
                d.enqueue(
                    "telemetry/fixture",
                    &velox_bridge::encode_envelope(&event).unwrap(),
                    EventPriority::NormalTelemetry,
                    0,
                )
                .unwrap();
            }
            let b = d.flush().unwrap();
            assert_eq!(b.count(), 24);
            assert!((4096..=16384).contains(&b.payload().len()));
            b
        })
        .collect()
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("usage: train_local_dictionary NEW_OUTPUT_DIR")?,
    );
    fs::create_dir(&dir)?;
    let train = samples(0x4b19a7, 1024);
    let holdout = samples(0x9381ad, 64);
    let material: Vec<_> = train.iter().map(|b| b.payload()).collect();
    let begin = Instant::now();
    let dictionary = zstd::dict::from_samples(&material, 32768)?;
    let training_ms = begin.elapsed().as_secs_f64() * 1000.;
    let id = zstd::zstd_safe::get_dict_id_from_dict(&dictionary)
        .ok_or("trained dictionary ID missing")?
        .get();
    let hash = format!("{:x}", Sha256::digest(&dictionary));
    let input_bytes: usize = holdout.iter().map(|b| b.payload().len()).sum();
    let mut rows = Vec::new();
    for level in 1..=3 {
        let mut baseline = zstd::bulk::Compressor::new(level)?;
        let mut trained = ZstdDictBatchCompressor::new(&dictionary, id, &hash, level, 16384)
            .map_err(|e| format!("{e:?}"))?;
        let mut plain_size = 0;
        let mut dict_size = 0;
        let (mut plain_ns, mut dict_ns) = (0u128, 0u128);
        for batch in &holdout {
            let t = Instant::now();
            let b = baseline.compress(batch.payload())?;
            plain_ns += t.elapsed().as_nanos();
            let t = Instant::now();
            let d = trained
                .compress_batch(batch)
                .map_err(|e| format!("{e:?}"))?;
            dict_ns += t.elapsed().as_nanos();
            plain_size += b.len();
            dict_size += d.payload().len();
            assert_eq!(
                zstd::bulk::decompress(&b, batch.payload().len())?,
                batch.payload()
            );
            assert_eq!(
                ZstdDictBatchCompressor::decode(&d, &dictionary, id, 16384)
                    .map_err(|e| format!("{e:?}"))?,
                batch.payload()
            );
        }
        rows.push(json!({"level":level,"baseline_compressed_bytes":plain_size,"dict_compressed_bytes":dict_size,
            "baseline_compress_ns":plain_ns,"dict_compress_ns":dict_ns,"verified_batches":holdout.len()}));
    }
    let report = json!({"scope":"synthetic_local_host","dictionary_bytes":dictionary.len(),"dict_id":id,"dict_sha256":hash,
        "training_seed":0x4b19a7,"holdout_seed":0x9381ad,"training_batches":train.len(),"holdout_batches":holdout.len(),
        "input_bytes":input_bytes,"training_ms":training_ms,"levels":rows});
    fs::write(dir.join("velox_replay.zdict"), dictionary)?;
    fs::write(
        dir.join("dictionary-metrics.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
