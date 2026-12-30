//! Serial terminal adapter via `tokio-serial` (docs/05 §7).
//!
//! Implements [`rabby_session::TerminalIo`] so the Terminal Actor stays transport
//! agnostic. Serial ports have no child process: `read_bytes` streams chunks
//! until the device reports EOF / is unplugged, `write_bytes` forwards bytes
//! unchanged (byte-transparent; newline policy belongs to the session stream
//! middleware), `resize` is a no-op (serial has no window size) and `close`
//! releases the exclusive device handle idempotently.
//!
//! Binary/hex safety (docs/05 §7.3): reads and writes never pass through a
//! UTF-8 lossy conversion, so arbitrary bytes (e.g. `0xFF`) survive in both
//! directions. The terminal model performs display decoding only.

mod config;

use std::io;

use async_trait::async_trait;
use rabby_session::{TerminalIo, TransportStatus};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio_serial::SerialPortBuilderExt;

pub use config::{
    encode_outgoing, DataBits, FlowControl, Parity, SerialEncoding, SerialSpawnSpec, StopBits,
    DEFAULT_DATA_BITS, DEFAULT_ENCODING, DEFAULT_FLOW_CONTROL, DEFAULT_PARITY, DEFAULT_STOP_BITS,
};

/// Read buffer size for a single serial chunk.
const READ_BUF_SIZE: usize = 4096;

/// Errors produced while preparing or opening a serial session.
#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("Profile has no serial connection")]
    NotSerial,
    #[error("invalid serial configuration: {0}")]
    Config(String),
    #[error("failed to open serial device '{device}': {detail}")]
    Open {
        device: String,
        detail: String,
        /// True for transient share/access errors (e.g. Windows driver still
        /// releasing the COM port right after a session close); Core retries
        /// only these errors briefly before surfacing the failure.
        retryable: bool,
    },
}

impl AdapterError {
    /// Stable RPC error code surfaced by `apps/core` (`session.open`).
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotSerial | Self::Config(_) => "serial_config_error",
            Self::Open { .. } => "serial_open_failed",
        }
    }

    /// Whether opening should be retried after a short delay.
    pub fn is_retryable_open(&self) -> bool {
        matches!(self, Self::Open { retryable: true, .. })
    }
}

/// Classify a serial open error as a transient device contention failure.
///
/// Windows commonly reports `ERROR_ACCESS_DENIED` (5) or
/// `ERROR_SHARING_VIOLATION` (32) for a few milliseconds while the previous
/// COM handle is being torn down by the driver. Messages are matched in
/// normalized form because `serialport` loses the raw OS code and Windows
/// localizes the description text.
fn is_transient_open_error(err: &tokio_serial::Error) -> bool {
    if matches!(
        err.kind,
        tokio_serial::ErrorKind::Io(
            io::ErrorKind::PermissionDenied
                | io::ErrorKind::WouldBlock
                | io::ErrorKind::TimedOut
                | io::ErrorKind::Interrupted
        )
    ) {
        return true;
    }
    let detail = err.to_string().to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "access is denied",
        "os error 5)",
        "os error 32)",
        "os error 33)",
        "being used by another process",
        "sharing violation",
        "resource busy",
        "device or resource busy",
        "拒绝访问",
        "另一个程序正在使用此文件",
        "占用",
    ];
    MARKERS.iter().any(|marker| detail.contains(marker))
}

/// Object-safe bundle of the async stream traits used by the adapter.
trait SerialStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> SerialStream for T {}

/// Serial adapter implementing [`TerminalIo`].
pub struct SerialAdapter {
    stream: Option<Box<dyn SerialStream>>,
    slow_send: bool,
    closed: bool,
    status: TransportStatus,
}

