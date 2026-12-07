//! Native RFC 9113 HTTP/2 (`h2` ALPN + `h2c` prior knowledge) server connection loop (#137).
//!
//! Enforces `H2AbuseGuard` (`CVE-2023-44487` Rapid Reset, `CONTINUATION` flood, empty `DATA`/
//! `PING`/`SETTINGS` floods, and `SETTINGS_MAX_CONCURRENT_STREAMS`), maps pseudo-headers cleanly
//! into `HttpRequestContext`, serves zero-stat static assets, and dispatches WinterTC handlers
//! through the exact same `SliceIsolate` OCap/SES/DLP cage as HTTP/1.1.

use super::super::tls::ServerConnStream;
use super::super::{resolve_tenant_cas_hotswap, sanitize_tenant_id};
use super::wire::is_forbidden_custom_response_header;
use anyhow::Result;
use rustc_hash::FxHashMap;
use slice_engine::SliceIsolate;
use slice_engine::http2::frame::{
    CLIENT_PREFACE, DEFAULT_HEADER_TABLE_SIZE, DEFAULT_INITIAL_WINDOW_SIZE,
    DEFAULT_MAX_CONCURRENT_STREAMS, DEFAULT_MAX_FRAME_SIZE, DEFAULT_MAX_HEADER_LIST_SIZE,
    MAX_ALLOWED_FRAME_SIZE, error_code, extract_data_payload, extract_headers_fragment, flags,
    flush_buf, frame_type, push_data_frames, push_goaway, push_headers_block, push_ping_ack,
    push_rst_stream, push_settings, push_settings_ack, push_window_update, read_frame, settings_id,
};
use slice_engine::http2::guard::H2AbuseGuard;
use slice_engine::http2::hpack::{HpackDecoder, encode_response_headers};
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

const MAX_H2_REQUEST_BODY_BYTES: usize = 4 * 1024 * 1024;

struct PrefixedReader<'a, R: Read> {
    prefix: &'a [u8],
    offset: usize,
    inner: &'a mut R,
}

impl<'a, R: Read> PrefixedReader<'a, R> {
    fn new(prefix: &'a [u8], inner: &'a mut R) -> Self {
        Self {
            prefix,
            offset: 0,
            inner,
        }
    }
}

impl<R: Read> Read for PrefixedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.offset < self.prefix.len() {
            let avail = self.prefix.len() - self.offset;
            let n = avail.min(buf.len());
            buf[..n].copy_from_slice(&self.prefix[self.offset..self.offset + n]);
            self.offset += n;
            return Ok(n);
        }
        self.inner.read(buf)
    }
}

struct InboundH2Stream {
    header_block: Vec<u8>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    headers_complete: bool,
    end_stream: bool,
}

impl InboundH2Stream {
    fn new() -> Self {
        Self {
            header_block: Vec::new(),
            headers: Vec::new(),
            body: Vec::new(),
            headers_complete: false,
            end_stream: false,
        }
    }
}

