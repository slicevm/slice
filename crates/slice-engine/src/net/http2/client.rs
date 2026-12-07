//! Pure-Rust multiplexed HTTP/2 client connection (`RFC 9113` + `RFC 7541`).
//!
//! Supports both single-request round-trips over a warm pooled connection and
//! `N`-stream concurrent multiplexing (`round_trip_batch`) over a single TCP/TLS socket.

use super::frame::{
    CLIENT_PREFACE, DEFAULT_HEADER_TABLE_SIZE, DEFAULT_INITIAL_WINDOW_SIZE,
    DEFAULT_MAX_CONCURRENT_STREAMS, DEFAULT_MAX_FRAME_SIZE, DEFAULT_MAX_HEADER_LIST_SIZE,
    MAX_ALLOWED_FRAME_SIZE, error_code, extract_data_payload, extract_headers_fragment, flags,
    flush_buf, frame_type, push_data_frames, push_goaway, push_headers_block, push_ping_ack,
    push_settings, push_settings_ack, push_window_update, read_frame, settings_id,
};
use super::hpack::{HpackDecoder, encode_headers};
use rustc_hash::FxHashMap;
use std::io::{Read, Write};

/// Single outbound HTTP/2 request submitted to [`H2ClientConn`].
#[derive(Debug, Clone)]
pub struct H2Request<'a> {
    pub method: &'a str,
    pub scheme: &'a str,
    pub authority: &'a str,
    pub path: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

/// Completed HTTP/2 response for a single stream.
#[derive(Debug, Clone)]
pub struct H2Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

struct PendingStream {
    index: usize,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    header_block: Vec<u8>,
    expecting_continuation: bool,
    headers_done: bool,
    done: bool,
}

/// Stateful multiplexed HTTP/2 client connection over any `Read + Write` stream.
pub struct H2ClientConn<S: Read + Write> {
    stream: S,
    decoder: HpackDecoder,
    next_stream_id: u32,
    peer_max_frame_size: usize,
    peer_max_concurrent_streams: usize,
    peer_conn_window: i64,
    write_buf: Vec<u8>,
    payload_buf: Vec<u8>,
    goaway_received: bool,
}

impl<S: Read + Write> H2ClientConn<S> {
    /// Performs the HTTP/2 client connection preface + initial `SETTINGS` exchange.
    pub fn handshake(mut stream: S) -> Result<Self, String> {
        let mut write_buf = Vec::with_capacity(128);
        write_buf.extend_from_slice(CLIENT_PREFACE);
        push_settings(
            &mut write_buf,
            &[
                (
                    settings_id::HEADER_TABLE_SIZE,
                    DEFAULT_HEADER_TABLE_SIZE as u32,
                ),
                (settings_id::ENABLE_PUSH, 0),
                (
                    settings_id::MAX_CONCURRENT_STREAMS,
                    DEFAULT_MAX_CONCURRENT_STREAMS as u32,
                ),
                (settings_id::INITIAL_WINDOW_SIZE, 1_048_576),
                (settings_id::MAX_FRAME_SIZE, DEFAULT_MAX_FRAME_SIZE as u32),
                (
                    settings_id::MAX_HEADER_LIST_SIZE,
                    DEFAULT_MAX_HEADER_LIST_SIZE as u32,
                ),
            ],
        );
        // Expand connection receive window to 4 MiB for high-throughput multiplexed downloads.
        push_window_update(
            &mut write_buf,
            0,
            4 * 1024 * 1024 - DEFAULT_INITIAL_WINDOW_SIZE as u32,
        );
        flush_buf(&mut stream, &mut write_buf)
            .map_err(|e| format!("HTTP/2 client preface write failed: {}", e))?;

        let mut conn = Self {
            stream,
            decoder: HpackDecoder::new(DEFAULT_HEADER_TABLE_SIZE, DEFAULT_MAX_HEADER_LIST_SIZE),
            next_stream_id: 1,
            peer_max_frame_size: DEFAULT_MAX_FRAME_SIZE,
            peer_max_concurrent_streams: DEFAULT_MAX_CONCURRENT_STREAMS,
            peer_conn_window: DEFAULT_INITIAL_WINDOW_SIZE,
            write_buf,
            payload_buf: Vec::with_capacity(4096),
            goaway_received: false,
        };

        // Read the server's initial SETTINGS frame (RFC 9113 Section 3.4).
        let hdr = read_frame(
            &mut conn.stream,
            &mut conn.payload_buf,
            DEFAULT_MAX_FRAME_SIZE,
        )
        .map_err(|(_, m)| format!("HTTP/2 server preface read failed: {}", m))?
        .ok_or_else(|| "HTTP/2 server closed before initial SETTINGS".to_string())?;
        if hdr.frame_type != frame_type::SETTINGS
            || (hdr.flags & flags::ACK) != 0
            || hdr.stream_id != 0
        {
            return Err(format!(
                "HTTP/2 server did not send initial SETTINGS (got type={}, flags={}, stream={})",
                hdr.frame_type, hdr.flags, hdr.stream_id
            ));
        }
        conn.apply_peer_settings()?;
        push_settings_ack(&mut conn.write_buf);
        flush_buf(&mut conn.stream, &mut conn.write_buf)
            .map_err(|e| format!("HTTP/2 SETTINGS ACK write failed: {}", e))?;

        Ok(conn)
    }

