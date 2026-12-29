//! A finite source yields one record or a read error per item. Only EOF ends it.
use crate::ReplayRecord;
use std::io;

/// Keep the existing strict schema and skip only zero-length lines.
pub(crate) fn jsonl(bytes: &[u8]) -> impl Iterator<Item = io::Result<ReplayRecord>> + '_ {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| Ok(serde_json::from_slice(line)?))
}