impl SerialAdapter {
    /// Open and configure a serial device from a resolved Profile spec.
    ///
    /// `open_native_async` uses the non-blocking OS handle owned by Tokio's
    /// reactor, so it does not block the async runtime.
    pub fn open(spec: &SerialSpawnSpec) -> Result<Self, AdapterError> {
        if matches!(spec.parity, Parity::Mark | Parity::Space) && !cfg!(windows) {
            return Err(AdapterError::Config(
                "parity mark/space is only supported on Windows".into(),
            ));
        }
        let builder = tokio_serial::new(&spec.device, spec.baud_rate)
            .data_bits(to_tokio_data_bits(spec.data_bits))
            .parity(to_tokio_parity(spec.parity))
            .stop_bits(to_tokio_stop_bits(spec.stop_bits))
            .flow_control(to_tokio_flow_control(spec.flow_control));
        let stream = builder.open_native_async().map_err(|e| AdapterError::Open {
            device: spec.device.clone(),
            detail: e.to_string(),
            retryable: is_transient_open_error(&e),
        })?;
        #[cfg(windows)]
        apply_windows_line_settings(&stream, spec)?;
        Ok(Self::from_stream(stream, spec))
    }

    fn from_stream<S>(stream: S, spec: &SerialSpawnSpec) -> Self
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        Self {
            stream: Some(Box::new(stream)),
            slow_send: spec.slow_send,
            closed: false,
            status: TransportStatus::Connected,
        }
    }

    /// Whether a device handle is currently held.
    pub fn is_open(&self) -> bool {
        self.stream.is_some() && !self.closed
    }
}

fn to_tokio_data_bits(bits: DataBits) -> tokio_serial::DataBits {
    match bits {
        DataBits::Five => tokio_serial::DataBits::Five,
        DataBits::Six => tokio_serial::DataBits::Six,
        DataBits::Seven => tokio_serial::DataBits::Seven,
        DataBits::Eight => tokio_serial::DataBits::Eight,
    }
}

fn to_tokio_parity(parity: Parity) -> tokio_serial::Parity {
    match parity {
        Parity::None | Parity::Mark | Parity::Space => tokio_serial::Parity::None,
        Parity::Odd => tokio_serial::Parity::Odd,
        Parity::Even => tokio_serial::Parity::Even,
    }
}

/// Apply parity modes and XON/XOFF switches that `tokio-serial`/`serialport`
/// cannot express (Mark/Space parity, individual XON/XOFF/Xany bits) through
/// the Windows DCB directly.
#[cfg(windows)]
fn apply_windows_line_settings(
    stream: &tokio_serial::SerialStream,
    spec: &SerialSpawnSpec,
) -> Result<(), AdapterError> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Devices::Communication::{
        GetCommState, SetCommState, DCB, EVENPARITY, MARKPARITY, NOPARITY, ODDPARITY, SPACEPARITY,
    };

    let handle = stream.as_raw_handle() as _;
    let mut dcb: DCB = unsafe { std::mem::zeroed() };
    dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
    if unsafe { GetCommState(handle, &mut dcb) } == 0 {
        return Err(AdapterError::Config(format!(
            "failed to read serial port settings: {}",
            io::Error::last_os_error()
        )));
    }
    dcb.Parity = match spec.parity {
        Parity::None => NOPARITY,
        Parity::Odd => ODDPARITY,
        Parity::Even => EVENPARITY,
        Parity::Mark => MARKPARITY,
        Parity::Space => SPACEPARITY,
    };
    let mut bits = dcb._bitfield;
    // bit 1: fParity; bit 7: fTXContinueOnXoff; bit 8: fOutX; bit 9: fInX.
    bits = if !matches!(spec.parity, Parity::None) {
        bits | (1 << 1)
    } else {
        bits & !(1 << 1)
    };
    let out_x = spec.xon || spec.xoff || matches!(spec.flow_control, FlowControl::Software);
    let in_x = spec.xoff || matches!(spec.flow_control, FlowControl::Software);
    bits = if out_x { bits | (1 << 8) } else { bits & !(1 << 8) };
    bits = if in_x { bits | (1 << 9) } else { bits & !(1 << 9) };
    bits = if spec.xany { bits | (1 << 7) } else { bits & !(1 << 7) };
    dcb._bitfield = bits;
    if unsafe { SetCommState(handle, &dcb) } == 0 {
        return Err(AdapterError::Config(format!(
            "failed to apply serial port parity/flow settings: {}",
            io::Error::last_os_error()
        )));
    }
    Ok(())
}

