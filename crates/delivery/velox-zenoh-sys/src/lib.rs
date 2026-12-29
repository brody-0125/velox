//! Native Zenoh-pico observation transport for a local runtime. A default build
//! never reports success without native transport. Non-loopback production
//! uplink needs a separate authenticated transport configuration.
use std::{io, net::SocketAddrV4, str::FromStr};
use velox_bridge::{CompressedBatch, EventPriority, GuardedEvent, TelemetrySink};

pub const MAX_PLAIN: usize = 1024;
pub const MAX_WIRE_BATCH: usize = 32768;
pub use velox_bridge::BATCH_SUBJECT;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    LocalEdge,
    RemoteOffload,
}
#[derive(Clone, Debug)]
pub struct Config {
    pub role: Role,
    pub locator: String,
    pub listen: bool,
    pub time_trusted: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    DuplicateDelivery,
    InvalidConfig,
    UntrustedTime,
    WrongRole,
    Blocked,
    Size,
    Dictionary,
    Decode,
    NativeUnavailable,
    Open,
    Native(i32),
}
fn key_literal(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 256
        && key.split('/').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}
pub fn validate_config(c: &Config) -> Result<(), Error> {
    let addr = c
        .locator
        .strip_prefix("tcp/")
        .and_then(|s| SocketAddrV4::from_str(s).ok())
        .ok_or(Error::InvalidConfig)?;
    if !addr.ip().is_loopback() || addr.port() == 0 || (c.role == Role::RemoteOffload && c.listen) {
        return Err(Error::InvalidConfig);
    }
    if c.role == Role::RemoteOffload && !c.time_trusted {
        return Err(Error::UntrustedTime);
    }
    Ok(())
}

#[cfg(feature = "ffi")]
#[allow(unsafe_code)]
mod native {
    use super::Error;
    use std::{
        ffi::{c_char, CString},
        ptr::NonNull,
    };
    #[repr(C)]
    struct Handle {
        _private: [u8; 0],
    }
    extern "C" {
        fn velox_open(locator: *const c_char, listen: u8) -> *mut Handle;
        fn velox_put(h: *mut Handle, key: *const c_char, payload: *const u8, len: usize) -> i32;
        fn velox_subscribe(h: *mut Handle, key: *const c_char) -> i32;
        fn velox_poll(h: *mut Handle, buffer: *mut u8, cap: usize, drops: *mut u64) -> i32;
        fn velox_close(h: *mut Handle);
    }
    pub struct Session(NonNull<Handle>);
    impl Session {
        pub fn open(locator: &str, listen: bool) -> Result<Self, Error> {
            let loc = CString::new(locator).map_err(|_| Error::InvalidConfig)?;
            // SAFETY: loc is NUL-terminated and live through velox_open.
            // The pinned zp_config_insert copies it into the native configuration.
            let h = unsafe { velox_open(loc.as_ptr(), u8::from(listen)) };
            NonNull::new(h).map(Self).ok_or(Error::Open)
        }
        pub fn put(&mut self, key: &str, payload: &[u8]) -> Result<(), Error> {
            let k = CString::new(key).map_err(|_| Error::InvalidConfig)?;
            // SAFETY: The handle, NUL-terminated key and payload live through the call.
            // The shim uses a borrowed key view and z_bytes_copy_from_buf copies
            // payload.len() bytes into owned storage before z_put.
            let rc =
                unsafe { velox_put(self.0.as_ptr(), k.as_ptr(), payload.as_ptr(), payload.len()) };
            if rc == 0 {
                Ok(())
            } else {
                Err(Error::Native(rc))
            }
        }
        pub fn subscribe(&mut self, key: &str) -> Result<(), Error> {
            let k = CString::new(key).map_err(|_| Error::InvalidConfig)?;
            // SAFETY: k backs the NUL-terminated key view until Zenoh copies it
            // for the subscription. The callback uses the stable C allocation
            // owned by this Session as its context.
            let rc = unsafe { velox_subscribe(self.0.as_ptr(), k.as_ptr()) };
            if rc == 0 {
                Ok(())
            } else {
                Err(Error::Native(rc))
            }
        }
        pub fn poll(&mut self) -> Result<(Option<Vec<u8>>, u64), Error> {
            let mut buffer = vec![0u8; super::MAX_WIRE_BATCH];
            let mut drops = 0;
            // SAFETY: Both outputs are exclusive for this call. velox_poll checks
            // capacity before copying. Under the same mutex, on_sample bounds the
            // stored length by V_RX_CAP. We check the return value before truncating.
            let n = unsafe {
                velox_poll(
                    self.0.as_ptr(),
                    buffer.as_mut_ptr(),
                    buffer.len(),
                    &mut drops,
                )
            };
            if n < 0 {
                return Err(Error::Native(n));
            }
            if n as usize > buffer.len() {
                return Err(Error::Size);
            }
            buffer.truncate(n as usize);
            Ok(((!buffer.is_empty()).then_some(buffer), drops))
        }
    }
    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: This Session is the sole owner of the non-null handle.
            // velox_close drops the subscriber and session before freeing it.
            // Zenoh shutdown must finish all callbacks using the handle first.
            unsafe { velox_close(self.0.as_ptr()) }
        }
    }
}

