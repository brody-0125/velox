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
    #[serde(rename = "clock-expired")]
    ClockExpired,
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
    response_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRecord {
    pub id: String,
    pub endpoint_sha256: String,
    pub wire_sha256: String,
    pub response_sha256: Option<String>,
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
    pub fn wire_sha256(&self) -> &str {
        &self.binding.wire_sha256
    }
    pub fn endpoint_sha256(&self) -> &str {
        &self.binding.endpoint_sha256
    }
    pub fn count(&self) -> usize {
        self.binding.count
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

fn retained(
    binding: &Binding,
    index: usize,
    event: &Value,
    state: DeliveryState,
) -> io::Result<Value> {
    let mut row = event.clone();
    let obj = row.as_object_mut().ok_or_else(invalid)?;
    if obj.len() != 2
        || !obj.get("key").is_some_and(Value::is_string)
        || !obj.get("event").is_some_and(Value::is_object)
    {
        return Err(invalid());
    }
    obj.insert("delivery".into(), json!(state));
    obj.insert("binding".into(), json!(binding));
    obj.insert(
        "binding_sha256".into(),
        json!(digest(&match state {
            // Maintain the checksum of existing v1 unknown records.
            DeliveryState::Unknown => serde_json::to_vec(binding)?,
            DeliveryState::ClockExpired => serde_json::to_vec(&(state, binding))?,
            DeliveryState::Accepted => return Err(invalid()),
        })),
    );
    obj.insert("index".into(), json!(index));
    Ok(row)
}

impl PersistentTelemetryQueue {
    /// Stages one ordered batch before an HTTP request.
    ///
    /// `Ok(Some(pending))` means the persistent journal records the batch as
    /// [unknown](DeliveryState::Unknown). Consume the handle with
    /// [`Self::expire_http_before_send`] if the clock authorization expires
    /// before sending, or [`Self::acknowledge_http`] after verifying the response.
    /// If the outcome is uncertain, drop the handle and leave the record unknown.
    ///
    /// `Ok(None)` means the fallback store retained the batch as `not-sent`.
    /// Do not send it, since a restart could erase the fallback record.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid input, an existing delivery ID, exceeded
    /// limits or a storage failure that prevents staging or fallback. Do not
    /// send on error. Check [`Self::delivery_ledger`] after an uncertain write.
    pub fn stage_http(
        &mut self,
        class: SpoolClass,
        events: &[Value],
        endpoint: &[u8],
        wire: &[u8],
    ) -> io::Result<Option<PendingDelivery>> {
        if events.is_empty() || endpoint.is_empty() || wire.is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let binding = Binding {
            delivery_id: batch_id(events)?,
            endpoint_sha256: digest(endpoint),
            wire_sha256: digest(wire),
            count: events.len(),
            response_sha256: None,
        };
        let mut rows = events
            .iter()
            .enumerate()
            .map(|(index, event)| retained(&binding, index, event, DeliveryState::Unknown))
            .collect::<io::Result<Vec<_>>>()?;
        let bytes = encode_lines(&rows, self.policy.max_file_bytes)?;
        let dir = self.primary_dir.clone();
        self.check_distinct()?;
        if ensure_dir(&dir).is_err() {
            return self.defer_http(class, &mut rows);
        }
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
        let usage = write_budget::scan_usage(
            &dir,
            class,
            write_budget::Scan::Stage {
                with_budget: self.budget.is_some(),
            },
        )?;
        let total = usage
            .journal
            .checked_add(bytes.len() as u64)
            .ok_or_else(no_space)?;
        let capacity = self
            .policy
            .max_file_bytes
            .saturating_mul(self.policy.max_rotated_files.saturating_add(1) as u64);
        if usage.slots >= MAX_ENTRIES || total > capacity {
            return Err(no_space());
        }
        if let Some(budget) = &mut self.budget {
            budget
                .admit_counted(class, bytes.len() as u64, usage.resident)
                .map_err(|failure| failure.error)?;
        }
        let path = dir.join(format!("{}{}", prefix(class), binding.delivery_id));
        if let Err(failure) = self.replace_admitted(class, &dir, &path, &bytes, true) {
            if failure.committed || failure.disallow_fallback {
                return Err(failure.error);
            }
            return self.defer_http(class, &mut rows);
        }
        Ok(Some(PendingDelivery {
            class,
            binding,
            path,
        }))
    }

    fn defer_http(
        &mut self,
        class: SpoolClass,
        rows: &mut [Value],
    ) -> io::Result<Option<PendingDelivery>> {
        for row in rows.iter_mut() {
            row["delivery"] = json!("not-sent");
        }
        self.fallback_active = true;
        self.append_records(class, rows, Some(true))?;
        Ok(None)
    }

    /// Consumes the pending handle and replaces the batch with a receipt.
    /// Call only after verifying the endpoint response.
    ///
    /// # Errors
    ///
    /// Returns an error if the digest is invalid, the journal no longer matches
    /// the handle or the receipt cannot be persisted. Check [`Self::delivery_ledger`]
    /// before reconciling the result. Never resend on a failed acknowledgement.
    pub fn acknowledge_http(
        &mut self,
        pending: PendingDelivery,
        response_sha256: String,
    ) -> io::Result<()> {
        if !is_digest(&response_sha256) {
            return Err(invalid());
        }
        self.finish_http(pending, Some(response_sha256))
    }

    /// Marks a staged batch as [expired](DeliveryState::ClockExpired) when
    /// clock authorization lapses before the first HTTP request. The journal
    /// retains the full payload and continues to block duplicate submissions.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal no longer matches the handle or the
    /// update cannot be persisted. Check [`Self::delivery_ledger`] for the
    /// recorded state. Do not send the batch.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::io;
    /// use velox_spool::{PendingDelivery, PersistentTelemetryQueue};
    ///
    /// fn expire_once(q: &mut PersistentTelemetryQueue, p: PendingDelivery) -> io::Result<()> {
    ///     q.expire_http_before_send(p)
    /// }
    /// ```
    ///
    /// The first call moves the handle, so a second call cannot reuse it (E0382).
    ///
    /// ```compile_fail
    /// use std::io;
    /// use velox_spool::{PendingDelivery, PersistentTelemetryQueue};
    ///
    /// fn expire_twice(q: &mut PersistentTelemetryQueue, p: PendingDelivery) -> io::Result<()> {
    ///     q.expire_http_before_send(p)?;
    ///     q.expire_http_before_send(p)
    /// }
    /// ```
    pub fn expire_http_before_send(&mut self, pending: PendingDelivery) -> io::Result<()> {
        self.finish_http(pending, None)
    }

    fn finish_http(
        &mut self,
        pending: PendingDelivery,
        response_sha256: Option<String>,
    ) -> io::Result<()> {
        let PendingDelivery {
            class,
            binding,
            path,
        } = pending;
        let dir = self.primary_dir.clone();
        let _lock = lock_directory(&dir)?;
        let (stored, state, events) = self.read_delivery(class, &path)?;
        if path.parent() != Some(dir.as_path())
            || binding != stored
            || state != DeliveryState::Unknown
        {
            return Err(invalid());
        }
        let rows = if response_sha256.is_some() {
            vec![receipt(&Binding {
                response_sha256,
                ..binding
            })?]
        } else {
            events
                .iter()
                .enumerate()
                .map(|(index, event)| retained(&binding, index, event, DeliveryState::ClockExpired))
                .collect::<io::Result<Vec<_>>>()?
        };
        let bytes = encode_lines(&rows, self.policy.max_file_bytes)?;
        self.put(class, &dir, &path, &bytes, true)
            .map_err(|e| e.error)
    }

    /// Validate the retained data and return redacted reconciliation evidence.
    pub fn delivery_ledger(&self, class: SpoolClass) -> io::Result<Vec<DeliveryRecord>> {
        let mut records = Vec::new();
        if !self.primary_dir.try_exists()? {
            return Ok(records);
        }
        check_directory(&self.primary_dir)?;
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
            let (binding, state, _) = self.read_delivery(class, &path)?;
            records.push(DeliveryRecord {
                id: binding.delivery_id,
                endpoint_sha256: binding.endpoint_sha256,
                wire_sha256: binding.wire_sha256,
                response_sha256: binding.response_sha256,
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
    ) -> io::Result<(Binding, DeliveryState, Vec<Value>)> {
        let metadata = checked_file(path)?;
        if metadata.len() > self.policy.max_file_bytes {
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
            .any(|h| !is_digest(h))
        {
            return Err(invalid());
        }
        match state {
            DeliveryState::Accepted => {
                if !binding.response_sha256.as_deref().is_some_and(is_digest)
                    || rows.len() != 1
                    || *first != receipt(&binding)?
                {
                    return Err(invalid());
                }
            }
            DeliveryState::Unknown | DeliveryState::ClockExpired => {
                if binding.response_sha256.is_some() || rows.len() != binding.count {
                    return Err(invalid());
                }
                for (index, row) in rows.iter_mut().enumerate() {
                    let event = json!({"key":row["key"],"event":row["event"]});
                    if *row != retained(&binding, index, &event, state)? {
                        return Err(invalid());
                    }
                    *row = event;
                }
                if batch_id(&rows)? != binding.delivery_id {
                    return Err(invalid());
                }
            }
        }
        Ok((binding, state, rows))
    }
}
fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