    #[inline]
    pub fn is_healthy(&self) -> bool {
        !self.goaway_received && self.next_stream_id < 0x7FFF_FF00
    }

    #[inline]
    pub fn peer_max_concurrent_streams(&self) -> usize {
        self.peer_max_concurrent_streams
    }

    fn apply_peer_settings(&mut self) -> Result<(), String> {
        if !self.payload_buf.len().is_multiple_of(6) {
            return Err("HTTP/2 peer SETTINGS payload not a multiple of 6 bytes".to_string());
        }
        for chunk in self.payload_buf.as_chunks::<6>().0 {
            let id = u16::from_be_bytes([chunk[0], chunk[1]]);
            let val = u32::from_be_bytes([chunk[2], chunk[3], chunk[4], chunk[5]]);
            match id {
                settings_id::MAX_CONCURRENT_STREAMS => {
                    self.peer_max_concurrent_streams = (val as usize).clamp(1, 1024);
                }
                settings_id::MAX_FRAME_SIZE => {
                    if (val as usize) < DEFAULT_MAX_FRAME_SIZE
                        || (val as usize) > MAX_ALLOWED_FRAME_SIZE
                    {
                        return Err(format!("HTTP/2 peer invalid MAX_FRAME_SIZE {}", val));
                    }
                    self.peer_max_frame_size = val as usize;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Executes a single HTTP/2 request/response round-trip over this warm connection.
    pub fn round_trip_single(
        &mut self,
        req: &H2Request<'_>,
        max_body_bytes: usize,
    ) -> Result<H2Response, String> {
        let mut results = self.round_trip_batch(std::slice::from_ref(req), max_body_bytes)?;
        results
            .pop()
            .ok_or_else(|| "HTTP/2 empty response batch".to_string())
    }

    /// Multiplexes `reqs` concurrently over this single HTTP/2 connection, returning responses
    /// in the exact same order as `reqs`.
    pub fn round_trip_batch(
        &mut self,
        reqs: &[H2Request<'_>],
        max_body_bytes: usize,
    ) -> Result<Vec<H2Response>, String> {
        if reqs.is_empty() {
            return Ok(Vec::new());
        }
        if self.goaway_received {
            return Err("HTTP/2 connection already received GOAWAY".to_string());
        }

        let mut results: Vec<Option<H2Response>> = vec![None; reqs.len()];
        let chunk_size = self.peer_max_concurrent_streams.max(1);

        let mut base_idx = 0usize;
        while base_idx < reqs.len() {
            let batch_end = (base_idx + chunk_size).min(reqs.len());
            let mut active: FxHashMap<u32, PendingStream> = FxHashMap::default();
            let mut hdr_block = Vec::with_capacity(256);

            // 1. Pipeline all HEADERS + DATA frames for this multiplexed batch onto the socket.
            for (offset, req) in reqs[base_idx..batch_end].iter().enumerate() {
                let sid = self.next_stream_id;
                self.next_stream_id = self.next_stream_id.saturating_add(2);

                hdr_block.clear();
                let mut hlist: Vec<(&str, &str)> = Vec::with_capacity(4 + req.headers.len());
                hlist.push((":method", req.method));
                hlist.push((":scheme", req.scheme));
                hlist.push((":authority", req.authority));
                hlist.push((":path", req.path));
                let lower_names: Vec<(String, &str)> = req
                    .headers
                    .iter()
                    .filter_map(|(k, v)| {
                        let lower = k.to_ascii_lowercase();
                        if matches!(
                            lower.as_str(),
                            "host"
                                | "connection"
                                | "keep-alive"
                                | "proxy-connection"
                                | "transfer-encoding"
                                | "upgrade"
                        ) {
                            return None;
                        }
                        Some((lower, v.as_str()))
                    })
                    .collect();
                for (k, v) in &lower_names {
                    hlist.push((k.as_str(), *v));
                }
                encode_headers(&hlist, &mut hdr_block);

                let has_body = !req.body.is_empty();
                push_headers_block(
                    &mut self.write_buf,
                    sid,
                    &hdr_block,
                    !has_body,
                    self.peer_max_frame_size,
                );
                if has_body {
                    push_data_frames(
                        &mut self.write_buf,
                        sid,
                        req.body,
                        true,
                        self.peer_max_frame_size,
                    );
                }

                active.insert(
                    sid,
                    PendingStream {
                        index: base_idx + offset,
                        status: 200,
                        headers: Vec::new(),
                        body: Vec::new(),
                        header_block: Vec::new(),
                        expecting_continuation: false,
                        headers_done: false,
                        done: false,
                    },
                );
            }

            flush_buf(&mut self.stream, &mut self.write_buf)
                .map_err(|e| format!("HTTP/2 batch write failed: {}", e))?;

            // 2. Demultiplex interleaved response frames until all streams in the batch finish.
            let mut remaining = active.len();
            let mut continuation_stream: Option<u32> = None;

            while remaining > 0 {
                let hdr = match read_frame(
                    &mut self.stream,
                    &mut self.payload_buf,
                    DEFAULT_MAX_FRAME_SIZE,
                ) {
                    Ok(Some(h)) => h,
                    Ok(None) => {
                        return Err("HTTP/2 peer closed connection before all streams completed"
                            .to_string());
                    }
                    Err((_, msg)) => return Err(msg),
                };

                if let Some(expected_sid) = continuation_stream
                    && (hdr.frame_type != frame_type::CONTINUATION || hdr.stream_id != expected_sid)
                {
                    return Err("HTTP/2 protocol error: expected CONTINUATION frame".to_string());
                }

                match hdr.frame_type {
                    frame_type::SETTINGS => {
                        if (hdr.flags & flags::ACK) == 0 {
                            self.apply_peer_settings()?;
                            push_settings_ack(&mut self.write_buf);
                            flush_buf(&mut self.stream, &mut self.write_buf)
                                .map_err(|e| format!("HTTP/2 SETTINGS ACK error: {}", e))?;
                        }
                    }
                    frame_type::PING => {
                        if hdr.length == 8 && (hdr.flags & flags::ACK) == 0 {
                            let mut opaque = [0u8; 8];
                            opaque.copy_from_slice(&self.payload_buf[..8]);
                            push_ping_ack(&mut self.write_buf, &opaque);
                            flush_buf(&mut self.stream, &mut self.write_buf)
                                .map_err(|e| format!("HTTP/2 PING ACK error: {}", e))?;
                        }
                    }
                    frame_type::WINDOW_UPDATE => {
                        if hdr.length == 4 {
                            let inc = u32::from_be_bytes([
                                self.payload_buf[0] & 0x7F,
                                self.payload_buf[1],
                                self.payload_buf[2],
                                self.payload_buf[3],
                            ]);
                            if hdr.stream_id == 0 {
                                self.peer_conn_window =
                                    self.peer_conn_window.saturating_add(inc as i64);
                            }
                        }
                    }
                    frame_type::GOAWAY => {
                        self.goaway_received = true;
                        let err_c = if self.payload_buf.len() >= 8 {
                            u32::from_be_bytes([
                                self.payload_buf[4],
                                self.payload_buf[5],
                                self.payload_buf[6],
                                self.payload_buf[7],
                            ])
                        } else {
                            0
                        };
                        if err_c != error_code::NO_ERROR {
                            return Err(format!(
                                "HTTP/2 server sent GOAWAY (error_code={})",
                                err_c
                            ));
                        }
                    }
                    frame_type::RST_STREAM => {
                        let code = if self.payload_buf.len() >= 4 {
                            u32::from_be_bytes([
                                self.payload_buf[0],
                                self.payload_buf[1],
                                self.payload_buf[2],
                                self.payload_buf[3],
                            ])
                        } else {
                            0
                        };
                        if active.remove(&hdr.stream_id).is_some() {
                            return Err(format!(
                                "HTTP/2 stream {} reset by peer (error_code={})",
                                hdr.stream_id, code
                            ));
                        }
                    }
                    frame_type::HEADERS => {
                        let frag = extract_headers_fragment(&hdr, &self.payload_buf)
                            .map_err(|c| format!("HTTP/2 HEADERS parse error (code={})", c))?;
                        if let Some(st) = active.get_mut(&hdr.stream_id) {
                            st.header_block.extend_from_slice(frag);
                            if (hdr.flags & flags::END_STREAM) != 0 {
                                st.done = true;
                            }
                            if (hdr.flags & flags::END_HEADERS) != 0 {
                                st.expecting_continuation = false;
                                Self::finish_stream_headers(&mut self.decoder, st)?;
                                if st.done {
                                    let finished = active.remove(&hdr.stream_id).unwrap();
                                    results[finished.index] = Some(H2Response {
                                        status: finished.status,
                                        headers: finished.headers,
                                        body: finished.body,
                                    });
                                    remaining -= 1;
                                }
                            } else {
                                st.expecting_continuation = true;
                                continuation_stream = Some(hdr.stream_id);
                            }
                        }
                    }
                    frame_type::CONTINUATION => {
                        if let Some(st) = active.get_mut(&hdr.stream_id) {
                            st.header_block.extend_from_slice(&self.payload_buf);
                            if (hdr.flags & flags::END_HEADERS) != 0 {
                                st.expecting_continuation = false;
                                continuation_stream = None;
                                Self::finish_stream_headers(&mut self.decoder, st)?;
                                if st.done {
                                    let finished = active.remove(&hdr.stream_id).unwrap();
                                    results[finished.index] = Some(H2Response {
                                        status: finished.status,
                                        headers: finished.headers,
                                        body: finished.body,
                                    });
                                    remaining -= 1;
                                }
                            }
                        }
                    }
                    frame_type::DATA => {
                        let data = extract_data_payload(&hdr, &self.payload_buf)
                            .map_err(|c| format!("HTTP/2 DATA parse error (code={})", c))?;
                        let data_len = data.len();
                        if data_len > 0 {
                            // Replenish both connection and stream receive windows.
                            push_window_update(&mut self.write_buf, 0, data_len as u32);
                            push_window_update(&mut self.write_buf, hdr.stream_id, data_len as u32);
                            flush_buf(&mut self.stream, &mut self.write_buf)
                                .map_err(|e| format!("HTTP/2 WINDOW_UPDATE write error: {}", e))?;
                        }
                        if let Some(st) = active.get_mut(&hdr.stream_id) {
                            if st.body.len().saturating_add(data_len) > max_body_bytes {
                                push_goaway(
                                    &mut self.write_buf,
                                    hdr.stream_id,
                                    error_code::ENHANCE_YOUR_CALM,
                                    b"body limit exceeded",
                                );
                                let _ = flush_buf(&mut self.stream, &mut self.write_buf);
                                return Err(format!(
                                    "HTTP/2 response body exceeded limit of {} bytes",
                                    max_body_bytes
                                ));
                            }
                            st.body.extend_from_slice(data);
                            if (hdr.flags & flags::END_STREAM) != 0 {
                                st.done = true;
                                let finished = active.remove(&hdr.stream_id).unwrap();
                                results[finished.index] = Some(H2Response {
                                    status: finished.status,
                                    headers: finished.headers,
                                    body: finished.body,
                                });
                                remaining -= 1;
                            }
                        }
                    }
                    _ => {}
                }
            }

            base_idx = batch_end;
        }

        Ok(results
            .into_iter()
            .map(|opt| {
                opt.unwrap_or(H2Response {
                    status: 500,
                    headers: Vec::new(),
                    body: Vec::new(),
                })
            })
            .collect())
    }

    fn finish_stream_headers(
        decoder: &mut HpackDecoder,
        st: &mut PendingStream,
    ) -> Result<(), String> {
        let decoded = decoder
            .decode(&st.header_block)
            .map_err(|c| format!("HTTP/2 HPACK decode failed (code={})", c))?;
        st.header_block.clear();
        if !st.headers_done {
            for (k, v) in decoded {
                if k == ":status" {
                    st.status = v.parse::<u16>().unwrap_or(200);
                } else if !k.starts_with(':') {
                    st.headers.push((k, v));
                }
            }
            st.headers_done = true;
        } else {
            // Trailing headers (gRPC / ConnectRPC trailers) appended cleanly.
            for (k, v) in decoded {
                if !k.starts_with(':') {
                    st.headers.push((k, v));
                }
            }
        }
        Ok(())
    }
}
