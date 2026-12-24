//! Optional shared-memory data plane for high-throughput terminal deltas
//! (docs/02 §5.6). Control traffic stays on the length-prefixed JSON IPC;
//! payloads are still UTF-8 JSON DTOs (`TerminalDelta`), only the transport is
//! replaced by a bounded single-producer/single-consumer ring in shared memory.
//!
//! - Windows: named `Local\...` file mapping with an owner-only DACL.
//! - Other platforms: compile-time stub returning [`DataPlaneError::Unsupported`]
//!   (clients/Core fall back to JSON IPC automatically).
//! - Correctness never depends on shared memory: attach/read failures degrade
//!   to JSON deltas + snapshot resync.

use std::sync::atomic::{AtomicU64, Ordering};

/// Magic in the shared segment header.
pub const SHM_MAGIC: u64 = 0x4454_5348_4D30_3031; // "DTSHM001"
/// Shared-memory layout version.
pub const SHM_VERSION: u32 = 1;
/// Default number of ring slots.
pub const DEFAULT_SLOT_COUNT: u32 = 32;
/// Default bytes per slot (includes the 16-byte slot header).
pub const DEFAULT_SLOT_SIZE: u32 = 64 * 1024;
/// Header size in bytes (8-byte aligned, contains atomic counters).
pub const HEADER_BYTES: usize = 256;
/// Slot header size in bytes (tag u64 + len u32 + reserved u32).
pub const SLOT_HEADER_BYTES: usize = 16;
/// Maximum accepted shared segment size (sanity limit for headers).
pub const MAX_SEGMENT_BYTES: usize = 16 * 1024 * 1024;

const OFF_MAGIC: usize = 0;
const OFF_VERSION: usize = 8;
const OFF_PID: usize = 12;
const OFF_SLOT_COUNT: usize = 16;
const OFF_SLOT_SIZE: usize = 20;
const OFF_WRITE_SEQ: usize = 24;
const OFF_READ_SEQ: usize = 32;
const OFF_DROPPED: usize = 40;

#[derive(Debug, thiserror::Error)]
pub enum DataPlaneError {
    #[error("shared-memory data plane is not supported on this platform")]
    Unsupported,
    #[error("shared-memory data plane I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("shared-memory segment is invalid: {0}")]
    Invalid(String),
}

/// Result of publishing one frame into the ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishOutcome {
    /// Written and published (caller may send the tiny notify event).
    Published,
    /// Ring is full / would overwrite an unread slot; caller must fall back.
    Full,
    /// Payload does not fit one slot; caller must fall back to JSON IPC.
    TooLarge,
}

/// Result of reading one frame from the ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// The frame has not been published yet.
    NotReady,
    /// The slot was overwritten or does not hold the requested seq.
    Gap,
}

/// Total mapping size for a ring layout.
pub fn segment_bytes(slot_count: u32, slot_size: u32) -> Option<usize> {
    if slot_count == 0 || slot_size <= SLOT_HEADER_BYTES as u32 {
        return None;
    }
    let slot_size = slot_size as usize;
    if slot_size % 8 != 0 {
        return None;
    }
    let total = HEADER_BYTES.checked_add((slot_count as usize).checked_mul(slot_size)?)?;
    (total <= MAX_SEGMENT_BYTES).then_some(total)
}

/// Header field accessors over a mapped region.
#[derive(Clone, Copy)]
struct Ring {
    base: *mut u8,
    slot_count: u32,
    slot_size: u32,
}

// The mapping is shared between exactly one writer (Core) and one reader
// (client); synchronization uses the atomic header counters below.
unsafe impl Send for Ring {}
unsafe impl Sync for Ring {}

impl Ring {
    unsafe fn init(&self, pid: u32) {
        self.store_u64(OFF_MAGIC, SHM_MAGIC);
        self.store_u32(OFF_VERSION, SHM_VERSION);
        self.store_u32(OFF_PID, pid);
        self.store_u32(OFF_SLOT_COUNT, self.slot_count);
        self.store_u32(OFF_SLOT_SIZE, self.slot_size);
        self.atomic(OFF_WRITE_SEQ).store(0, Ordering::Release);
        self.atomic(OFF_READ_SEQ).store(0, Ordering::Release);
        self.atomic(OFF_DROPPED).store(0, Ordering::Release);
    }

    unsafe fn check_header(&self) -> Result<(), DataPlaneError> {
        let magic = self.load_u64(OFF_MAGIC);
        if magic != SHM_MAGIC {
            return Err(DataPlaneError::Invalid("bad magic".into()));
        }
        let version = self.load_u32(OFF_VERSION);
        if version != SHM_VERSION {
            return Err(DataPlaneError::Invalid(format!(
                "unsupported shared-memory version {version}"
            )));
        }
        let slots = self.load_u32(OFF_SLOT_COUNT);
        let size = self.load_u32(OFF_SLOT_SIZE);
        if slots != self.slot_count || size != self.slot_size {
            return Err(DataPlaneError::Invalid("layout mismatch".into()));
        }
        Ok(())
    }