pub struct Session {
    role: Role,
    time_trusted: bool,
    #[cfg(feature = "ffi")]
    native: native::Session,
}
impl Session {
    pub fn open(c: &Config) -> Result<Self, Error> {
        validate_config(c)?;
        #[cfg(feature = "ffi")]
        {
            Ok(Self {
                role: c.role,
                time_trusted: c.time_trusted,
                native: native::Session::open(&c.locator, c.listen)?,
            })
        }
        #[cfg(not(feature = "ffi"))]
        {
            Err(Error::NativeUnavailable)
        }
    }
    /// The controller must refresh time trust from a current observation.
    pub fn set_time_trusted(&mut self, trusted: bool) {
        self.time_trusted = trusted;
    }
    fn remote_allowed(&self) -> Result<(), Error> {
        if self.role != Role::RemoteOffload {
            return Err(Error::WrongRole);
        }
        if !self.time_trusted {
            return Err(Error::UntrustedTime);
        }
        Ok(())
    }
    fn put(&mut self, key: &str, payload: &[u8]) -> Result<(), Error> {
        if !key_literal(key) {
            return Err(Error::Blocked);
        }
        #[cfg(feature = "ffi")]
        {
            self.native.put(key, payload)
        }
        #[cfg(not(feature = "ffi"))]
        {
            let _ = payload;
            Err(Error::NativeUnavailable)
        }
    }
    pub fn publish_local(&mut self, key: &str, payload: &[u8]) -> Result<(), Error> {
        if self.role != Role::LocalEdge {
            return Err(Error::WrongRole);
        }
        if !key.starts_with("velox/v1/canon/") {
            return Err(Error::Blocked);
        }
        if payload.is_empty() || payload.len() > MAX_PLAIN {
            return Err(Error::Size);
        }
        self.put(key, payload)
    }
    pub fn publish_remote(&mut self, key: &str, payload: &[u8]) -> Result<(), Error> {
        self.remote_allowed()?;
        let event = GuardedEvent::new(key, payload, EventPriority::NormalTelemetry)
            .map_err(|_| Error::Blocked)?;
        self.send_guarded(&event)
    }
    fn send_guarded(&mut self, event: &GuardedEvent) -> Result<(), Error> {
        self.remote_allowed()?;
        if !event.time_trusted() {
            return Err(Error::UntrustedTime);
        }
        if event.payload().len() > MAX_PLAIN {
            return Err(Error::Size);
        }
        self.put(event.key(), event.payload())
    }
    /// Native publication success is local library acceptance, not a sink ACK.
    pub fn publish_batch(&mut self, batch: &CompressedBatch) -> Result<(), Error> {
        self.remote_allowed()?;
        if !batch.time_trusted() {
            return Err(Error::UntrustedTime);
        }
        let n = u32::try_from(batch.original_len()).map_err(|_| Error::Size)?;
        let len = 76usize
            .checked_add(batch.payload().len())
            .ok_or(Error::Size)?;
        if len > MAX_WIRE_BATCH || n > 65536 {
            return Err(Error::Size);
        }
        let mut wire = Vec::with_capacity(len);
        wire.extend_from_slice(b"VZB1");
        wire.extend_from_slice(&batch.dict_id().to_be_bytes());
        wire.extend_from_slice(&n.to_be_bytes());
        wire.extend_from_slice(batch.dict_sha256().as_bytes());
        wire.extend_from_slice(batch.payload());
        if !batch.claim_delivery() {
            return Err(Error::DuplicateDelivery);
        }
        self.put(BATCH_SUBJECT, &wire)
    }
    pub fn subscribe_local(&mut self, key: &str) -> Result<(), Error> {
        if self.role != Role::LocalEdge {
            return Err(Error::WrongRole);
        }
        if !key_literal(key) {
            return Err(Error::Blocked);
        }
        #[cfg(feature = "ffi")]
        {
            self.native.subscribe(key)
        }
        #[cfg(not(feature = "ffi"))]
        {
            Err(Error::NativeUnavailable)
        }
    }
    /// One bounded receive slot. Losses are reported, not silently treated as absence.
    pub fn poll_local(&mut self) -> Result<(Option<Vec<u8>>, u64), Error> {
        if self.role != Role::LocalEdge {
            return Err(Error::WrongRole);
        }
        #[cfg(feature = "ffi")]
        {
            self.native.poll()
        }
        #[cfg(not(feature = "ffi"))]
        {
            Err(Error::NativeUnavailable)
        }
    }
}

