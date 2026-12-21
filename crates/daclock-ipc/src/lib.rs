#![allow(clippy::missing_safety_doc)]

pub mod protocol;
pub mod ring;

pub use protocol::{
    BitDepth, ControlError, ControlRequest, ControlResponse, GainConfig, OperatingMode,
    ProtocolError, SignalPathState, StreamFormat, decode_request_line, decode_response_line,
    encode_request_line, encode_response_line,
};
pub use ring::{
    RING_HEADER_BYTES, RING_MAGIC, RING_VERSION, ReadOutcome, RingConsumer, RingError, RingLayout,
    RingProducer, SharedRingBuffer, init_raw_region, validate_existing_raw_region,
};
