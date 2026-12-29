//! Shared frame schema and bounded single-producer rings.
#![deny(unsafe_code)]
#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
#[allow(unsafe_code)]
pub mod posix_spmr;
#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
pub mod sealed;
pub mod spmr_ring;
pub mod traced_frame;
#[cfg(all(target_os = "linux", target_has_atomic = "64"))]
pub use posix_spmr::{PosixSpmrMapping, RebindReport};
pub use spmr_ring::{
    Consumer, ConsumerSlot, Producer, RingError, SpmrRing, MAX_CONSUMERS, SHM_MAGIC_SPMR,
};
pub use traced_frame::{FrameError, TracedCanonicalFrame};