/// Decode the bounded VZB1 wire representation. The caller
/// supplies the expected dictionary identity from its own configuration;
/// the wire header is not authentication or an end-to-end content signature.
pub fn decode_wire_batch(
    wire: &[u8],
    dictionary: &[u8],
    expected_id: u32,
    max_output: usize,
) -> Result<Vec<u8>, Error> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    if wire.len() <= 76 || wire.len() > MAX_WIRE_BATCH || max_output == 0 || max_output > 65536 {
        return Err(Error::Size);
    }
    if &wire[..4] != b"VZB1" {
        return Err(Error::Decode);
    }
    let id = u32::from_be_bytes(wire[4..8].try_into().unwrap());
    let n = u32::from_be_bytes(wire[8..12].try_into().unwrap()) as usize;
    if n == 0 || n > max_output {
        return Err(Error::Size);
    }
    if id == 0
        || id != expected_id
        || dictionary.is_empty()
        || dictionary.len() > 65536
        || format!("{:x}", Sha256::digest(dictionary)).as_bytes() != &wire[12..76]
    {
        return Err(Error::Dictionary);
    }
    if zstd::zstd_safe::get_dict_id_from_dict(dictionary).is_some_and(|actual| actual.get() != id) {
        return Err(Error::Dictionary);
    }
    let mut decoder = zstd::stream::read::Decoder::with_dictionary(&wire[76..], dictionary)
        .map_err(|_| Error::Decode)?;
    decoder.window_log_max(20).map_err(|_| Error::Decode)?;
    let mut output = Vec::with_capacity(n);
    decoder
        .take(n as u64 + 1)
        .read_to_end(&mut output)
        .map_err(|_| Error::Decode)?;
    if output.len() > n {
        return Err(Error::Size);
    }
    if output.len() != n {
        return Err(Error::Decode);
    }
    Ok(output)
}

fn io_error(e: Error) -> io::Error {
    io::Error::other(format!("{e:?}"))
}
impl TelemetrySink for Session {
    fn send_plain(&mut self, event: &GuardedEvent) -> io::Result<()> {
        self.send_guarded(event).map_err(io_error)
    }
    fn send_batch(&mut self, batch: &CompressedBatch) -> io::Result<()> {
        self.publish_batch(batch).map_err(io_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn conf(role: Role) -> Config {
        Config {
            role,
            locator: "tcp/127.0.0.1:17447".into(),
            listen: false,
            time_trusted: true,
        }
    }
    #[test]
    fn rejects_nonlocal_and_remote_listen_or_untrusted_clock() {
        let mut c = conf(Role::RemoteOffload);
        assert!(validate_config(&c).is_ok());
        c.time_trusted = false;
        assert_eq!(validate_config(&c), Err(Error::UntrustedTime));
        c.time_trusted = true;
        c.listen = true;
        assert_eq!(validate_config(&c), Err(Error::InvalidConfig));
        c.listen = false;
        c.locator = "tcp/0.0.0.0:17447".into();
        assert_eq!(validate_config(&c), Err(Error::InvalidConfig));
        c.locator = "tcp/127.0.0.1:17447;unsafe".into();
        assert_eq!(validate_config(&c), Err(Error::InvalidConfig));
    }
    #[test]
    fn bounded_wire_decoder_rejects_invalid_header_and_identity() {
        use sha2::{Digest, Sha256};
        let dict = b"sample local dictionary";
        let body = b"hello local observer";
        let compressed = zstd::bulk::Compressor::with_dictionary(1, dict)
            .unwrap()
            .compress(body)
            .unwrap();
        let mut wire = b"VZB1".to_vec();
        wire.extend_from_slice(&7u32.to_be_bytes());
        wire.extend_from_slice(&(body.len() as u32).to_be_bytes());
        wire.extend_from_slice(format!("{:x}", Sha256::digest(dict)).as_bytes());
        wire.extend_from_slice(&compressed);
        assert_eq!(decode_wire_batch(&wire, dict, 7, 1024).unwrap(), body);
        assert_eq!(
            decode_wire_batch(&wire, dict, 8, 1024),
            Err(Error::Dictionary)
        );
        assert_eq!(decode_wire_batch(&wire, dict, 7, 1), Err(Error::Size));
        wire[0] = 0;
        assert_eq!(decode_wire_batch(&wire, dict, 7, 1024), Err(Error::Decode));
    }
    #[cfg(not(feature = "ffi"))]
    #[test]
    fn no_native_means_no_success() {
        assert_eq!(
            Session::open(&conf(Role::LocalEdge)).err(),
            Some(Error::NativeUnavailable)
        );
    }
}