    unsafe fn store_u32(&self, off: usize, value: u32) {
        std::ptr::write_volatile(self.base.add(off) as *mut u32, value);
    }

    unsafe fn load_u32(&self, off: usize) -> u32 {
        std::ptr::read_volatile(self.base.add(off) as *const u32)
    }

    unsafe fn store_u64(&self, off: usize, value: u64) {
        std::ptr::write_volatile(self.base.add(off) as *mut u64, value);
    }

    unsafe fn load_u64(&self, off: usize) -> u64 {
        std::ptr::read_volatile(self.base.add(off) as *const u64)
    }

    unsafe fn atomic(&self, off: usize) -> &AtomicU64 {
        &*(self.base.add(off) as *const AtomicU64)
    }

    unsafe fn slot_base(&self, seq: u64) -> *mut u8 {
        let index = (seq % self.slot_count as u64) as usize;
        self.base
            .add(HEADER_BYTES + index * self.slot_size as usize)
    }

    /// Publish `payload` tagged with monotonic `seq`.
    unsafe fn publish(&self, seq: u64, payload: &[u8]) -> PublishOutcome {
        if seq == 0 {
            return PublishOutcome::Full;
        }
        let needed = SLOT_HEADER_BYTES + payload.len();
        if needed > self.slot_size as usize {
            return PublishOutcome::TooLarge;
        }
        let write_seq = self.atomic(OFF_WRITE_SEQ).load(Ordering::Acquire);
        if seq <= write_seq {
            return PublishOutcome::Full;
        }
        let mut read_seq = self.atomic(OFF_READ_SEQ).load(Ordering::Acquire);
        if write_seq == 0 {
            // First frame in this segment: session seqs are absolute and may
            // start far above 0 (attach on a long-running session), so anchor
            // the unread window just before the first published seq.
            read_seq = seq.saturating_sub(1);
            self.atomic(OFF_READ_SEQ).store(read_seq, Ordering::Release);
        }
        // Never overwrite a slot that may still be unread: unread seqs must
        // span fewer than `slot_count` distinct slots.
        if seq > read_seq.saturating_add(self.slot_count as u64) {
            self.atomic(OFF_DROPPED).fetch_add(1, Ordering::Relaxed);
            return PublishOutcome::Full;
        }
        let slot = self.slot_base(seq);
        std::ptr::write_volatile(slot as *mut u64, 0); // invalidate while writing
        std::ptr::write_volatile(slot.add(8) as *mut u32, payload.len() as u32);
        std::ptr::write_volatile(slot.add(12) as *mut u32, 0);
        std::ptr::copy_nonoverlapping(
            payload.as_ptr(),
            slot.add(SLOT_HEADER_BYTES),
            payload.len(),
        );
        std::ptr::write_volatile(slot as *mut u64, seq);
        self.atomic(OFF_WRITE_SEQ).store(seq, Ordering::Release);
        PublishOutcome::Published
    }

    /// Read the payload for `seq` and advance the reader position.
    unsafe fn read(&self, seq: u64) -> Result<Vec<u8>, ReadError> {
        if seq == 0 {
            return Err(ReadError::Gap);
        }
        let write_seq = self.atomic(OFF_WRITE_SEQ).load(Ordering::Acquire);
        if write_seq < seq {
            return Err(ReadError::NotReady);
        }
        let read_seq = self.atomic(OFF_READ_SEQ).load(Ordering::Acquire);
        if read_seq >= seq {
            return Err(ReadError::Gap);
        }
        let slot = self.slot_base(seq);
        let tag = std::ptr::read_volatile(slot as *const u64);
        if tag != seq {
            return Err(ReadError::Gap);
        }
        let len = std::ptr::read_volatile(slot.add(8) as *const u32) as usize;
        if SLOT_HEADER_BYTES + len > self.slot_size as usize {
            return Err(ReadError::Gap);
        }
        let mut payload = vec![0u8; len];
        std::ptr::copy_nonoverlapping(slot.add(SLOT_HEADER_BYTES), payload.as_mut_ptr(), len);
        // Writer cannot overwrite an unread slot; re-check the tag anyway.
        if std::ptr::read_volatile(slot as *const u64) != seq {
            return Err(ReadError::Gap);
        }
        let _ = self.atomic(OFF_READ_SEQ).fetch_max(seq, Ordering::Release);
        Ok(payload)
    }

    unsafe fn dropped(&self) -> u64 {
        self.atomic(OFF_DROPPED).load(Ordering::Relaxed)
    }
}