fn to_tokio_stop_bits(stop: StopBits) -> tokio_serial::StopBits {
    match stop {
        StopBits::One => tokio_serial::StopBits::One,
        StopBits::Two => tokio_serial::StopBits::Two,
    }
}

fn to_tokio_flow_control(flow: FlowControl) -> tokio_serial::FlowControl {
    match flow {
        FlowControl::None => tokio_serial::FlowControl::None,
        FlowControl::Software => tokio_serial::FlowControl::Software,
        FlowControl::Hardware => tokio_serial::FlowControl::Hardware,
    }
}

#[async_trait]
impl TerminalIo for SerialAdapter {
    async fn read_bytes(&mut self) -> io::Result<Option<Vec<u8>>> {
        if self.closed {
            return Ok(None);
        }
        let Some(stream) = self.stream.as_mut() else {
            self.status = TransportStatus::Closed;
            return Ok(None);
        };
        let mut buf = vec![0u8; READ_BUF_SIZE];
        match stream.read(&mut buf).await {
            Ok(0) => {
                // Zero-length read: device hangup / peer side EOF.
                self.status = TransportStatus::Disconnected;
                self.stream = None;
                Ok(None)
            }
            Ok(n) => {
                buf.truncate(n);
                Ok(Some(buf))
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(Some(Vec::new())),
            Err(e) => {
                // Unplugged device / I/O failure: release the handle and let
                // the actor terminate the session.
                self.status = TransportStatus::Failed;
                self.stream = None;
                Err(e)
            }
        }
    }

    async fn write_bytes(&mut self, data: &[u8]) -> io::Result<()> {
        if self.closed {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "serial port is closed",
            ));
        }
        let Some(stream) = self.stream.as_mut() else {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "serial port is not open",
            ));
        };
        let bytes = encode_outgoing(data);
        if bytes.is_empty() {
            return Ok(());
        }
        if self.slow_send {
            for byte in &bytes {
                if let Err(e) = stream.write_all(&[*byte]).await {
                    self.status = TransportStatus::Failed;
                    return Err(e);
                }
                if let Err(e) = stream.flush().await {
                    self.status = TransportStatus::Failed;
                    return Err(e);
                }
                tokio::task::yield_now().await;
            }
        } else {
            if let Err(e) = stream.write_all(&bytes).await {
                self.status = TransportStatus::Failed;
                return Err(e);
            }
            if let Err(e) = stream.flush().await {
                self.status = TransportStatus::Failed;
                return Err(e);
            }
        }
        Ok(())
    }

    async fn resize(
        &mut self,
        _cols: u16,
        _rows: u16,
        _pixel_width: u16,
        _pixel_height: u16,
    ) -> io::Result<()> {
        // Serial links have no window size; resize is a no-op.
        Ok(())
    }

    async fn close(&mut self) -> io::Result<()> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        self.status = TransportStatus::Closed;
        // Dropping the stream releases the exclusive OS device handle.
        self.stream = None;
        Ok(())
    }

    fn status(&self) -> TransportStatus {
        self.status
    }
}

