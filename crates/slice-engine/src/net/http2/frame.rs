//! RFC 9113 HTTP/2 binary frame codec (zero-allocation header parse/encode).

use std::io::{self, Read, Write};

/// 24-byte HTTP/2 client connection preface (`RFC 9113 Section 3.4`).
pub const CLIENT_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

/// Default HTTP/2 initial flow-control window (`65,535` bytes).
pub const DEFAULT_INITIAL_WINDOW_SIZE: i64 = 65_535;
/// Default HTTP/2 maximum frame payload size (`16,384` bytes).
pub const DEFAULT_MAX_FRAME_SIZE: usize = 16_384;
/// Upper bound of HTTP/2 `SETTINGS_MAX_FRAME_SIZE` (`2^24 - 1`).
pub const MAX_ALLOWED_FRAME_SIZE: usize = 16_777_215;
/// Maximum HTTP/2 header list size advertised by Slice (`16 KiB`).
pub const DEFAULT_MAX_HEADER_LIST_SIZE: usize = 16_384;
/// Maximum HPACK dynamic table size advertised by Slice (`4 KiB`).
pub const DEFAULT_HEADER_TABLE_SIZE: usize = 4_096;
/// Default max concurrent streams per HTTP/2 connection.
pub const DEFAULT_MAX_CONCURRENT_STREAMS: usize = 100;

/// RFC 9113 frame types.
pub mod frame_type {
    pub const DATA: u8 = 0x0;
    pub const HEADERS: u8 = 0x1;
    pub const PRIORITY: u8 = 0x2;
    pub const RST_STREAM: u8 = 0x3;
    pub const SETTINGS: u8 = 0x4;
    pub const PUSH_PROMISE: u8 = 0x5;
    pub const PING: u8 = 0x6;
    pub const GOAWAY: u8 = 0x7;
    pub const WINDOW_UPDATE: u8 = 0x8;
    pub const CONTINUATION: u8 = 0x9;
}

/// RFC 9113 frame flags.
pub mod flags {
    pub const END_STREAM: u8 = 0x01;
    pub const ACK: u8 = 0x01;
    pub const END_HEADERS: u8 = 0x04;
    pub const PADDED: u8 = 0x08;
    pub const PRIORITY: u8 = 0x20;
}

/// RFC 9113 `SETTINGS` parameter identifiers.
pub mod settings_id {
    pub const HEADER_TABLE_SIZE: u16 = 0x1;
    pub const ENABLE_PUSH: u16 = 0x2;
    pub const MAX_CONCURRENT_STREAMS: u16 = 0x3;
    pub const INITIAL_WINDOW_SIZE: u16 = 0x4;
    pub const MAX_FRAME_SIZE: u16 = 0x5;
    pub const MAX_HEADER_LIST_SIZE: u16 = 0x6;
}

/// RFC 9113 error codes (`GOAWAY` / `RST_STREAM`).
pub mod error_code {
    pub const NO_ERROR: u32 = 0x0;
    pub const PROTOCOL_ERROR: u32 = 0x1;
    pub const INTERNAL_ERROR: u32 = 0x2;
    pub const FLOW_CONTROL_ERROR: u32 = 0x3;
    pub const SETTINGS_TIMEOUT: u32 = 0x4;
    pub const STREAM_CLOSED: u32 = 0x5;
    pub const FRAME_SIZE_ERROR: u32 = 0x6;
    pub const REFUSED_STREAM: u32 = 0x7;
    pub const CANCEL: u32 = 0x8;
    pub const COMPRESSION_ERROR: u32 = 0x9;
    pub const ENHANCE_YOUR_CALM: u32 = 0xb;
}

/// Decoded 9-byte HTTP/2 frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub length: u32,
    pub frame_type: u8,
    pub flags: u8,
    pub stream_id: u32,
}

impl FrameHeader {
    #[inline]
    pub fn decode(raw: &[u8; 9]) -> Self {
        let length = ((raw[0] as u32) << 16) | ((raw[1] as u32) << 8) | (raw[2] as u32);
        let frame_type = raw[3];
        let flags = raw[4];
        let stream_id = u32::from_be_bytes([raw[5] & 0x7F, raw[6], raw[7], raw[8]]);
        Self {
            length,
            frame_type,
            flags,
            stream_id,
        }
    }

