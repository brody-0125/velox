//! Generate a synthetic local compiler fixture. Never trust this public test key
//! for any release, installable program, or deployed vehicle.
#[cfg(feature = "jit")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use ed25519_dalek::{Signer, SigningKey};
    use sha2::{Digest, Sha256};
    use velox_wasm_host::{
        aot::{CONFIG_ID, ENGINE_VERSION},
        AotManifest, PooledWasmHost,
    };
    let dir = std::path::PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("usage: build_replay_aot NEW_DIRECTORY")?,
    );
    std::fs::create_dir(&dir)?;
    let wasm = wat::parse_str(include_str!(
        "../../../../examples/sentinel_observation_score.wat"
    ))?;
    let bytes = PooledWasmHost::precompile_module(&wasm).map_err(velox_runtime::io_error)?;
    let m = AotManifest {
        revision: 1,
        compiler_version: ENGINE_VERSION.into(),
        target: AotManifest::host_target(),
        config_id: CONFIG_ID.into(),
        payload_sha256: Sha256::digest(&bytes).into(),
    };
    let key = SigningKey::from_bytes(&[73; 32]); // publicly known synthetic fixture only
    let sig = key.sign(&m.signing_bytes());
    let manifest = serde_json::json!({"revision":m.revision,"compiler_version":m.compiler_version,"target":m.target,
       "config_id":m.config_id,"payload_sha256":m.payload_sha256});
    std::fs::write(dir.join("test-only.cwasm"), bytes)?;
    std::fs::write(
        dir.join("test-only.manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    std::fs::write(dir.join("test-only.sig"), sig.to_bytes())?;
    std::fs::write(dir.join("test-only.pub"), key.verifying_key().to_bytes())?;
    Ok(())
}
#[cfg(not(feature = "jit"))]
fn main() {
    eprintln!("JIT/compiler feature is required for synthetic fixture generation");
    std::process::exit(2);
}
