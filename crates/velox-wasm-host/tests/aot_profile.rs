#![cfg(feature = "aot")]
use ed25519_dalek::{Signature, SigningKey};
use sha2::{Digest, Sha256};
use velox_wasm_host::aot::{CONFIG_ID, ENGINE_VERSION};
use velox_wasm_host::{verify_aot, AotManifest, PooledWasmHost, WasmLimits};

fn manifest(bytes: &[u8]) -> AotManifest {
    AotManifest {
        revision: 1,
        compiler_version: ENGINE_VERSION.into(),
        target: AotManifest::host_target(),
        config_id: CONFIG_ID.into(),
        payload_sha256: Sha256::digest(bytes).into(),
    }
}
#[cfg(feature = "jit")]
#[test]
#[ignore = "explicit cross-profile fixture generation"]
fn compile_signed_local_test_fixture() {
    use ed25519_dalek::Signer;
    let dir = std::path::PathBuf::from(
        std::env::var_os("VELOX_AOT_FIXTURE_DIR").expect("fixture directory"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let module=wat::parse_str("(module (func(export \"evaluate\")(param i32)(result i32) local.get 0 i32.const 7 i32.add))").unwrap();
    let bytes = PooledWasmHost::precompile_module(&module).unwrap();
    let key = SigningKey::from_bytes(&[73; 32]);
    let signature = key.sign(&manifest(&bytes).signing_bytes());
    std::fs::write(dir.join("test-only.cwasm"), &bytes).unwrap();
    std::fs::write(dir.join("test-only.sig"), signature.to_bytes()).unwrap();
}
#[test]
#[ignore = "explicit cross-profile fixture verification"]
fn load_signed_fixture_without_jit() {
    let dir = std::path::PathBuf::from(
        std::env::var_os("VELOX_AOT_FIXTURE_DIR").expect("fixture directory"),
    );
    let bytes = std::fs::read(dir.join("test-only.cwasm")).unwrap();
    let sig = Signature::from_slice(&std::fs::read(dir.join("test-only.sig")).unwrap()).unwrap();
    let key = SigningKey::from_bytes(&[73; 32]).verifying_key();
    let m = manifest(&bytes);
    let artifact = verify_aot(bytes, &m, &sig, &key).unwrap();
    let mut host = PooledWasmHost::from_verified_aot(&artifact, WasmLimits::default(), -1).unwrap();
    assert_eq!(host.evaluate_i32(35).value, 42);
}
