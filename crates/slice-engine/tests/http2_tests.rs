use crate::http2::frame::{
    CLIENT_PREFACE, DEFAULT_MAX_FRAME_SIZE, error_code, flags, flush_buf, frame_type,
    push_data_frames, push_headers_block, push_settings, push_settings_ack, read_frame,
    settings_id,
};
use crate::http2::guard::{
    H2AbuseGuard, MAX_CONTINUATION_FRAMES, MAX_EMPTY_DATA_FRAMES, MAX_PING_FRAMES,
    MAX_RST_STREAMS_PER_CONN, MAX_SETTINGS_FRAMES,
};
use crate::http2::hpack::{HpackDecoder, encode_headers, encode_response_headers, huffman_decode};
use crate::http2::{H2ClientConn, H2Request};
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

#[test]
fn hpack_static_opcodes_dynamic_table_and_huffman_roundtrip() {
    let mut encoded = Vec::new();
    encode_headers(
        &[
            (":method", "GET"),
            (":scheme", "https"),
            (":authority", "api.slicevm.com"),
            (":path", "/v1/items?a=1"),
            ("x-custom-trace", "trace-123"),
        ],
        &mut encoded,
    );
    // `:method GET` = 0x82, `:scheme https` = 0x87
    assert_eq!(encoded[0], 0x82);
    assert_eq!(encoded[1], 0x87);

    let mut dec = HpackDecoder::default();
    let decoded = dec.decode(&encoded).expect("hpack decode");
    assert_eq!(decoded[0], (":method".into(), "GET".into()));
    assert_eq!(decoded[1], (":scheme".into(), "https".into()));
    assert_eq!(decoded[2], (":authority".into(), "api.slicevm.com".into()));
    assert_eq!(decoded[3], (":path".into(), "/v1/items?a=1".into()));
    assert_eq!(decoded[4], ("x-custom-trace".into(), "trace-123".into()));

    // Response header encoder skips forbidden HTTP/1.1 connection headers and uses single-byte :status 200 (0x88).
    let mut resp_enc = Vec::new();
    encode_response_headers(
        200,
        &[
            ("Connection".into(), "keep-alive".into()),
            ("Content-Type".into(), "application/json".into()),
        ],
        &mut resp_enc,
    );
    assert_eq!(resp_enc[0], 0x88);
    let resp_dec = dec.decode(&resp_enc).expect("resp decode");
    assert!(resp_dec.iter().all(|(k, _)| k != "connection"));
    assert!(
        resp_dec
            .iter()
            .any(|(k, v)| k == "content-type" && v == "application/json")
    );

    // RFC 7541 Appendix C.4.1 Huffman vector: "www.example.com"
    let huff_www = [
        0xf1, 0xe3, 0xc2, 0xe5, 0xf2, 0x3a, 0x6b, 0xa0, 0xab, 0x90, 0xf4, 0xff,
    ];
    let plain = huffman_decode(&huff_www, 1024).expect("rfc7541 huffman");
    assert_eq!(plain, b"www.example.com");

    // Invalid non-1s padding must be rejected with COMPRESSION_ERROR.
    assert_eq!(
        huffman_decode(&[0x00], 64),
        Err(error_code::COMPRESSION_ERROR)
    );
}

#[test]
fn h2_abuse_guard_enforces_rapid_reset_continuation_and_flood_limits() {
    let mut g = H2AbuseGuard::new(100, 16_384);
    assert_eq!(g.check_concurrent_streams(99), Ok(()));
    assert_eq!(
        g.check_concurrent_streams(100),
        Err(error_code::REFUSED_STREAM)
    );

    // CVE-2023-44487 Rapid Reset
    for _ in 0..MAX_RST_STREAMS_PER_CONN {
        assert_eq!(g.record_rst_stream(), Ok(()));
    }
    assert_eq!(g.record_rst_stream(), Err(error_code::ENHANCE_YOUR_CALM));

    // CONTINUATION flood
    g.begin_header_block(128).unwrap();
    for _ in 0..MAX_CONTINUATION_FRAMES {
        assert_eq!(g.record_continuation(64), Ok(()));
    }
    assert_eq!(
        g.record_continuation(64),
        Err(error_code::ENHANCE_YOUR_CALM)
    );

    // Empty DATA / PING / SETTINGS floods
    for _ in 0..MAX_EMPTY_DATA_FRAMES {
        assert_eq!(g.record_empty_data(), Ok(()));
    }
    assert_eq!(g.record_empty_data(), Err(error_code::ENHANCE_YOUR_CALM));

    for _ in 0..MAX_PING_FRAMES {
        assert_eq!(g.record_ping(), Ok(()));
    }
    assert_eq!(g.record_ping(), Err(error_code::ENHANCE_YOUR_CALM));

    for _ in 0..MAX_SETTINGS_FRAMES {
        assert_eq!(g.record_settings(), Ok(()));
    }
    assert_eq!(g.record_settings(), Err(error_code::ENHANCE_YOUR_CALM));
}

