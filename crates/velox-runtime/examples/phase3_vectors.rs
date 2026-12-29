//! Synthetic golden-vector runner covering the three contract boundaries.
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{json, Value};
use std::path::Path;

fn audit(case: &Value, dir: &Path) -> Result<(), velox_ota_audit::Error> {
    use velox_ota_audit::*;
    let signing = SigningKey::from_bytes(&[42; 32]); // public synthetic fixture only
    let key = TrustKey {
        id: "fixture".into(),
        key: signing.verifying_key(),
        status: match case["status"].as_str() {
            Some("active") => KeyStatus::Active,
            Some("retiring") => KeyStatus::Retiring,
            _ => KeyStatus::Revoked,
        },
        role: KeyRole::ReleaseEvidence,
        valid_from: 10,
        valid_until: 200,
    };
    let version = Version(1, 0, 0);
    let range = Range {
        min: version,
        max: version,
    };
    let runtime = Runtime {
        target: "replay".into(),
        base: version,
        canonical: version,
        registry: version,
        wasm: version,
    };
    let policy = Policy {
        max_compressed: 1024,
        max_decompressed: 1024,
        max_window_log: 20,
        trusted_utc: case["utc"].as_u64(),
    };
    let bytes = b"synthetic evidence";
    let compressed = zstd::bulk::compress(bytes, 1).map_err(|_| Error::Decode)?;
    let manifest = Manifest {
        schema: 1,
        key_id: "fixture".into(),
        module_id: "synthetic".into(),
        campaign: "test".into(),
        nonce: "one".into(),
        counter: case["counter"].as_u64().ok_or(Error::Invalid)?,
        expires_utc: case["exp"].as_u64().ok_or(Error::Invalid)?,
        compatibility: Compatibility {
            target: "replay".into(),
            base: range.clone(),
            canonical: range.clone(),
            registry: range.clone(),
            wasm: range,
        },
        compressed_sha256: digest(&compressed),
        decompressed_sha256: digest(bytes),
        decompressed_len: bytes.len(),
        dictionary: None,
    };
    let signature = signing.sign(&signed_bytes(&manifest)?).to_bytes();
    let evidence =
        verify(&manifest, &signature, &compressed, &key, &runtime, &policy)?.inspect()?;
    let ledger = AuditLedger::initialize(dir, case["previous"].as_u64().ok_or(Error::Invalid)?)?;
    ledger.record(&evidence)?;
    if case["repeat"].as_bool() == Some(true) {
        ledger.record(&evidence)?;
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 3 {
        return Err("usage: phase3_vectors CASES_JSON NEW_LEDGER_ROOT".into());
    }
    let cases: Vec<Value> = serde_json::from_slice(&velox_runtime::read_limited(
        Path::new(&args[1]),
        1024 * 1024,
    )?)?;
    let root = Path::new(&args[2]);
    std::fs::create_dir(root)?;
    let mut results = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let errors: Vec<String> = match c["mode"].as_str() {
            Some("canonical") => velox_canonical_validate::validate_canonical_model(&c["input"])
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|e| format!("{e:?}"))
                .collect(),
            Some("contracts") => velox_contracts::validate_cross_rules(&c["input"])
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|e| format!("{e:?}"))
                .collect(),
            Some("ota") => audit(&c["input"], &root.join(i.to_string()))
                .err()
                .into_iter()
                .map(|e| format!("{e:?}"))
                .collect(),
            _ => return Err("invalid case mode".into()),
        };
        results.push(json!({"id":c["id"],"ok":errors.is_empty(),"errors":errors}));
    }
    println!("{}", serde_json::to_string_pretty(&results)?);
    Ok(())
}
