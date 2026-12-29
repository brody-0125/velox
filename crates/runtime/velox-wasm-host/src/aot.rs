use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
pub const ENGINE_VERSION: &str = "51.0.2";
pub const CONFIG_ID: &str = "velox-sentinel-fuel-epoch-no-imports-v1";
pub const MAX_AOT_BYTES: usize = 64 * 1024 * 1024;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AotManifest {
    pub revision: u64,
    pub compiler_version: String,
    pub target: String,
    pub config_id: String,
    pub payload_sha256: [u8; 32],
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AotError {
    TooLarge,
    Mismatch,
    InvalidSignature,
}
impl AotManifest {
    pub fn host_target() -> String {
        format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS)
    }
    /// Canonical signing message. Strings are length-prefixed and the signature is domain-separated.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut out = b"VELOX-SENTINEL-AOT\0v1\0".to_vec();
        out.extend_from_slice(&self.revision.to_be_bytes());
        for s in [&self.compiler_version, &self.target, &self.config_id] {
            out.extend_from_slice(&(s.len() as u64).to_be_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        out.extend_from_slice(&self.payload_sha256);
        out
    }
}
/// Only this verifier can construct a verified artifact. The verification key
/// must come from an operator-managed trust root for the native AOT compiler.
pub struct VerifiedAot {
    bytes: Vec<u8>,
    revision: u64,
}
impl VerifiedAot {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
pub fn verify_aot(
    bytes: Vec<u8>,
    manifest: &AotManifest,
    signature: &Signature,
    trusted_compiler: &VerifyingKey,
) -> Result<VerifiedAot, AotError> {
    if bytes.len() > MAX_AOT_BYTES || bytes.is_empty() {
        return Err(AotError::TooLarge);
    }
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    if digest != manifest.payload_sha256
        || manifest.compiler_version != ENGINE_VERSION
        || manifest.target != AotManifest::host_target()
        || manifest.config_id != CONFIG_ID
        || manifest.revision == 0
    {
        return Err(AotError::Mismatch);
    }
    trusted_compiler
        .verify_strict(&manifest.signing_bytes(), signature)
        .map_err(|_| AotError::InvalidSignature)?;
    Ok(VerifiedAot {
        bytes,
        revision: manifest.revision,
    })
}