// ---------------------------------------------------------------------------
// Platform mapping
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod platform {
    use super::*;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
        MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    };

    const OWNER_ONLY_SDDL: &str = "D:P(A;;GA;;;OW)";

    pub(super) struct Mapping {
        handle: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
        len: usize,
    }

    unsafe impl Send for Mapping {}
    unsafe impl Sync for Mapping {}

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn owner_only_sd() -> Result<*mut core::ffi::c_void, DataPlaneError> {
        let sddl = wide(OWNER_ONLY_SDDL);
        let mut sd: *mut core::ffi::c_void = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(DataPlaneError::Io(std::io::Error::last_os_error()));
        }
        Ok(sd)
    }

    impl Mapping {
        pub(super) fn create(name: &str, len: usize) -> Result<Self, DataPlaneError> {
            let name_w = wide(name);
            let sd = owner_only_sd()?;
            let mut sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            };
            let handle = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    &mut sa,
                    PAGE_READWRITE,
                    (len >> 32) as u32,
                    (len & 0xffff_ffff) as u32,
                    name_w.as_ptr(),
                )
            };
            unsafe {
                LocalFree(sd as _);
            }
            if handle.is_null() {
                return Err(DataPlaneError::Io(std::io::Error::last_os_error()));
            }
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
            if view.Value.is_null() {
                let err = std::io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                return Err(DataPlaneError::Io(err));
            }
            Ok(Self { handle, view, len })
        }

        pub(super) fn open(name: &str, len: usize) -> Result<Self, DataPlaneError> {
            let name_w = wide(name);
            let handle = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, name_w.as_ptr()) };
            if handle.is_null() {
                return Err(DataPlaneError::Io(std::io::Error::last_os_error()));
            }
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, len) };
            if view.Value.is_null() {
                let err = std::io::Error::last_os_error();
                unsafe { CloseHandle(handle) };
                return Err(DataPlaneError::Io(err));
            }
            Ok(Self { handle, view, len })
        }

        pub(super) fn base(&self) -> *mut u8 {
            self.view.Value as *mut u8
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }
    }

    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                UnmapViewOfFile(self.view);
                CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) struct Mapping {
        len: usize,
    }

    impl Mapping {
        pub(super) fn create(_name: &str, _len: usize) -> Result<Self, DataPlaneError> {
            Err(DataPlaneError::Unsupported)
        }

        pub(super) fn open(_name: &str, _len: usize) -> Result<Self, DataPlaneError> {
            Err(DataPlaneError::Unsupported)
        }

        pub(super) fn base(&self) -> *mut u8 {
            std::ptr::null_mut()
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }
    }
}

use platform::Mapping;

/// Writer side (owned by Core) of one client-session shared segment.
pub struct ShmWriter {
    mapping: Mapping,
    ring: Ring,
}

impl ShmWriter {
    /// Create a new named segment and initialize its header (owner-only DACL
    /// on Windows).
    pub fn create(
        name: &str,
        pid: u32,
        slot_count: u32,
        slot_size: u32,
    ) -> Result<Self, DataPlaneError> {
        let total = segment_bytes(slot_count, slot_size)
            .ok_or_else(|| DataPlaneError::Invalid("invalid ring geometry".into()))?;
        let mapping = Mapping::create(name, total)?;
        let ring = Ring {
            base: mapping.base(),
            slot_count,
            slot_size,
        };
        unsafe {
            ring.init(pid);
        }
        Ok(Self { mapping, ring })
    }

    pub fn publish(&mut self, seq: u64, payload: &[u8]) -> PublishOutcome {
        unsafe { self.ring.publish(seq, payload) }
    }

    pub fn dropped(&self) -> u64 {
        unsafe { self.ring.dropped() }
    }

    pub fn mapped_bytes(&self) -> usize {
        self.mapping.len()
    }
}

/// Reader side (owned by a client) of one shared segment.
pub struct ShmReader {
    _mapping: Mapping,
    ring: Ring,
}

impl ShmReader {
    /// Open an existing named segment and validate its header/layout.
    pub fn open(
        name: &str,
        slot_count: u32,
        slot_size: u32,
    ) -> Result<Self, DataPlaneError> {
        let total = segment_bytes(slot_count, slot_size)
            .ok_or_else(|| DataPlaneError::Invalid("invalid ring geometry".into()))?;
        let mapping = Mapping::open(name, total)?;
        let ring = Ring {
            base: mapping.base(),
            slot_count,
            slot_size,
        };
        unsafe {
            ring.check_header()?;
        }
        Ok(Self {
            _mapping: mapping,
            ring,
        })
    }

