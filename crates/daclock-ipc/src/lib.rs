#![allow(clippy::missing_safety_doc)]

pub mod protocol;
pub mod ring;
#[cfg(windows)]
pub mod windows_transport;

pub const DEFAULT_CONTROL_PIPE_NAME: &str = r"\\.\pipe\daclock-control-v1";
pub const DEFAULT_RING_MAPPING_NAME: &str = r"Local\daclock-pcm-ring-v1";

pub use protocol::{
    BitDepth, ControlError, ControlRequest, ControlResponse, GainConfig, OperatingMode,
    ProtocolError, SignalPathState, StreamFormat, decode_request_line, decode_response_line,
    encode_request_line, encode_response_line,
};
pub use ring::{
    RING_HEADER_BYTES, RING_MAGIC, RING_VERSION, ReadOutcome, RingConsumer, RingError, RingLayout,
    RingProducer, SharedRingBuffer, init_raw_region, validate_existing_raw_region,
};
#[cfg(windows)]
pub use windows_transport::{
    TransportError, WindowsControlConnection, WindowsControlPipeClient, WindowsControlPipeServer,
    WindowsSharedRingClient, WindowsSharedRingHost,
};
