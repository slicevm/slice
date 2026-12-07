//! HTTP/2 adversarial frame & DoS mitigation guard (`CVE-2023-44487` Rapid Reset,
//! `CONTINUATION` floods, empty `DATA`/`PING`/`SETTINGS` floods, stream caps).

use super::frame::{DEFAULT_MAX_CONCURRENT_STREAMS, DEFAULT_MAX_HEADER_LIST_SIZE, error_code};

/// Maximum `CONTINUATION` frames allowed in a single header block sequence.
pub const MAX_CONTINUATION_FRAMES: usize = 8;
/// Maximum `RST_STREAM` frames tolerated per connection burst before `ENHANCE_YOUR_CALM`.
pub const MAX_RST_STREAMS_PER_CONN: usize = 64;
/// Maximum empty `DATA` frames without `END_STREAM` tolerated per connection.
pub const MAX_EMPTY_DATA_FRAMES: usize = 32;
/// Maximum `PING` frames tolerated per connection.
pub const MAX_PING_FRAMES: usize = 64;
/// Maximum `SETTINGS` frames tolerated per connection.
pub const MAX_SETTINGS_FRAMES: usize = 32;

/// Per-connection adversarial HTTP/2 frame guard.
#[derive(Debug, Clone)]
pub struct H2AbuseGuard {
    pub max_concurrent_streams: usize,
    pub max_header_list_size: usize,
    rst_stream_count: usize,
    empty_data_count: usize,
    ping_count: usize,
    settings_count: usize,
    continuation_count: usize,
    continuation_bytes: usize,
}

impl Default for H2AbuseGuard {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_CONCURRENT_STREAMS, DEFAULT_MAX_HEADER_LIST_SIZE)
    }
}

impl H2AbuseGuard {
    pub fn new(max_concurrent_streams: usize, max_header_list_size: usize) -> Self {
        Self {
            max_concurrent_streams: max_concurrent_streams.max(1),
            max_header_list_size: max_header_list_size.max(1024),
            rst_stream_count: 0,
            empty_data_count: 0,
            ping_count: 0,
            settings_count: 0,
            continuation_count: 0,
            continuation_bytes: 0,
        }
    }

    /// Checks whether opening a new stream would exceed `SETTINGS_MAX_CONCURRENT_STREAMS`.
    #[inline]
    pub fn check_concurrent_streams(&self, active_streams: usize) -> Result<(), u32> {
        if active_streams >= self.max_concurrent_streams {
            return Err(error_code::REFUSED_STREAM);
        }
        Ok(())
    }

    /// Records a `RST_STREAM` frame and triggers `ENHANCE_YOUR_CALM` on Rapid-Reset floods (`CVE-2023-44487`).
    #[inline]
    pub fn record_rst_stream(&mut self) -> Result<(), u32> {
        self.rst_stream_count = self.rst_stream_count.saturating_add(1);
        if self.rst_stream_count > MAX_RST_STREAMS_PER_CONN {
            return Err(error_code::ENHANCE_YOUR_CALM);
        }
        Ok(())
    }

    /// Resets per-header-block `CONTINUATION` counters when a new `HEADERS` frame begins.
    #[inline]
    pub fn begin_header_block(&mut self, initial_bytes: usize) -> Result<(), u32> {
        self.continuation_count = 0;
        self.continuation_bytes = initial_bytes;
        if self.continuation_bytes > self.max_header_list_size {
            return Err(error_code::ENHANCE_YOUR_CALM);
        }
        Ok(())
    }

    /// Records a `CONTINUATION` frame and enforces frame-count and byte-size bounds.
    #[inline]
    pub fn record_continuation(&mut self, chunk_bytes: usize) -> Result<(), u32> {
        self.continuation_count = self.continuation_count.saturating_add(1);
        self.continuation_bytes = self.continuation_bytes.saturating_add(chunk_bytes);
        if self.continuation_count > MAX_CONTINUATION_FRAMES
            || self.continuation_bytes > self.max_header_list_size
        {
            return Err(error_code::ENHANCE_YOUR_CALM);
        }
        Ok(())
    }

    /// Records an empty `DATA` frame (without `END_STREAM`) to stop empty-frame CPU spin floods.
    #[inline]
    pub fn record_empty_data(&mut self) -> Result<(), u32> {
        self.empty_data_count = self.empty_data_count.saturating_add(1);
        if self.empty_data_count > MAX_EMPTY_DATA_FRAMES {
            return Err(error_code::ENHANCE_YOUR_CALM);
        }
        Ok(())
    }

    /// Records a `PING` frame to stop `PING` flood amplification.
    #[inline]
    pub fn record_ping(&mut self) -> Result<(), u32> {
        self.ping_count = self.ping_count.saturating_add(1);
        if self.ping_count > MAX_PING_FRAMES {
            return Err(error_code::ENHANCE_YOUR_CALM);
        }
        Ok(())
    }

    /// Records a `SETTINGS` frame to stop `SETTINGS` flood amplification.
    #[inline]
    pub fn record_settings(&mut self) -> Result<(), u32> {
        self.settings_count = self.settings_count.saturating_add(1);
        if self.settings_count > MAX_SETTINGS_FRAMES {
            return Err(error_code::ENHANCE_YOUR_CALM);
        }
        Ok(())
    }
}
