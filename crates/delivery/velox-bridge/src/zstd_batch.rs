use crate::GuardedBatch;
use sha2::{Digest, Sha256};
use std::{
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use zstd::bulk::{Compressor, Decompressor};
#[derive(Debug)]
pub enum CompressionError {
    InvalidDictionary,
    InvalidLevel,
    InitFailed(io::Error),
    CompressFailed(io::Error),
    InputTooLarge { len: usize, max: usize },
    DecodeFailed(io::Error),
    DictionaryMismatch,
    LengthMismatch,
}
#[derive(Debug, Clone)]
pub struct CompressedBatch {
    dict_id: u32,
    dict_sha256: String,
    original_len: usize,
    origin: Arc<AtomicBool>,
    time_trusted: bool,
    payload: Vec<u8>,
}
impl PartialEq for CompressedBatch {
    fn eq(&self, other: &Self) -> bool {
        self.dict_id == other.dict_id
            && self.dict_sha256 == other.dict_sha256
            && self.original_len == other.original_len
            && self.time_trusted == other.time_trusted
            && self.payload == other.payload
    }
}
impl Eq for CompressedBatch {}
impl CompressedBatch {
    /// A native submission and its HTTP equivalent share the flush's attempt.
    pub fn claim_delivery(&self) -> bool {
        !self.origin.swap(true, Ordering::AcqRel)
    }
    /// In-process provenance only. These facts are not added to the wire header.
    pub fn time_trusted(&self) -> bool {
        self.time_trusted
    }

    /// Only the original immutable batch or its clones can back this frame.
    /// Independent flushes may have identical data but distinct receipts.
    pub fn matches_batch(&self, batch: &GuardedBatch) -> bool {
        self.original_len == batch.payload().len() && Arc::ptr_eq(&self.origin, &batch.origin)
    }

    pub fn dict_id(&self) -> u32 {
        self.dict_id
    }
    pub fn dict_sha256(&self) -> &str {
        &self.dict_sha256
    }
    pub fn original_len(&self) -> usize {
        self.original_len
    }
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}
pub struct ZstdDictBatchCompressor {
    compressor: Compressor<'static>,
    dict_id: u32,
    dict_sha256: String,
    max_input_bytes: usize,
}
impl ZstdDictBatchCompressor {
    pub fn new(
        dictionary: &[u8],
        dict_id: u32,
        expected_sha256: &str,
        level: i32,
        max_input_bytes: usize,
    ) -> Result<Self, CompressionError> {
        let digest = format!("{:x}", Sha256::digest(dictionary));
        if dictionary.is_empty()
            || dict_id == 0
            || digest != expected_sha256
            || max_input_bytes == 0
        {
            return Err(CompressionError::InvalidDictionary);
        }
        if !(1..=3).contains(&level) {
            return Err(CompressionError::InvalidLevel);
        }
        let compressor =
            Compressor::with_dictionary(level, dictionary).map_err(CompressionError::InitFailed)?;
        Ok(Self {
            compressor,
            dict_id,
            dict_sha256: digest,
            max_input_bytes,
        })
    }
    pub fn compress_batch(
        &mut self,
        batch: &GuardedBatch,
    ) -> Result<CompressedBatch, CompressionError> {
        let input = batch.payload();
        if input.len() > self.max_input_bytes {
            return Err(CompressionError::InputTooLarge {
                len: input.len(),
                max: self.max_input_bytes,
            });
        }
        Ok(CompressedBatch {
            dict_id: self.dict_id,
            dict_sha256: self.dict_sha256.clone(),
            original_len: input.len(),
            origin: Arc::clone(&batch.origin),
            time_trusted: batch.time_trusted(),
            payload: self
                .compressor
                .compress(input)
                .map_err(CompressionError::CompressFailed)?,
        })
    }
    pub fn decode(
        batch: &CompressedBatch,
        dictionary: &[u8],
        dict_id: u32,
        max_output: usize,
    ) -> Result<Vec<u8>, CompressionError> {
        if dict_id != batch.dict_id
            || format!("{:x}", Sha256::digest(dictionary)) != batch.dict_sha256
        {
            return Err(CompressionError::DictionaryMismatch);
        }
        if batch.original_len > max_output {
            return Err(CompressionError::InputTooLarge {
                len: batch.original_len,
                max: max_output,
            });
        }
        let decoded = Decompressor::with_dictionary(dictionary)
            .map_err(CompressionError::InitFailed)?
            .decompress(&batch.payload, batch.original_len)
            .map_err(CompressionError::DecodeFailed)?;
        if decoded.len() != batch.original_len {
            return Err(CompressionError::LengthMismatch);
        }
        Ok(decoded)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventPriority, GuardedTelemetryDispatcher};
    use serde_json::json;
    #[test]
    fn origin_survives_cloning_but_distinguishes_repeated_observations() {
        let dictionary = b"telemetry";
        let hash = format!("{:x}", Sha256::digest(dictionary));
        let mut compressor = ZstdDictBatchCompressor::new(dictionary, 8, &hash, 1, 4096).unwrap();
        let payload = crate::encode_envelope(&json!({
            "transport_mode": "listen_only", "privacy": {"scrubbed": true},
            "time": {"time_trusted": true}
        }))
        .unwrap();
        let mut d = GuardedTelemetryDispatcher::new(4096, 500).unwrap();
        let mut observe = |now| {
            d.enqueue(
                "telemetry/speed",
                &payload,
                EventPriority::NormalTelemetry,
                now,
            )
            .unwrap();
            d.flush().unwrap()
        };
        let first = observe(1);
        let frame = compressor.compress_batch(&first).unwrap();
        let retained = first.clone();
        drop(first);
        let repeated = observe(2);
        let second_frame = compressor.compress_batch(&repeated).unwrap();
        assert_eq!(retained.payload(), repeated.payload());
        assert_eq!(frame.payload(), second_frame.payload());
        assert!(frame.clone().matches_batch(&retained));
        assert!(second_frame.matches_batch(&repeated));
        assert!(!frame.matches_batch(&repeated));
        assert!(!second_frame.matches_batch(&retained));
        assert!(frame.claim_delivery());
        assert!(!retained.claim_delivery());
        assert!(!frame.clone().claim_delivery());
        assert!(repeated.claim_delivery());
        assert!(!second_frame.claim_delivery());
    }

    #[test]
    fn dictionary_identity_and_bounded_roundtrip() {
        let dictionary=b"transport_mode listen_only privacy scrubbed telemetry signal checksum_sha256 time_trusted";
        let hash = format!("{:x}", Sha256::digest(dictionary));
        let mut c = ZstdDictBatchCompressor::new(dictionary, 8, &hash, 1, 16384).unwrap();
        let mut d = GuardedTelemetryDispatcher::new(16384, 500).unwrap();
        let p=crate::encode_envelope(&json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},"time":{"time_trusted":false}})).unwrap();
        d.enqueue("telemetry/speed", &p, EventPriority::NormalTelemetry, 0)
            .unwrap();
        let b = d.flush().unwrap();
        let compressed = c.compress_batch(&b).unwrap();
        assert!(compressed.matches_batch(&b));
        assert!(!compressed.time_trusted());
        d.enqueue("telemetry/other", &p, EventPriority::NormalTelemetry, 1)
            .unwrap();
        let different = d.flush().unwrap();
        assert_eq!(different.payload().len(), b.payload().len());
        assert!(!compressed.matches_batch(&different));
        assert_eq!(
            ZstdDictBatchCompressor::decode(&compressed, dictionary, 8, 16384).unwrap(),
            b.payload()
        );
        assert!(matches!(
            ZstdDictBatchCompressor::decode(&compressed, b"wrong", 8, 16384),
            Err(CompressionError::DictionaryMismatch)
        ));
        assert!(matches!(
            ZstdDictBatchCompressor::decode(&compressed, dictionary, 8, 1),
            Err(CompressionError::InputTooLarge { .. })
        ));
    }
}