/// Runs a full multiplexed HTTP/2 server session on `stream`.
///
/// `pre_read` holds any bytes already read from the socket (e.g., the 24-byte `h2c` client
/// preface plus any pipelined initial frames).
#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn serve_h2_connection(
    stream: &mut ServerConnStream,
    pre_read: &[u8],
    mut slot_id: u32,
    isolate: &mut SliceIsolate,
    bytecode: &[u8],
    cas_archive_opt: Option<&slice_cas::MappedCasArchive>,
    tenant_dir_opt: Option<&Path>,
    static_assets_opt: Option<&slice_cas::StaticAssetTable>,
    fuel_limit: u64,
    mem_limit: usize,
    write_buf: &mut Vec<u8>,
    max_requests_tracker: Option<(&AtomicUsize, usize)>,
) -> Result<()> {
    write_buf.clear();

    // 1. Read & validate the 24-byte HTTP/2 client connection preface.
    let mut preface = [0u8; 24];
    let mut pre_offset = 0usize;
    let mut pre_filled = 0usize;
    while pre_filled < 24 {
        if pre_offset < pre_read.len() {
            let avail = (pre_read.len() - pre_offset).min(24 - pre_filled);
            preface[pre_filled..pre_filled + avail]
                .copy_from_slice(&pre_read[pre_offset..pre_offset + avail]);
            pre_offset += avail;
            pre_filled += avail;
        } else {
            match stream.read(&mut preface[pre_filled..]) {
                Ok(0) => return Ok(()),
                Ok(n) => pre_filled += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Ok(()),
            }
        }
    }
    if &preface != CLIENT_PREFACE {
        push_goaway(write_buf, 0, error_code::PROTOCOL_ERROR, b"invalid preface");
        let _ = flush_buf(stream, write_buf);
        return Ok(());
    }

    // 2. Send server initial SETTINGS + expanded connection receive window.
    let max_streams = DEFAULT_MAX_CONCURRENT_STREAMS;
    push_settings(
        write_buf,
        &[
            (
                settings_id::HEADER_TABLE_SIZE,
                DEFAULT_HEADER_TABLE_SIZE as u32,
            ),
            (settings_id::MAX_CONCURRENT_STREAMS, max_streams as u32),
            (settings_id::INITIAL_WINDOW_SIZE, 1_048_576),
            (settings_id::MAX_FRAME_SIZE, DEFAULT_MAX_FRAME_SIZE as u32),
            (
                settings_id::MAX_HEADER_LIST_SIZE,
                DEFAULT_MAX_HEADER_LIST_SIZE as u32,
            ),
        ],
    );
    push_window_update(
        write_buf,
        0,
        4 * 1024 * 1024 - DEFAULT_INITIAL_WINDOW_SIZE as u32,
    );
    flush_buf(stream, write_buf)?;

    let mut decoder = HpackDecoder::new(DEFAULT_HEADER_TABLE_SIZE, DEFAULT_MAX_HEADER_LIST_SIZE);
    let mut guard = H2AbuseGuard::new(max_streams, DEFAULT_MAX_HEADER_LIST_SIZE);
    let mut peer_max_frame_size = DEFAULT_MAX_FRAME_SIZE;
    let mut last_stream_id: u32 = 0;
    let mut active_streams: FxHashMap<u32, InboundH2Stream> = FxHashMap::default();
    let mut continuation_stream: Option<u32> = None;
    let mut payload_buf = Vec::with_capacity(4096);
    let mut resp_hdr_block = Vec::with_capacity(256);

    let trailing_pre = &pre_read[pre_offset..];
    let mut trailing_pos = 0usize;

    loop {
        let hdr = {
            let mut reader = PrefixedReader::new(&trailing_pre[trailing_pos..], stream);
            let res = read_frame(&mut reader, &mut payload_buf, DEFAULT_MAX_FRAME_SIZE);
            trailing_pos += reader.offset;
            match res {
                Ok(Some(h)) => h,
                Ok(None) => return Ok(()),
                Err((code, msg)) => {
                    push_goaway(write_buf, last_stream_id, code, msg.as_bytes());
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
            }
        };

        // RFC 9113 Section 6.10: While a header block is open, only CONTINUATION for that stream is valid.
        if let Some(expected_sid) = continuation_stream
            && (hdr.frame_type != frame_type::CONTINUATION || hdr.stream_id != expected_sid)
        {
            push_goaway(
                write_buf,
                last_stream_id,
                error_code::PROTOCOL_ERROR,
                b"expected CONTINUATION",
            );
            let _ = flush_buf(stream, write_buf);
            return Ok(());
        }

        match hdr.frame_type {
            frame_type::SETTINGS => {
                if hdr.stream_id != 0 {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::PROTOCOL_ERROR,
                        b"SETTINGS on non-zero stream",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                if (hdr.flags & flags::ACK) != 0 {
                    if hdr.length != 0 {
                        push_goaway(
                            write_buf,
                            last_stream_id,
                            error_code::FRAME_SIZE_ERROR,
                            b"SETTINGS ACK with payload",
                        );
                        let _ = flush_buf(stream, write_buf);
                        return Ok(());
                    }
                    continue;
                }
                if let Err(code) = guard.record_settings() {
                    push_goaway(write_buf, last_stream_id, code, b"SETTINGS flood");
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                if !payload_buf.len().is_multiple_of(6) {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::FRAME_SIZE_ERROR,
                        b"SETTINGS payload not multiple of 6",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                for chunk in payload_buf.as_chunks::<6>().0 {
                    let id = u16::from_be_bytes([chunk[0], chunk[1]]);
                    let val = u32::from_be_bytes([chunk[2], chunk[3], chunk[4], chunk[5]]);
                    match id {
                        settings_id::MAX_FRAME_SIZE => {
                            if (val as usize) < DEFAULT_MAX_FRAME_SIZE
                                || (val as usize) > MAX_ALLOWED_FRAME_SIZE
                            {
                                push_goaway(
                                    write_buf,
                                    last_stream_id,
                                    error_code::PROTOCOL_ERROR,
                                    b"invalid MAX_FRAME_SIZE",
                                );
                                let _ = flush_buf(stream, write_buf);
                                return Ok(());
                            }
                            peer_max_frame_size = val as usize;
                        }
                        settings_id::INITIAL_WINDOW_SIZE if val > 0x7FFF_FFFF => {
                            push_goaway(
                                write_buf,
                                last_stream_id,
                                error_code::FLOW_CONTROL_ERROR,
                                b"INITIAL_WINDOW_SIZE overflow",
                            );
                            let _ = flush_buf(stream, write_buf);
                            return Ok(());
                        }
                        _ => {}
                    }
                }
                push_settings_ack(write_buf);
                flush_buf(stream, write_buf)?;
            }

            frame_type::PING => {
                if hdr.stream_id != 0 {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::PROTOCOL_ERROR,
                        b"PING on non-zero stream",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                if hdr.length != 8 {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::FRAME_SIZE_ERROR,
                        b"PING length != 8",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                if (hdr.flags & flags::ACK) == 0 {
                    if let Err(code) = guard.record_ping() {
                        push_goaway(write_buf, last_stream_id, code, b"PING flood");
                        let _ = flush_buf(stream, write_buf);
                        return Ok(());
                    }
                    let mut opaque = [0u8; 8];
                    opaque.copy_from_slice(&payload_buf[..8]);
                    push_ping_ack(write_buf, &opaque);
                    flush_buf(stream, write_buf)?;
                }
            }

            frame_type::WINDOW_UPDATE => {
                if hdr.length != 4 {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::FRAME_SIZE_ERROR,
                        b"WINDOW_UPDATE length != 4",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                let inc = u32::from_be_bytes([
                    payload_buf[0] & 0x7F,
                    payload_buf[1],
                    payload_buf[2],
                    payload_buf[3],
                ]);
                if inc == 0 {
                    if hdr.stream_id == 0 {
                        push_goaway(
                            write_buf,
                            last_stream_id,
                            error_code::PROTOCOL_ERROR,
                            b"zero WINDOW_UPDATE",
                        );
                        let _ = flush_buf(stream, write_buf);
                        return Ok(());
                    } else {
                        push_rst_stream(write_buf, hdr.stream_id, error_code::PROTOCOL_ERROR);
                        flush_buf(stream, write_buf)?;
                    }
                }
            }

            frame_type::PRIORITY => {
                if hdr.stream_id == 0 || hdr.length != 5 {
                    let code = if hdr.stream_id == 0 {
                        error_code::PROTOCOL_ERROR
                    } else {
                        error_code::FRAME_SIZE_ERROR
                    };
                    push_goaway(write_buf, last_stream_id, code, b"invalid PRIORITY");
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                let dep = u32::from_be_bytes([
                    payload_buf[0] & 0x7F,
                    payload_buf[1],
                    payload_buf[2],
                    payload_buf[3],
                ]);
                if dep == hdr.stream_id {
                    push_rst_stream(write_buf, hdr.stream_id, error_code::PROTOCOL_ERROR);
                    flush_buf(stream, write_buf)?;
                }
            }

            frame_type::RST_STREAM => {
                if hdr.stream_id == 0 || hdr.length != 4 {
                    let code = if hdr.stream_id == 0 {
                        error_code::PROTOCOL_ERROR
                    } else {
                        error_code::FRAME_SIZE_ERROR
                    };
                    push_goaway(write_buf, last_stream_id, code, b"invalid RST_STREAM");
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                active_streams.remove(&hdr.stream_id);
                // CVE-2023-44487 Rapid Reset defense.
                if let Err(code) = guard.record_rst_stream() {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        code,
                        b"rapid reset rate limit exceeded",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
            }

            frame_type::GOAWAY => {
                return Ok(());
            }

            frame_type::HEADERS => {
                if hdr.stream_id == 0 || (hdr.stream_id & 1) == 0 {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::PROTOCOL_ERROR,
                        b"invalid client stream id",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }

                let is_new_stream = !active_streams.contains_key(&hdr.stream_id);
                if is_new_stream {
                    if hdr.stream_id <= last_stream_id {
                        push_goaway(
                            write_buf,
                            last_stream_id,
                            error_code::PROTOCOL_ERROR,
                            b"non-monotonic stream id",
                        );
                        let _ = flush_buf(stream, write_buf);
                        return Ok(());
                    }
                    if let Err(code) = guard.check_concurrent_streams(active_streams.len()) {
                        push_rst_stream(write_buf, hdr.stream_id, code);
                        flush_buf(stream, write_buf)?;
                        continue;
                    }
                    last_stream_id = hdr.stream_id;
                    active_streams.insert(hdr.stream_id, InboundH2Stream::new());
                }

                let frag = match extract_headers_fragment(&hdr, &payload_buf) {
                    Ok(f) => f,
                    Err(code) => {
                        push_goaway(write_buf, last_stream_id, code, b"bad HEADERS frame");
                        let _ = flush_buf(stream, write_buf);
                        return Ok(());
                    }
                };
                if let Err(code) = guard.begin_header_block(frag.len()) {
                    push_goaway(write_buf, last_stream_id, code, b"header block too large");
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }

                let st = active_streams.get_mut(&hdr.stream_id).unwrap();
                st.header_block.extend_from_slice(frag);
                if (hdr.flags & flags::END_STREAM) != 0 {
                    st.end_stream = true;
                }

                if (hdr.flags & flags::END_HEADERS) == 0 {
                    continuation_stream = Some(hdr.stream_id);
                } else {
                    match decoder.decode(&st.header_block) {
                        Ok(decoded) => {
                            st.header_block.clear();
                            st.headers.extend(decoded);
                            st.headers_complete = true;
                        }
                        Err(code) => {
                            push_goaway(write_buf, last_stream_id, code, b"HPACK decode error");
                            let _ = flush_buf(stream, write_buf);
                            return Ok(());
                        }
                    }

                    if st.end_stream {
                        let finished = active_streams.remove(&hdr.stream_id).unwrap();
                        let reached_max = dispatch_h2_stream(
                            hdr.stream_id,
                            finished,
                            &mut slot_id,
                            isolate,
                            bytecode,
                            cas_archive_opt,
                            tenant_dir_opt,
                            static_assets_opt,
                            fuel_limit,
                            mem_limit,
                            peer_max_frame_size,
                            &mut resp_hdr_block,
                            write_buf,
                            max_requests_tracker,
                        );
                        flush_buf(stream, write_buf)?;
                        if reached_max {
                            push_goaway(write_buf, last_stream_id, error_code::NO_ERROR, b"");
                            let _ = flush_buf(stream, write_buf);
                            return Ok(());
                        }
                    }
                }
            }

            frame_type::CONTINUATION => {
                if continuation_stream != Some(hdr.stream_id) {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::PROTOCOL_ERROR,
                        b"unexpected CONTINUATION",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                if let Err(code) = guard.record_continuation(payload_buf.len()) {
                    push_goaway(write_buf, last_stream_id, code, b"CONTINUATION flood");
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                let st = active_streams.get_mut(&hdr.stream_id).unwrap();
                st.header_block.extend_from_slice(&payload_buf);
                if (hdr.flags & flags::END_HEADERS) != 0 {
                    continuation_stream = None;
                    match decoder.decode(&st.header_block) {
                        Ok(decoded) => {
                            st.header_block.clear();
                            st.headers.extend(decoded);
                            st.headers_complete = true;
                        }
                        Err(code) => {
                            push_goaway(write_buf, last_stream_id, code, b"HPACK decode error");
                            let _ = flush_buf(stream, write_buf);
                            return Ok(());
                        }
                    }
                    if st.end_stream {
                        let finished = active_streams.remove(&hdr.stream_id).unwrap();
                        let reached_max = dispatch_h2_stream(
                            hdr.stream_id,
                            finished,
                            &mut slot_id,
                            isolate,
                            bytecode,
                            cas_archive_opt,
                            tenant_dir_opt,
                            static_assets_opt,
                            fuel_limit,
                            mem_limit,
                            peer_max_frame_size,
                            &mut resp_hdr_block,
                            write_buf,
                            max_requests_tracker,
                        );
                        flush_buf(stream, write_buf)?;
                        if reached_max {
                            push_goaway(write_buf, last_stream_id, error_code::NO_ERROR, b"");
                            let _ = flush_buf(stream, write_buf);
                            return Ok(());
                        }
                    }
                }
            }

            frame_type::DATA => {
                if hdr.stream_id == 0 {
                    push_goaway(
                        write_buf,
                        last_stream_id,
                        error_code::PROTOCOL_ERROR,
                        b"DATA on stream 0",
                    );
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                let data = match extract_data_payload(&hdr, &payload_buf) {
                    Ok(d) => d,
                    Err(code) => {
                        push_goaway(write_buf, last_stream_id, code, b"bad DATA frame");
                        let _ = flush_buf(stream, write_buf);
                        return Ok(());
                    }
                };
                if data.is_empty()
                    && (hdr.flags & flags::END_STREAM) == 0
                    && let Err(code) = guard.record_empty_data()
                {
                    push_goaway(write_buf, last_stream_id, code, b"empty DATA flood");
                    let _ = flush_buf(stream, write_buf);
                    return Ok(());
                }
                if !data.is_empty() {
                    push_window_update(write_buf, 0, data.len() as u32);
                    push_window_update(write_buf, hdr.stream_id, data.len() as u32);
                }
                let Some(st) = active_streams.get_mut(&hdr.stream_id) else {
                    push_rst_stream(write_buf, hdr.stream_id, error_code::STREAM_CLOSED);
                    flush_buf(stream, write_buf)?;
                    continue;
                };
                if st.body.len().saturating_add(data.len()) > MAX_H2_REQUEST_BODY_BYTES {
                    active_streams.remove(&hdr.stream_id);
                    push_rst_stream(write_buf, hdr.stream_id, error_code::ENHANCE_YOUR_CALM);
                    flush_buf(stream, write_buf)?;
                    continue;
                }
                st.body.extend_from_slice(data);
                if (hdr.flags & flags::END_STREAM) != 0 {
                    st.end_stream = true;
                    let finished = active_streams.remove(&hdr.stream_id).unwrap();
                    let reached_max = dispatch_h2_stream(
                        hdr.stream_id,
                        finished,
                        &mut slot_id,
                        isolate,
                        bytecode,
                        cas_archive_opt,
                        tenant_dir_opt,
                        static_assets_opt,
                        fuel_limit,
                        mem_limit,
                        peer_max_frame_size,
                        &mut resp_hdr_block,
                        write_buf,
                        max_requests_tracker,
                    );
                    flush_buf(stream, write_buf)?;
                    if reached_max {
                        push_goaway(write_buf, last_stream_id, error_code::NO_ERROR, b"");
                        let _ = flush_buf(stream, write_buf);
                        return Ok(());
                    }
                } else if !write_buf.is_empty() {
                    flush_buf(stream, write_buf)?;
                }
            }

            _ => {
                // RFC 9113 Section 4.1: unknown extension frame types must be ignored.
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_h2_stream(
    stream_id: u32,
    req: InboundH2Stream,
    slot_id: &mut u32,
    isolate: &mut SliceIsolate,
    bytecode: &[u8],
    cas_archive_opt: Option<&slice_cas::MappedCasArchive>,
    tenant_dir_opt: Option<&Path>,
    static_assets_opt: Option<&slice_cas::StaticAssetTable>,
    fuel_limit: u64,
    mem_limit: usize,
    peer_max_frame_size: usize,
    resp_hdr_block: &mut Vec<u8>,
    write_buf: &mut Vec<u8>,
    max_requests_tracker: Option<(&AtomicUsize, usize)>,
) -> bool {
    let req_start = Instant::now();
    let mut method = "GET";
    let mut raw_path = "/";
    let mut authority = "";
    let mut raw_tenant = "";
    let mut if_none_match = "";
    let mut regular_headers: Vec<(&str, &str)> = Vec::with_capacity(req.headers.len());

    for (k, v) in &req.headers {
        match k.as_str() {
            ":method" => method = v.as_str(),
            ":path" => raw_path = v.as_str(),
            ":authority" => authority = v.as_str(),
            ":scheme" => {}
            name if name.starts_with(':') => {}
            name => {
                if name.eq_ignore_ascii_case("x-slice-tenant") {
                    raw_tenant = v.as_str();
                } else if name.eq_ignore_ascii_case("if-none-match") {
                    if_none_match = v.as_str();
                }
                regular_headers.push((name, v.as_str()));
            }
        }
    }
    if !authority.is_empty()
        && !regular_headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("host"))
    {
        regular_headers.push(("host", authority));
    }

    let (path, query) = match raw_path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_path, ""),
    };

    let sanitized_tenant = sanitize_tenant_id(raw_tenant);
    let tenant_id: &str = if sanitized_tenant.is_empty() {
        "tenant-default"
    } else {
        sanitized_tenant.as_ref()
    };

    // Zero-Stat static asset fast-path over HTTP/2.
    if let Some(static_table) = static_assets_opt
        && (method == "GET" || method == "HEAD")
        && let Some(asset) = static_table.resolve(path)
    {
        let is_304 = !if_none_match.is_empty()
            && (if_none_match == "*"
                || if_none_match.contains(&asset.etag_quoted)
                || if_none_match.trim_matches('"') == asset.etag_quoted.trim_matches('"'));
        let status = if is_304 { 304 } else { 200 };
        let mut hdrs = vec![
            ("etag".to_string(), asset.etag_quoted.clone()),
            (
                "cache-control".to_string(),
                "public, max-age=3600".to_string(),
            ),
            ("server".to_string(), "Slice-NexusJS/0.2".to_string()),
            ("x-slice-tenant".to_string(), tenant_id.to_string()),
        ];
        if !is_304 {
            hdrs.push(("content-type".to_string(), asset.content_type.clone()));
            hdrs.push((
                "content-length".to_string(),
                asset.payload.len().to_string(),
            ));
        }
        resp_hdr_block.clear();
        encode_response_headers(status, &hdrs, resp_hdr_block);
        let send_body = !is_304 && method != "HEAD" && !asset.payload.is_empty();
        push_headers_block(
            write_buf,
            stream_id,
            resp_hdr_block,
            !send_body,
            peer_max_frame_size,
        );
        if send_body {
            push_data_frames(
                write_buf,
                stream_id,
                &asset.payload,
                true,
                peer_max_frame_size,
            );
        }
        return check_max_requests(max_requests_tracker);
    }

    let req_ctx = slice_engine::HttpRequestContext {
        method,
        path,
        query,
        tenant_id,
        body: "",
        body_bytes: Some(&req.body),
        headers: &regular_headers,
    };

    *slot_id = slot_id.wrapping_add(1);
    isolate.reset_for_request(tenant_id, *slot_id, fuel_limit, mem_limit);

    let dynamic_cas = tenant_dir_opt.and_then(|td| resolve_tenant_cas_hotswap(td, tenant_id));
    let active_bytecode: &[u8] = dynamic_cas
        .as_ref()
        .map(|(bc, _)| bc.as_slice())
        .unwrap_or(bytecode);
    let active_cas: Option<&slice_cas::MappedCasArchive> = dynamic_cas
        .as_ref()
        .map(|(_, cas)| cas.as_ref())
        .or(cas_archive_opt);

    match isolate.execute_http_request_fast(active_bytecode, active_cas, &req_ctx) {
        Ok(outcome) => {
            let isolate_us = outcome.total_time_ns / 1_000;
            let total_us = (req_start.elapsed().as_nanos() / 1_000) as u64;
            let safe_ct = if slice_engine::is_valid_http_header_value(&outcome.content_type) {
                outcome.content_type.as_ref()
            } else {
                "application/octet-stream"
            };
            let body_bytes = outcome.body_bytes();
            let is_bodyless = matches!(outcome.status_code, 100..=199 | 204 | 304);
            let suppress_body = method == "HEAD" || is_bodyless;

            let mut hdrs: Vec<(String, String)> =
                Vec::with_capacity(8 + outcome.response_headers.len());
            if !is_bodyless {
                hdrs.push(("content-type".to_string(), safe_ct.to_string()));
                hdrs.push(("content-length".to_string(), body_bytes.len().to_string()));
            }
            for (k, v) in &outcome.response_headers {
                if slice_engine::is_valid_http_header_name(k)
                    && slice_engine::is_valid_http_header_value(v)
                    && !is_forbidden_custom_response_header(k)
                {
                    hdrs.push((k.to_ascii_lowercase(), v.clone()));
                }
            }
            hdrs.push(("server".to_string(), "Slice-NexusJS/0.2".to_string()));
            hdrs.push(("x-slice-tenant".to_string(), tenant_id.to_string()));
            hdrs.push(("x-slice-isolate-us".to_string(), isolate_us.to_string()));
            hdrs.push(("x-slice-total-us".to_string(), total_us.to_string()));
            hdrs.push((
                "x-slice-fuel-used".to_string(),
                outcome.fuel_consumed.to_string(),
            ));

            resp_hdr_block.clear();
            encode_response_headers(outcome.status_code, &hdrs, resp_hdr_block);
            let send_body = !suppress_body && !body_bytes.is_empty();
            push_headers_block(
                write_buf,
                stream_id,
                resp_hdr_block,
                !send_body,
                peer_max_frame_size,
            );
            if send_body {
                push_data_frames(write_buf, stream_id, body_bytes, true, peer_max_frame_size);
            }
        }
        Err(violation) => {
            let err_body = format!(
                "{{\"error\":\"sandbox_violation\",\"detail\":{}}}",
                serde_json::to_string(&violation.to_string())
                    .unwrap_or_else(|_| "\"violation\"".into())
            );
            let hdrs = vec![
                ("content-type".to_string(), "application/json".to_string()),
                ("content-length".to_string(), err_body.len().to_string()),
                ("server".to_string(), "Slice-NexusJS/0.2".to_string()),
            ];
            resp_hdr_block.clear();
            encode_response_headers(403, &hdrs, resp_hdr_block);
            push_headers_block(
                write_buf,
                stream_id,
                resp_hdr_block,
                false,
                peer_max_frame_size,
            );
            push_data_frames(
                write_buf,
                stream_id,
                err_body.as_bytes(),
                true,
                peer_max_frame_size,
            );
        }
    }

    check_max_requests(max_requests_tracker)
}

#[inline]
fn check_max_requests(max_requests_tracker: Option<(&AtomicUsize, usize)>) -> bool {
    if let Some((counter, max_reqs)) = max_requests_tracker {
        let prev = counter.fetch_add(1, Ordering::AcqRel);
        max_reqs > 0 && prev + 1 >= max_reqs
    } else {
        false
    }
}