    #[inline]
    pub fn encode(&self) -> [u8; 9] {
        let len = self.length;
        let sid = self.stream_id & 0x7FFF_FFFF;
        [
            ((len >> 16) & 0xFF) as u8,
            ((len >> 8) & 0xFF) as u8,
            (len & 0xFF) as u8,
            self.frame_type,
            self.flags,
            ((sid >> 24) & 0x7F) as u8,
            ((sid >> 16) & 0xFF) as u8,
            ((sid >> 8) & 0xFF) as u8,
            (sid & 0xFF) as u8,
        ]
    }
}

/// Reads a single HTTP/2 frame header + payload from `reader` into `payload_buf`.
/// Returns `Ok(None)` on clean EOF at frame boundary.
pub fn read_frame<R: Read>(
    reader: &mut R,
    payload_buf: &mut Vec<u8>,
    max_frame_size: usize,
) -> Result<Option<FrameHeader>, (u32, String)> {
    let mut hdr_bytes = [0u8; 9];
    let mut filled = 0usize;
    while filled < 9 {
        match reader.read(&mut hdr_bytes[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(None);
                }
                return Err((
                    error_code::PROTOCOL_ERROR,
                    "unexpected EOF mid HTTP/2 frame header".to_string(),
                ));
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err((error_code::INTERNAL_ERROR, format!("read error: {}", e)));
            }
        }
    }

    let hdr = FrameHeader::decode(&hdr_bytes);
    let len = hdr.length as usize;
    if len > max_frame_size {
        return Err((
            error_code::FRAME_SIZE_ERROR,
            format!(
                "HTTP/2 frame payload {} exceeds max_frame_size {}",
                len, max_frame_size
            ),
        ));
    }

    payload_buf.resize(len, 0);
    if len > 0 {
        let mut p_filled = 0usize;
        while p_filled < len {
            match reader.read(&mut payload_buf[p_filled..]) {
                Ok(0) => {
                    return Err((
                        error_code::PROTOCOL_ERROR,
                        "unexpected EOF mid HTTP/2 frame payload".to_string(),
                    ));
                }
                Ok(n) => p_filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err((error_code::INTERNAL_ERROR, format!("read error: {}", e)));
                }
            }
        }
    }

    Ok(Some(hdr))
}

/// Appends a raw HTTP/2 frame into `out`.
#[inline]
pub fn push_frame(out: &mut Vec<u8>, frame_type: u8, flags: u8, stream_id: u32, payload: &[u8]) {
    let hdr = FrameHeader {
        length: payload.len() as u32,
        frame_type,
        flags,
        stream_id,
    };
    out.extend_from_slice(&hdr.encode());
    out.extend_from_slice(payload);
}

/// Appends a `SETTINGS` frame with `(id, value)` pairs into `out`.
pub fn push_settings(out: &mut Vec<u8>, pairs: &[(u16, u32)]) {
    let mut payload = Vec::with_capacity(pairs.len() * 6);
    for &(id, val) in pairs {
        payload.extend_from_slice(&id.to_be_bytes());
        payload.extend_from_slice(&val.to_be_bytes());
    }
    push_frame(out, frame_type::SETTINGS, 0, 0, &payload);
}

/// Appends an empty `SETTINGS` ACK frame into `out`.
#[inline]
pub fn push_settings_ack(out: &mut Vec<u8>) {
    push_frame(out, frame_type::SETTINGS, flags::ACK, 0, &[]);
}

/// Appends a `PING` ACK frame echoing the 8-byte opaque payload.
#[inline]
pub fn push_ping_ack(out: &mut Vec<u8>, opaque: &[u8; 8]) {
    push_frame(out, frame_type::PING, flags::ACK, 0, opaque);
}

/// Appends a `WINDOW_UPDATE` frame for `stream_id` (`0` = connection window).
#[inline]
pub fn push_window_update(out: &mut Vec<u8>, stream_id: u32, increment: u32) {
    let inc = increment & 0x7FFF_FFFF;
    if inc == 0 {
        return;
    }
    push_frame(
        out,
        frame_type::WINDOW_UPDATE,
        0,
        stream_id,
        &inc.to_be_bytes(),
    );
}

/// Appends a `RST_STREAM` frame.
#[inline]
pub fn push_rst_stream(out: &mut Vec<u8>, stream_id: u32, err_code: u32) {
    push_frame(
        out,
        frame_type::RST_STREAM,
        0,
        stream_id,
        &err_code.to_be_bytes(),
    );
}

/// Appends a `GOAWAY` frame.
pub fn push_goaway(out: &mut Vec<u8>, last_stream_id: u32, err_code: u32, debug: &[u8]) {
    let mut payload = Vec::with_capacity(8 + debug.len());
    payload.extend_from_slice(&(last_stream_id & 0x7FFF_FFFF).to_be_bytes());
    payload.extend_from_slice(&err_code.to_be_bytes());
    payload.extend_from_slice(debug);
    push_frame(out, frame_type::GOAWAY, 0, 0, &payload);
}

