//! Redacted local diagnostic. No identities, host names or wall-clock values.
use serde_json::json;
use velox_os_adapters::{host_clock::MAX_ERROR_NS, OsAdapterPaths, VehicleOsAdapter};

fn main() -> Result<(), velox_os_adapters::OsError> {
    let mut adapter = VehicleOsAdapter::new(OsAdapterPaths::default(), 0);
    let (snapshot, evidence) = adapter.sample_with_evidence()?;
    println!(
        "{}",
        json!({"method":"local_chronyd","evidence":evidence,"max_error_ns":MAX_ERROR_NS,"time_trusted":snapshot.time_trusted,
        "utc_released":snapshot.utc_secs.is_some()})
    );
    Ok(())
}
