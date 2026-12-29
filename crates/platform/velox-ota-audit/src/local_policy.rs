//! Signed local read-only policy metadata. No runtime, install, or network hooks.
use super::{lock_file, persist_atomic, valid_id, Error, KeyRole, KeyStatus, TrustKey};
use ed25519_dalek::Signature;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

const DOMAIN: &[u8] = b"velox:offline-read-only-policy:v1\0";
const MAX_STATE: usize = 4096;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    LocalReadOnly,
    ReleaseEvidence,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditView {
    Summary,
    Detailed,
}

/// These fields are inert metadata; neither audit view executes commands or changes routes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub scope: Scope,
    pub audience: String,
    pub key_id: String,
    pub revision: u64,
    pub not_before_utc: u64,
    pub expires_utc: u64,
    pub audit_view: AuditView,
}

/// Inclusive uncertainty interval in Unix seconds, obtained independently of the manifest.
#[derive(Clone, Copy, Debug)]
pub struct TrustedTime {
    pub earliest_utc: u64,
    pub latest_utc: u64,
}

pub fn signed_bytes(manifest: &Manifest) -> Result<Vec<u8>, Error> {
    let mut bytes = DOMAIN.to_vec();
    bytes.extend(serde_json::to_vec(manifest).map_err(|_| Error::Invalid)?);
    Ok(bytes)
}

fn validate_shape(manifest: &Manifest) -> Result<(), Error> {
    if manifest.schema != 1
        || manifest.revision == 0
        || manifest.not_before_utc >= manifest.expires_utc
        || !valid_id(&manifest.audience)
        || !valid_id(&manifest.key_id)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

fn verify(
    manifest: &Manifest,
    sig: &[u8; 64],
    key: &TrustKey,
    audience: &str,
    time: Option<TrustedTime>,
    update: bool,
) -> Result<(), Error> {
    validate_shape(manifest)?;
    if manifest.scope != Scope::LocalReadOnly || manifest.audience != audience {
        return Err(Error::Incompatible);
    }
    if key.role != KeyRole::LocalPolicy || key.id != manifest.key_id {
        return Err(Error::WrongRole);
    }
    match key.status {
        KeyStatus::Revoked => return Err(Error::Revoked),
        KeyStatus::Retiring if update => return Err(Error::Retiring),
        _ => {}
    }
    let time = time.ok_or(Error::TimeUnknown)?;
    if time.earliest_utc > time.latest_utc {
        return Err(Error::TimeUnknown);
    }
    if time.earliest_utc < manifest.not_before_utc.max(key.valid_from)
        || time.latest_utc >= manifest.expires_utc.min(key.valid_until)
    {
        return Err(Error::Expired);
    }
    key.key
        .verify_strict(&signed_bytes(manifest)?, &Signature::from_bytes(sig))
        .map_err(|_| Error::Signature)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredPolicy {
    manifest: Manifest,
    signature: Vec<u8>,
}

impl StoredPolicy {
    fn signature(&self) -> Result<&[u8; 64], Error> {
        self.signature
            .as_slice()
            .try_into()
            .map_err(|_| Error::Ledger)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    schema: u32,
    audience: String,
    current: Option<StoredPolicy>,
}

/// One audience per owner-controlled directory. Open never reconstructs missing state.
pub struct Store {
    directory: PathBuf,
    audience: String,
}

impl Store {
    pub fn initialize(directory: &Path, audience: &str) -> Result<Self, Error> {
        let store = Self::new(directory, audience)?;
        fs::create_dir_all(directory).map_err(|_| Error::Io)?;
        let _lock = store.lock()?;
        match fs::symlink_metadata(store.path()) {
            Ok(_) => return Err(Error::Ledger),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::Io),
        }
        store.persist(&State {
            schema: 1,
            audience: audience.into(),
            current: None,
        })?;
        Ok(store)
    }

    pub fn open(directory: &Path, audience: &str) -> Result<Self, Error> {
        let store = Self::new(directory, audience)?;
        let _lock = store.lock()?;
        store.read()?;
        Ok(store)
    }

    /// Accept only a newer revision signed by an active local-policy key.
    pub fn apply(
        &self,
        manifest: &Manifest,
        signature: &[u8; 64],
        key: &TrustKey,
        time: Option<TrustedTime>,
    ) -> Result<(), Error> {
        let _lock = self.lock()?;
        let mut state = self.read()?;
        verify(manifest, signature, key, &self.audience, time, true)?;
        if let Some(current) = state.current.as_ref() {
            let ordering = manifest.revision.cmp(&current.manifest.revision);
            match ordering {
                std::cmp::Ordering::Equal => return Err(Error::Replay),
                std::cmp::Ordering::Less => return Err(Error::Rollback),
                std::cmp::Ordering::Greater => {}
            }
        }
        state.current = Some(StoredPolicy {
            manifest: manifest.clone(),
            signature: signature.to_vec(),
        });
        self.persist(&state)
    }

    /// Revalidate the stored manifest with current key status and trusted time before use.
    pub fn current(
        &self,
        key: &TrustKey,
        time: Option<TrustedTime>,
    ) -> Result<Option<Manifest>, Error> {
        let _lock = self.lock()?;
        let state = self.read()?;
        state
            .current
            .map(|policy| {
                verify(
                    &policy.manifest,
                    policy.signature()?,
                    key,
                    &self.audience,
                    time,
                    false,
                )?;
                Ok(policy.manifest)
            })
            .transpose()
    }

    fn new(directory: &Path, audience: &str) -> Result<Self, Error> {
        if !valid_id(audience) {
            return Err(Error::Invalid);
        }
        Ok(Self {
            directory: directory.into(),
            audience: audience.into(),
        })
    }

    fn path(&self) -> PathBuf {
        self.directory.join("local-policy.json")
    }

    fn lock(&self) -> Result<File, Error> {
        lock_file(&self.directory.join("local-policy.lock"))
    }

    fn read(&self) -> Result<State, Error> {
        let mut bytes = Vec::new();
        File::open(self.path())
            .map_err(|_| Error::Ledger)?
            .take(MAX_STATE as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Io)?;
        if bytes.len() > MAX_STATE {
            return Err(Error::Limit);
        }
        let state: State = serde_json::from_slice(&bytes).map_err(|_| Error::Ledger)?;
        if state.schema != 1 || state.audience != self.audience {
            return Err(Error::Ledger);
        }
        if let Some(policy) = state.current.as_ref() {
            validate_shape(&policy.manifest).map_err(|_| Error::Ledger)?;
            if policy.manifest.audience != self.audience
                || policy.manifest.scope != Scope::LocalReadOnly
            {
                return Err(Error::Ledger);
            }
            policy.signature()?;
        }
        Ok(state)
    }

    fn persist(&self, state: &State) -> Result<(), Error> {
        let bytes = serde_json::to_vec(state).map_err(|_| Error::Ledger)?;
        if bytes.len() > MAX_STATE {
            return Err(Error::Limit);
        }
        persist_atomic(
            &self.directory,
            &self.directory.join("local-policy.pending"),
            &self.path(),
            &bytes,
        )
    }
}

#[cfg(test)]
mod tests;