/// Appends `HEADERS` (and `CONTINUATION` if larger than `max_frame_size`) for `stream_id`.
pub fn push_headers_block(
    out: &mut Vec<u8>,
    stream_id: u32,
    header_block: &[u8],
    end_stream: bool,
    max_frame_size: usize,
) {
    let chunk_max = max_frame_size.max(DEFAULT_MAX_FRAME_SIZE);
    if header_block.len() <= chunk_max {
        let mut fl = flags::END_HEADERS;
        if end_stream {
            fl |= flags::END_STREAM;
        }
        push_frame(out, frame_type::HEADERS, fl, stream_id, header_block);
        return;
    }

    let mut offset = 0usize;
    let mut first = true;
    while offset < header_block.len() {
        let end = (offset + chunk_max).min(header_block.len());
        let is_last = end == header_block.len();
        let mut fl = 0u8;
        if is_last {
            fl |= flags::END_HEADERS;
        }
        if first {
            if end_stream {
                fl |= flags::END_STREAM;
            }
            push_frame(
                out,
                frame_type::HEADERS,
                fl,
                stream_id,
                &header_block[offset..end],
            );
            first = false;
        } else {
            push_frame(
                out,
                frame_type::CONTINUATION,
                fl,
                stream_id,
                &header_block[offset..end],
            );
        }
        offset = end;
    }
}

/// Appends one or more `DATA` frames for `body` chunked by `max_frame_size`.
pub fn push_data_frames(
    out: &mut Vec<u8>,
    stream_id: u32,
    body: &[u8],
    end_stream: bool,
    max_frame_size: usize,
) {
    let chunk_max = max_frame_size.max(1);
    if body.is_empty() {
        if end_stream {
            push_frame(out, frame_type::DATA, flags::END_STREAM, stream_id, &[]);
        }
        return;
    }
    let mut offset = 0usize;
    while offset < body.len() {
        let end = (offset + chunk_max).min(body.len());
        let is_last = end == body.len();
        let fl = if is_last && end_stream {
            flags::END_STREAM
        } else {
            0
        };
        push_frame(out, frame_type::DATA, fl, stream_id, &body[offset..end]);
        offset = end;
    }
}

/// Flushes a buffered write slice to `writer` and clears `buf`.
#[inline]
pub fn flush_buf<W: Write>(writer: &mut W, buf: &mut Vec<u8>) -> io::Result<()> {
    if !buf.is_empty() {
        writer.write_all(buf)?;
        writer.flush()?;
        buf.clear();
    }
    Ok(())
}

/// Strips optional `PADDED` and `PRIORITY` fields from a `HEADERS` payload.
pub fn extract_headers_fragment<'a>(hdr: &FrameHeader, payload: &'a [u8]) -> Result<&'a [u8], u32> {
    let mut slice = payload;
    let mut pad_len = 0usize;
    if (hdr.flags & flags::PADDED) != 0 {
        if slice.is_empty() {
            return Err(error_code::FRAME_SIZE_ERROR);
        }
        pad_len = slice[0] as usize;
        slice = &slice[1..];
    }
    if (hdr.flags & flags::PRIORITY) != 0 {
        if slice.len() < 5 {
            return Err(error_code::FRAME_SIZE_ERROR);
        }
        let dep = u32::from_be_bytes([slice[0] & 0x7F, slice[1], slice[2], slice[3]]);
        if dep == hdr.stream_id {
            return Err(error_code::PROTOCOL_ERROR);
        }
        slice = &slice[5..];
    }
    if pad_len > slice.len() {
        return Err(error_code::PROTOCOL_ERROR);
    }
    Ok(&slice[..slice.len() - pad_len])
}

/// Strips optional `PADDED` bytes from a `DATA` payload.
pub fn extract_data_payload<'a>(hdr: &FrameHeader, payload: &'a [u8]) -> Result<&'a [u8], u32> {
    if (hdr.flags & flags::PADDED) == 0 {
        return Ok(payload);
    }
    if payload.is_empty() {
        return Err(error_code::FRAME_SIZE_ERROR);
    }
    let pad_len = payload[0] as usize;
    let rest = &payload[1..];
    if pad_len > rest.len() {
        return Err(error_code::PROTOCOL_ERROR);
    }
    Ok(&rest[..rest.len() - pad_len])
}
