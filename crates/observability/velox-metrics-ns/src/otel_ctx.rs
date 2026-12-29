#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OtelTraceContext {
    pub trace_id: [u8; 16],
    pub span_id: [u8; 8],
    pub parent_span_id: [u8; 8],
}
impl OtelTraceContext {
    pub const ROOT_PARENT: [u8; 8] = [0; 8];
    pub fn root(boot_nonce: u64, frame_seq: u64, span_id: u64) -> Option<Self> {
        if boot_nonce == 0 || span_id == 0 {
            return None;
        }
        let mut trace_id = [0u8; 16];
        trace_id[..8].copy_from_slice(&boot_nonce.to_be_bytes());
        trace_id[8..].copy_from_slice(&frame_seq.to_be_bytes());
        Some(Self {
            trace_id,
            span_id: span_id.to_be_bytes(),
            parent_span_id: Self::ROOT_PARENT,
        })
    }
    pub fn valid(&self) -> bool {
        self.trace_id != [0; 16] && self.span_id != [0; 8] && self.parent_span_id != self.span_id
    }
    pub fn child(&self, next: [u8; 8]) -> Option<Self> {
        if !self.valid() || next == [0; 8] || next == self.span_id {
            return None;
        }
        Some(Self {
            trace_id: self.trace_id,
            span_id: next,
            parent_span_id: self.span_id,
        })
    }
    pub fn to_hex_ids(&self) -> (String, String, Option<String>) {
        (
            hex(&self.trace_id),
            hex(&self.span_id),
            (self.parent_span_id != Self::ROOT_PARENT).then(|| hex(&self.parent_span_id)),
        )
    }
}
fn hex(data: &[u8]) -> String {
    const H: &[u8] = b"0123456789abcdef";
    let mut s = String::with_capacity(data.len() * 2);
    for &b in data {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 15) as usize] as char);
    }
    s
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn size_and_root_child() {
        assert_eq!(std::mem::size_of::<OtelTraceContext>(), 32);
        assert!(OtelTraceContext::root(0, 1, 1).is_none());
        let root = OtelTraceContext::root(1, 0, 1).unwrap();
        assert!(root.valid());
        let c = root.child(2u64.to_be_bytes()).unwrap();
        let (t, s, p) = c.to_hex_ids();
        assert_eq!(t.len(), 32);
        assert_eq!(s.len(), 16);
        assert_eq!(p.unwrap(), "0000000000000001");
    }
}
