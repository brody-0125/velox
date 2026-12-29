//! Finite, offline observation runtime for Linux. No vehicle bus writer,
//! control API, or production update installer is part of this crate.
#[cfg(feature = "aot")]
use serde::Deserialize;
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};
#[cfg(any(feature = "jit", feature = "aot"))]
use velox_wasm_host::PooledWasmHost;

mod catalog;
mod observation;
mod replay_rule;
pub use catalog::{Catalog, ReplayRecord};
pub use observation::{observe, Observation};

pub mod subscription;

pub const MAX_CONFIG: usize = 1024 * 1024;
pub const MAX_REPLAY: usize = 16 * 1024 * 1024;

pub fn read_limited(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "input too large",
        ));
    }
    Ok(bytes)
}
pub fn io_error(e: impl std::fmt::Debug) -> io::Error {
    io::Error::other(format!("{e:?}"))
}

#[cfg(feature = "aot")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeManifest {
    revision: u64,
    compiler_version: String,
    target: String,
    config_id: String,
    payload_sha256: [u8; 32],
}

#[cfg(feature = "aot")]
pub fn load_aot(
    artifact: &Path,
    manifest: &Path,
    signature: &Path,
    trusted_key: &Path,
) -> io::Result<PooledWasmHost> {
    use ed25519_dalek::{Signature, VerifyingKey};
    use velox_wasm_host::{verify_aot, AotManifest, WasmLimits};
    let raw = read_limited(artifact, velox_wasm_host::aot::MAX_AOT_BYTES)?;
    let m: NativeManifest = serde_json::from_slice(&read_limited(manifest, MAX_CONFIG)?)?;
    let sig: [u8; 64] = read_limited(signature, 64)?
        .try_into()
        .map_err(|_| io_error("signature length"))?;
    let pk: [u8; 32] = read_limited(trusted_key, 32)?
        .try_into()
        .map_err(|_| io_error("key length"))?;
    let key = VerifyingKey::from_bytes(&pk).map_err(io_error)?;
    let manifest = AotManifest {
        revision: m.revision,
        compiler_version: m.compiler_version,
        target: m.target,
        config_id: m.config_id,
        payload_sha256: m.payload_sha256,
    };
    let v = verify_aot(raw, &manifest, &Signature::from_bytes(&sig), &key).map_err(io_error)?;
    PooledWasmHost::from_verified_aot(&v, WasmLimits::default(), -1).map_err(io_error)
}
#[cfg(feature = "jit")]
pub fn load_wasm(path: &Path) -> io::Result<PooledWasmHost> {
    PooledWasmHost::from_wasm_bytes(
        &read_limited(path, 4 * 1024 * 1024)?,
        velox_wasm_host::WasmLimits::default(),
        -1,
    )
    .map_err(io_error)
}

#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
pub mod cli;

pub mod lifecycle;

#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
mod ingest;
pub mod measurement;
#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
mod provider;