    pub fn read(&mut self, seq: u64) -> Result<Vec<u8>, ReadError> {
        unsafe { self.ring.read(seq) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestRing {
        buffer: Vec<u64>,
        slot_count: u32,
        slot_size: u32,
    }

    impl TestRing {
        fn new(slot_count: u32, slot_size: u32) -> Self {
            let bytes = segment_bytes(slot_count, slot_size).unwrap();
            let mut buffer = vec![0u64; bytes / 8];
            let ring = Ring {
                base: buffer.as_mut_ptr() as *mut u8,
                slot_count,
                slot_size,
            };
            unsafe { ring.init(std::process::id()) };
            Self {
                buffer,
                slot_count,
                slot_size,
            }
        }

        fn ring(&self) -> Ring {
            Ring {
                base: self.buffer.as_ptr() as *mut u8,
                slot_count: self.slot_count,
                slot_size: self.slot_size,
            }
        }
    }

    #[test]
    fn geometry_validation() {
        assert!(segment_bytes(0, 4096).is_none());
        assert!(segment_bytes(4, 16).is_none());
        assert!(segment_bytes(4, 4097).is_none());
        assert_eq!(segment_bytes(2, 4096), Some(HEADER_BYTES + 2 * 4096));
        assert!(segment_bytes(1024, 64 * 1024).is_none());
    }

    #[test]
    fn ring_publish_read_in_order_and_full_backpressure() {
        let ring = TestRing::new(4, 64);
        let r = ring.ring();
        unsafe {
            r.check_header().unwrap();
            assert_eq!(r.read(1), Err(ReadError::NotReady));
            assert_eq!(r.publish(1, b"one"), PublishOutcome::Published);
            assert_eq!(r.publish(2, b"two"), PublishOutcome::Published);
            assert_eq!(r.read(1).unwrap(), b"one");
            assert_eq!(r.read(2).unwrap(), b"two");
            // Too large payload is rejected (caller falls back to JSON).
            assert_eq!(r.publish(3, &[0u8; 64]), PublishOutcome::TooLarge);
            // Advance 4 unread slots (seq 3..=6) from read_seq=2: seq 7 would
            // exceed read_seq + slot_count and must be rejected.
            for seq in 3..=6u64 {
                assert_eq!(r.publish(seq, b"ok"), PublishOutcome::Published, "seq {seq}");
            }
            assert_eq!(r.publish(7, b"overflow"), PublishOutcome::Full);
            assert_eq!(r.dropped(), 1);
            // Reading a slot that was not written yet reports NotReady.
            assert_eq!(r.read(8), Err(ReadError::NotReady));
        }
    }

    #[test]
    fn ring_detects_gap_when_reader_skips_or_seq_reused() {
        let ring = TestRing::new(2, 64);
        let r = ring.ring();
        unsafe {
            assert_eq!(r.publish(1, b"a"), PublishOutcome::Published);
            assert_eq!(r.publish(2, b"b"), PublishOutcome::Published);
            assert_eq!(r.read(2).unwrap(), b"b");
            // Duplicate read of an already-consumed seq is a gap.
            assert_eq!(r.read(2), Err(ReadError::Gap));
            // Writer can now reuse slot (3 % 2 == 1, slot of seq 1) because
            // read_seq advanced to 2.
            assert_eq!(r.publish(3, b"c"), PublishOutcome::Published);
            assert_eq!(r.read(3).unwrap(), b"c");
            // Slot for seq 1 now holds seq 3 -> reading stale seq 1 is a gap.
            assert_eq!(r.read(1), Err(ReadError::Gap));
        }
    }

    #[test]
    fn ring_first_publish_accepts_large_absolute_session_seq() {
        let ring = TestRing::new(4, 64);
        let r = ring.ring();
        unsafe {
            // Attach mid-session: first delta seq can be far beyond slot_count.
            assert_eq!(r.publish(1000, b"later"), PublishOutcome::Published);
            assert_eq!(r.read(1000).unwrap(), b"later");
            assert_eq!(r.publish(1001, b"next"), PublishOutcome::Published);
            assert_eq!(r.read(1001).unwrap(), b"next");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_named_mapping_roundtrip_between_handles() {
        let unique = format!(
            "Local\\dotterm-shm-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let mut writer = ShmWriter::create(&unique, std::process::id(), 4, 4096).unwrap();
        let mut reader = ShmReader::open(&unique, 4, 4096).unwrap();
        assert_eq!(writer.publish(1, b"hello-shm"), PublishOutcome::Published);
        assert_eq!(reader.read(1).unwrap(), b"hello-shm");
        assert_eq!(writer.publish(2, &[7u8; 4096]), PublishOutcome::TooLarge);
        drop(reader);
        drop(writer);
        // Opening after both handles were closed fails cleanly (stale segment
        // names cannot be reopened).
        assert!(ShmReader::open(&unique, 4, 4096).is_err());
    }
}
