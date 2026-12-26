//! Durable, single-attempt HTTP outbox. One atomic file per ordered batch.
//! A response can retire plaintext only by replacing that same file with a
//! receipt. Cancellation and ambiguous I/O never authorize another send.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

const MAX_ENTRIES: usize = 4096;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryState {
    #[serde(rename = "delivery-unknown")]
    Unknown,
    #[serde(rename = "http-accepted")]
    Accepted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    delivery_id: String,
    endpoint_sha256: String,
    wire_sha256: String,
    count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRecord {
    pub id: String,
    pub endpoint_sha256: String,
    pub wire_sha256: String,
    pub count: usize,
    pub state: DeliveryState,
    pub path: PathBuf,
}

/// Opaque handle tied to a staged file. Dropping this leaves it unknown.
pub struct PendingDelivery {
    class: SpoolClass,
    binding: Binding,
    path: PathBuf,
}
impl PendingDelivery {
    pub fn id(&self) -> &str {
        &self.binding.delivery_id
    }
}

pub(super) fn prefix(class: SpoolClass) -> String {
    format!(".http-v1-{}-", class.file_name())
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP delivery journal")
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn batch_id(events: &[Value]) -> io::Result<String> {
    // Neither the URL, priority nor wire encoding creates a fresh observation.
    let mut hash = Sha256::new();
    hash.update(b"velox/http/ordered-events/v1\0");
    for event in events {
        hash.update(serde_json::to_vec(event)?);
        hash.update(b"\n");
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn receipt(binding: &Binding) -> io::Result<Value> {
    Ok(
        json!({"binding":binding, "delivery":DeliveryState::Accepted,
              "receipt_sha256":digest(&serde_json::to_vec(binding)?) }),
    )
}

fn unknown(binding: &Binding, index: usize, event: &Value) -> io::Result<Value> {
    let mut row = event.clone();
    let obj = row.as_object_mut().ok_or_else(invalid)?;
    if obj.len() != 2
        || !obj.get("key").is_some_and(Value::is_string)
        || !obj.get("event").is_some_and(Value::is_object)
    {
        return Err(invalid());
    }
    obj.insert("delivery".into(), json!(DeliveryState::Unknown));
    obj.insert("binding".into(), json!(binding));
    obj.insert("index".into(), json!(index));
    Ok(row)
}

impl PersistentTelemetryQueue {
    /// Requires the persistent store even when tmpfs is available. No network
    /// operation is safe if a restart could forget an outstanding attempt.
    pub fn stage_http(
        &mut self,
        class: SpoolClass,
        events: &[Value],
        endpoint: &[u8],
        wire: &[u8],
    ) -> io::Result<PendingDelivery> {
        if events.is_empty() || endpoint.is_empty() || wire.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let binding = Binding {
            delivery_id: batch_id(events)?,
            endpoint_sha256: digest(endpoint),
            wire_sha256: digest(wire),
            count: events.len(),
        };
        let rows = events
            .iter()
            .enumerate()
            .map(|(index, event)| unknown(&binding, index, event))
            .collect::<io::Result<Vec<_>>>()?;
        let bytes = encode_lines(&rows, self.policy.max_file_bytes)?;
        let dir = self.primary_dir.clone();
        ensure_dir(&dir)?;
        self.check_distinct()?;
        let _lock = lock_directory(&dir)?;
        for c in SpoolClass::ALL {
            let file = dir.join(format!("{}{}", prefix(c), binding.delivery_id));
            match file.symlink_metadata() {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "duplicate delivery",
                    ))
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
        }
        let mut total = bytes.len() as u64;
        let mut slots = 0;
        let name = prefix(class);
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with(&name) {
                if !entry.file_type()?.is_file() {
                    return Err(invalid());
                }
                slots += 1;
                total = total
                    .checked_add(entry.metadata()?.len())
                    .ok_or_else(no_space)?;
            }
        }
        let capacity = self
            .policy
            .max_file_bytes
            .saturating_mul(self.policy.max_rotated_files.saturating_add(1) as u64);
        if slots >= MAX_ENTRIES || total > capacity {
            return Err(no_space());
        }
        let path = dir.join(format!("{name}{}", binding.delivery_id));
        self.put(class, &dir, &path, &bytes, true)
            .map_err(|e| e.error)?;
        Ok(PendingDelivery {
            class,
            binding,
            path,
        })
    }

    /// Only call after verifying the endpoint response. A failed commit must
    /// be inspected via the ledger, never treated as permission to retry.
    pub fn acknowledge_http(&mut self, pending: PendingDelivery) -> io::Result<()> {
        let PendingDelivery {
            class,
            binding,
            path,
        } = pending;
        let dir = self.primary_dir.clone();
        let _lock = lock_directory(&dir)?;
        let (stored, state) = self.read_delivery(class, &path)?;
        if path.parent() != Some(dir.as_path())
            || binding != stored
            || state != DeliveryState::Unknown
        {
            return Err(invalid());
        }
        let bytes = encode_lines(&[receipt(&binding)?], self.policy.max_file_bytes)?;
        self.put(class, &dir, &path, &bytes, true)
            .map_err(|e| e.error)
    }

    /// Validate the retained data and return redacted reconciliation evidence.
    pub fn delivery_ledger(&self, class: SpoolClass) -> io::Result<Vec<DeliveryRecord>> {
        let mut records = Vec::new();
        if !self.primary_dir.try_exists()? {
            return Ok(records);
        }
        let name = prefix(class);
        for entry in fs::read_dir(&self.primary_dir)? {
            let entry = entry?;
            if !entry.file_name().to_string_lossy().starts_with(&name) {
                continue;
            }
            if records.len() >= MAX_ENTRIES {
                return Err(invalid());
            }
            let path = entry.path();
            let (binding, state) = self.read_delivery(class, &path)?;
            records.push(DeliveryRecord {
                id: binding.delivery_id,
                endpoint_sha256: binding.endpoint_sha256,
                wire_sha256: binding.wire_sha256,
                count: binding.count,
                state,
                path,
            });
        }
        records.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(records)
    }

    fn read_delivery(
        &self,
        class: SpoolClass,
        path: &Path,
    ) -> io::Result<(Binding, DeliveryState)> {
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() > self.policy.max_file_bytes {
            return Err(invalid());
        }
        let bytes = fs::read(path)?;
        let mut rows = bytes
            .strip_suffix(b"\n")
            .ok_or_else(invalid)?
            .split(|b| *b == b'\n')
            .map(serde_json::from_slice::<Value>)
            .collect::<Result<Vec<_>, _>>()?;
        if encode_lines(&rows, self.policy.max_file_bytes)? != bytes {
            return Err(invalid());
        }
        let first = rows.first().ok_or_else(invalid)?;
        let binding: Binding = serde_json::from_value(first["binding"].clone())?;
        let state: DeliveryState = serde_json::from_value(first["delivery"].clone())?;
        if binding.count == 0
            || path
                != self
                    .primary_dir
                    .join(format!("{}{}", prefix(class), binding.delivery_id))
            || [
                &binding.delivery_id,
                &binding.endpoint_sha256,
                &binding.wire_sha256,
            ]
            .iter()
            .any(|h| h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(invalid());
        }
        match state {
            DeliveryState::Accepted => {
                if rows.len() != 1 || *first != receipt(&binding)? {
                    return Err(invalid());
                }
            }
            DeliveryState::Unknown => {
                if rows.len() != binding.count {
                    return Err(invalid());
                }
                for (index, row) in rows.iter_mut().enumerate() {
                    let event = json!({"key":row["key"],"event":row["event"]});
                    if *row != unknown(&binding, index, &event)? {
                        return Err(invalid());
                    }
                    *row = event;
                }
                if batch_id(&rows)? != binding.delivery_id {
                    return Err(invalid());
                }
            }
        }
        Ok((binding, state))
    }
}
