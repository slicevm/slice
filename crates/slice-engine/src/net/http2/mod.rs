//! Native Pure-Rust Multiplexed HTTP/2 (`RFC 9113`) + HPACK (`RFC 7541`) Engine (#137).
//!
//! Shared sans-I/O framing, HPACK static/dynamic codec, adversarial DoS guard
//! (`CVE-2023-44487` Rapid Reset + `CONTINUATION` flood defense), and multiplexed client
//! used by both `slice serve` (inbound `h2` ALPN + `h2c` prior knowledge) and outbound `fetch()`.

pub mod client;
pub mod frame;
pub mod guard;
pub mod hpack;

pub use client::{H2ClientConn, H2Request, H2Response};
pub use frame::{
    CLIENT_PREFACE, DEFAULT_HEADER_TABLE_SIZE, DEFAULT_INITIAL_WINDOW_SIZE,
    DEFAULT_MAX_CONCURRENT_STREAMS, DEFAULT_MAX_FRAME_SIZE, DEFAULT_MAX_HEADER_LIST_SIZE,
    FrameHeader, error_code, flags, frame_type, settings_id,
};
pub use guard::{
    H2AbuseGuard, MAX_CONTINUATION_FRAMES, MAX_EMPTY_DATA_FRAMES, MAX_PING_FRAMES,
    MAX_RST_STREAMS_PER_CONN, MAX_SETTINGS_FRAMES,
};
pub use hpack::{HpackDecoder, encode_headers, encode_response_headers};
