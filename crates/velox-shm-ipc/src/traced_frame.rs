use velox_metrics_ns::OtelTraceContext;
#[repr(C, align(64))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TracedCanonicalFrame {
    pub otel: OtelTraceContext,
    pub frame_seq: u64,
    pub ingest_boot_ns: u64,
    pub signal_id: u32,
    pub quality: u8,
    pub time_trusted: u8,
    pub _reserved: [u8; 2],
    pub value: f64,
}
const _: () = {
    assert!(std::mem::size_of::<TracedCanonicalFrame>() == 64);
    assert!(std::mem::align_of::<TracedCanonicalFrame>() == 64);
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    InvalidTrace,
    InvalidQuality,
    InvalidTrust,
    InvalidValue,
    ReservedBytes,
}
impl TracedCanonicalFrame {
    pub fn new_root(
        boot_nonce: u64,
        frame_seq: u64,
        ingest_boot_ns: u64,
        signal_id: u32,
        value: f64,
        quality: u8,
        time_trusted: bool,
    ) -> Result<Self, FrameError> {
        let otel =
            OtelTraceContext::root(boot_nonce, frame_seq, 1).ok_or(FrameError::InvalidTrace)?;
        let f = Self {
            otel,
            frame_seq,
            ingest_boot_ns,
            signal_id,
            quality,
            time_trusted: u8::from(time_trusted),
            _reserved: [0; 2],
            value,
        };
        f.validate()?;
        Ok(f)
    }
    pub fn validate(&self) -> Result<(), FrameError> {
        if !self.otel.valid() {
            return Err(FrameError::InvalidTrace);
        }
        if self.quality > 2 {
            return Err(FrameError::InvalidQuality);
        }
        if self.time_trusted > 1 {
            return Err(FrameError::InvalidTrust);
        }
        if self._reserved != [0; 2] {
            return Err(FrameError::ReservedBytes);
        }
        if !self.value.is_finite() {
            return Err(FrameError::InvalidValue);
        }
        Ok(())
    }
    pub(crate) fn to_words(self) -> [u64; 8] {
        let first = u64::from_le_bytes(self.otel.trace_id[..8].try_into().unwrap());
        let second = u64::from_le_bytes(self.otel.trace_id[8..].try_into().unwrap());
        [
            first,
            second,
            u64::from_le_bytes(self.otel.span_id),
            u64::from_le_bytes(self.otel.parent_span_id),
            self.frame_seq,
            self.ingest_boot_ns,
            u64::from(self.signal_id)
                | (u64::from(self.quality) << 32)
                | (u64::from(self.time_trusted) << 40),
            self.value.to_bits(),
        ]
    }
    pub(crate) fn from_words(words: [u64; 8]) -> Result<Self, FrameError> {
        let mut trace_id = [0; 16];
        trace_id[..8].copy_from_slice(&words[0].to_le_bytes());
        trace_id[8..].copy_from_slice(&words[1].to_le_bytes());
        let m = words[6];
        let f = Self {
            otel: OtelTraceContext {
                trace_id,
                span_id: words[2].to_le_bytes(),
                parent_span_id: words[3].to_le_bytes(),
            },
            frame_seq: words[4],
            ingest_boot_ns: words[5],
            signal_id: m as u32,
            quality: (m >> 32) as u8,
            time_trusted: (m >> 40) as u8,
            _reserved: ((m >> 48) as u16).to_le_bytes(),
            value: f64::from_bits(words[7]),
        };
        f.validate()?;
        Ok(f)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words_roundtrip() {
        let f = TracedCanonicalFrame::new_root(1, 2, 3, 4, 5.5, 0, true).unwrap();
        assert_eq!(TracedCanonicalFrame::from_words(f.to_words()).unwrap(), f);
        assert!(TracedCanonicalFrame::new_root(1, 2, 3, 4, f64::NAN, 0, true).is_err());
    }
}