#[test]
fn h2_client_multiplexes_32_concurrent_streams_over_single_tcp_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().unwrap();
    let accepted_conns = Arc::new(AtomicUsize::new(0));
    let accepted_srv = Arc::clone(&accepted_conns);

    let srv_thread = thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("accept");
        accepted_srv.fetch_add(1, Ordering::SeqCst);

        let mut preface = [0u8; 24];
        sock.read_exact(&mut preface).expect("preface");
        assert_eq!(&preface, CLIENT_PREFACE);

        let mut wbuf = Vec::new();
        push_settings(&mut wbuf, &[(settings_id::MAX_CONCURRENT_STREAMS, 100)]);
        flush_buf(&mut sock, &mut wbuf).unwrap();

        let mut pbuf = Vec::new();
        let mut dec = HpackDecoder::default();
        let mut received: Vec<(u32, String)> = Vec::new();

        while received.len() < 32 {
            let hdr = read_frame(&mut sock, &mut pbuf, DEFAULT_MAX_FRAME_SIZE)
                .unwrap()
                .unwrap();
            match hdr.frame_type {
                frame_type::SETTINGS => {
                    if (hdr.flags & flags::ACK) == 0 {
                        push_settings_ack(&mut wbuf);
                        flush_buf(&mut sock, &mut wbuf).unwrap();
                    }
                }
                frame_type::HEADERS => {
                    let hdrs = dec.decode(&pbuf).unwrap();
                    let path = hdrs
                        .iter()
                        .find(|(k, _)| k == ":path")
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default();
                    received.push((hdr.stream_id, path));
                }
                _ => {}
            }
        }

        // Reply in reverse order to prove full out-of-order stream demultiplexing!
        let mut hblock = Vec::new();
        for (sid, path) in received.into_iter().rev() {
            let body = format!("ok:{}", path);
            hblock.clear();
            encode_response_headers(
                200,
                &[
                    ("content-type".into(), "text/plain".into()),
                    ("content-length".into(), body.len().to_string()),
                ],
                &mut hblock,
            );
            push_headers_block(&mut wbuf, sid, &hblock, false, DEFAULT_MAX_FRAME_SIZE);
            push_data_frames(
                &mut wbuf,
                sid,
                body.as_bytes(),
                true,
                DEFAULT_MAX_FRAME_SIZE,
            );
        }
        flush_buf(&mut sock, &mut wbuf).unwrap();
        let _ = sock.shutdown(std::net::Shutdown::Write);
        let mut drain = [0u8; 256];
        while sock.read(&mut drain).unwrap_or(0) > 0 {}
    });

    let tcp = TcpStream::connect(addr).expect("connect");
    let mut client = H2ClientConn::handshake(tcp).expect("h2 handshake");

    let paths: Vec<String> = (0..32).map(|i| format!("/item/{}", i)).collect();
    let reqs: Vec<H2Request<'_>> = paths
        .iter()
        .map(|p| H2Request {
            method: "GET",
            scheme: "http",
            authority: "localhost",
            path: p.as_str(),
            headers: &[],
            body: &[],
        })
        .collect();

    let responses = client
        .round_trip_batch(&reqs, 1024 * 1024)
        .expect("32-stream batch");
    assert_eq!(responses.len(), 32);
    for (i, r) in responses.iter().enumerate() {
        assert_eq!(r.status, 200);
        assert_eq!(String::from_utf8_lossy(&r.body), format!("ok:/item/{}", i));
    }
    assert_eq!(
        accepted_conns.load(Ordering::SeqCst),
        1,
        "all 32 streams must multiplex over 1 single connection"
    );

    drop(client);
    srv_thread.join().unwrap();
}