impl Drop for SerialAdapter {
    fn drop(&mut self) {
        self.stream = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> SerialSpawnSpec {
        SerialSpawnSpec {
            device: "/dev/ttyUSB0".into(),
            baud_rate: 115_200,
            data_bits: DataBits::Eight,
            parity: Parity::None,
            stop_bits: StopBits::One,
            flow_control: FlowControl::None,
            encoding: SerialEncoding::Utf8,
            slow_send: false,
            xon: false,
            xoff: false,
            xany: false,
        }
    }

    #[test]
    fn error_codes_are_stable() {
        assert_eq!(AdapterError::NotSerial.code(), "serial_config_error");
        assert_eq!(AdapterError::Config("x".into()).code(), "serial_config_error");
        let missing = AdapterError::Open {
            device: "COM3".into(),
            detail: "missing".into(),
            retryable: false,
        };
        assert_eq!(missing.code(), "serial_open_failed");
        assert!(!missing.is_retryable_open());
        assert!(!is_transient_open_error(&tokio_serial::Error::new(
            tokio_serial::ErrorKind::NoDevice,
            "not found",
        )));
        let busy = AdapterError::Open {
            device: "COM3".into(),
            detail: "Access is denied. (os error 5)".into(),
            retryable: true,
        };
        assert!(busy.is_retryable_open());
        assert!(is_transient_open_error(&tokio_serial::Error::new(
            tokio_serial::ErrorKind::Io(io::ErrorKind::PermissionDenied),
            "Access is denied. (os error 5)",
        )));
        assert!(is_transient_open_error(&tokio_serial::Error::new(
            tokio_serial::ErrorKind::Io(io::ErrorKind::Other),
            "另一个程序正在使用此文件，进程无法访问。 (os error 32)",
        )));
        let text = AdapterError::Open {
            device: "COM3".into(),
            detail: "not found".into(),
            retryable: false,
        }
        .to_string();
        assert!(text.contains("COM3"));
    }

    #[test]
    fn open_missing_device_maps_to_open_failed() {
        #[cfg(windows)]
        let device = "COM_DOES_NOT_EXIST_999";
        #[cfg(not(windows))]
        let device = "/dev/pt_missing_serial_adapter_test";
        let mut s = spec();
        s.device = device.into();
        let err = match SerialAdapter::open(&s) {
            Ok(_) => panic!("expected serial open failure for {device}"),
            Err(e) => e,
        };
        assert_eq!(err.code(), "serial_open_failed");
        assert!(err.to_string().contains(device));
    }

    #[tokio::test]
    async fn stream_read_write_preserves_raw_bytes_eof_close() {
        let (adapter_side, mut device_side) = tokio::io::duplex(1024);
        let s = spec();
        let mut adapter = SerialAdapter::from_stream(adapter_side, &s);
        assert_eq!(adapter.status(), TransportStatus::Connected);
        assert!(adapter.is_open());

        // Device -> terminal: raw bytes (including CR/LF and 0xFF) are forwarded
        // unchanged; no adapter-side newline rewriting or lossy decoding.
        device_side.write_all(b"ready\r\n\xff").await.unwrap();
        let chunk = adapter.read_bytes().await.unwrap().unwrap();
        assert_eq!(chunk, b"ready\r\n\xff");

        // Terminal -> device: bytes are written unchanged (no line-ending
        // conversion, binary 0xFF intact). Middleware owns newline translation.
        adapter.write_bytes(&[0xff, b'h', b'e', b'l', b'p', b'\r']).await.unwrap();
        let mut buf = [0u8; 32];
        let n = device_side.read(&mut buf).await.unwrap();
        assert_eq!(&buf[..n], &[0xff, b'h', b'e', b'l', b'p', b'\r']);

        // Resize is a no-op and never errors.
        adapter.resize(120, 40, 0, 0).await.unwrap();

        // Device hangup (EOF) surfaces as Ok(None) and updates status.
        drop(device_side);
        assert_eq!(adapter.read_bytes().await.unwrap(), None);
        assert_eq!(adapter.status(), TransportStatus::Disconnected);
        assert!(!adapter.is_open());

        // Close is idempotent and rejects further writes.
        adapter.close().await.unwrap();
        adapter.close().await.unwrap();
        assert_eq!(adapter.status(), TransportStatus::Closed);
        let err = adapter.write_bytes(b"x").await.unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(adapter.read_bytes().await.unwrap(), None);
    }

    #[tokio::test]
    async fn write_preserves_binary_0xff_and_slow_send() {
        let (adapter_side, mut device_side) = tokio::io::duplex(1024);
        let mut s = spec();
        s.slow_send = true;
        let mut adapter = SerialAdapter::from_stream(adapter_side, &s);
        adapter.write_bytes(&[0xff, 0x00, 0xfe, b'\n']).await.unwrap();
        let mut buf = [0u8; 32];
        let mut total = 0;
        while total < 4 {
            let n = device_side.read(&mut buf[total..]).await.unwrap();
            if n == 0 {
                break;
            }
            total += n;
        }
        assert_eq!(&buf[..total], &[0xff, 0x00, 0xfe, b'\n']);
    }
}
