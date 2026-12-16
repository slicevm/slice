//! Wave 1 tests covering #269 (CLI conventions), #270 (host-side HTTPS client),
//! and #271 (config directory & credential store).

use serde_json::json;
use slice_cloud::cli::{
    CloudError, ExitCode, OutputMode, extract_common_flags, main as cloud_main,
};
use slice_cloud::credentials::{
    CREDENTIALS_SCHEMA_VERSION, CredentialStore, CredentialsFile, ProfileCredentials,
    RefreshedTokens, ResolvedAuth,
};
use slice_cloud::http::{
    CloudHttpClient, HttpClientConfig, HttpRequest, matches_no_proxy, parse_retry_after,
    redact_headers_for_trace, redact_json_secrets, validate_base_url,
};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

// P-256 X.509v3 test CA + localhost/127.0.0.1 server cert valid 2020-01-01 to 2049-12-31
const TEST_ROOT_CA_DER: &[u8] = &[
    0x30, 0x82, 0x01, 0x6c, 0x30, 0x82, 0x01, 0x12, 0xa0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x02, 0x10,
    0x00, 0x30, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02, 0x30, 0x1d, 0x31,
    0x1b, 0x30, 0x19, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x12, 0x53, 0x6c, 0x69, 0x63, 0x65, 0x20,
    0x54, 0x65, 0x73, 0x74, 0x20, 0x52, 0x6f, 0x6f, 0x74, 0x20, 0x43, 0x41, 0x30, 0x1e, 0x17, 0x0d,
    0x32, 0x30, 0x30, 0x31, 0x30, 0x31, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x5a, 0x17, 0x0d, 0x34,
    0x39, 0x31, 0x32, 0x33, 0x31, 0x32, 0x33, 0x35, 0x39, 0x35, 0x39, 0x5a, 0x30, 0x1d, 0x31, 0x1b,
    0x30, 0x19, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x12, 0x53, 0x6c, 0x69, 0x63, 0x65, 0x20, 0x54,
    0x65, 0x73, 0x74, 0x20, 0x52, 0x6f, 0x6f, 0x74, 0x20, 0x43, 0x41, 0x30, 0x59, 0x30, 0x13, 0x06,
    0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03,
    0x01, 0x07, 0x03, 0x42, 0x00, 0x04, 0x9e, 0x7b, 0xab, 0x85, 0x74, 0xeb, 0xa0, 0x49, 0xba, 0xf0,
    0xe4, 0x03, 0x87, 0x4b, 0x60, 0x9d, 0x24, 0xaf, 0x5b, 0x2d, 0xae, 0xfd, 0x37, 0x91, 0x4c, 0x0b,
    0x05, 0x24, 0xb1, 0x78, 0x5b, 0xb7, 0xaa, 0x3e, 0xd8, 0xc9, 0x9f, 0xf0, 0x79, 0xc7, 0x11, 0x2e,
    0xf7, 0x36, 0x9a, 0xb8, 0xac, 0x25, 0x86, 0x09, 0xb1, 0xad, 0xfa, 0x88, 0x19, 0x38, 0x1d, 0x11,
    0xb3, 0x90, 0xc9, 0xe5, 0xf9, 0xbb, 0xa3, 0x42, 0x30, 0x40, 0x30, 0x0f, 0x06, 0x03, 0x55, 0x1d,
    0x13, 0x01, 0x01, 0xff, 0x04, 0x05, 0x30, 0x03, 0x01, 0x01, 0xff, 0x30, 0x0e, 0x06, 0x03, 0x55,
    0x1d, 0x0f, 0x01, 0x01, 0xff, 0x04, 0x04, 0x03, 0x02, 0x01, 0x06, 0x30, 0x1d, 0x06, 0x03, 0x55,
    0x1d, 0x0e, 0x04, 0x16, 0x04, 0x14, 0x48, 0x17, 0x63, 0x74, 0x40, 0xab, 0xaa, 0x18, 0xe8, 0xa7,
    0x5f, 0x2a, 0xc2, 0xb0, 0x9b, 0xa9, 0x4b, 0x77, 0xd8, 0x14, 0x30, 0x0a, 0x06, 0x08, 0x2a, 0x86,
    0x48, 0xce, 0x3d, 0x04, 0x03, 0x02, 0x03, 0x48, 0x00, 0x30, 0x45, 0x02, 0x20, 0x3b, 0xc7, 0xf2,
    0x8a, 0xaa, 0xa5, 0xe8, 0xc1, 0x37, 0xdc, 0x7c, 0xbd, 0x2f, 0x84, 0xf3, 0xc1, 0x81, 0x35, 0xee,
    0x13, 0x5d, 0x68, 0x72, 0x82, 0x4e, 0xf0, 0xbe, 0x89, 0xf4, 0x20, 0xdd, 0xca, 0x02, 0x21, 0x00,
    0x89, 0xf8, 0x4a, 0x0a, 0x86, 0x0a, 0x57, 0x8f, 0x5b, 0x96, 0x9e, 0x27, 0x90, 0xa6, 0x3c, 0x47,
    0xaf, 0x7f, 0x48, 0x7f, 0xe0, 0x80, 0xed, 0xaa, 0x38, 0x34, 0xd2, 0x64, 0x80, 0x6f, 0x16, 0xa5,
];
const TEST_SERVER_CERT_DER: &[u8] = &[
    0x30, 0x82, 0x01, 0xb1, 0x30, 0x82, 0x01, 0x57, 0xa0, 0x03, 0x02, 0x01, 0x02, 0x02, 0x02, 0x10,
    0x01, 0x30, 0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02, 0x30, 0x1d, 0x31,
    0x1b, 0x30, 0x19, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x12, 0x53, 0x6c, 0x69, 0x63, 0x65, 0x20,
    0x54, 0x65, 0x73, 0x74, 0x20, 0x52, 0x6f, 0x6f, 0x74, 0x20, 0x43, 0x41, 0x30, 0x1e, 0x17, 0x0d,
    0x32, 0x30, 0x30, 0x31, 0x30, 0x31, 0x30, 0x30, 0x30, 0x30, 0x30, 0x30, 0x5a, 0x17, 0x0d, 0x34,
    0x39, 0x31, 0x32, 0x33, 0x31, 0x32, 0x33, 0x35, 0x39, 0x35, 0x39, 0x5a, 0x30, 0x14, 0x31, 0x12,
    0x30, 0x10, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x09, 0x6c, 0x6f, 0x63, 0x61, 0x6c, 0x68, 0x6f,
    0x73, 0x74, 0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06,
    0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00, 0x04, 0xcd, 0xa4, 0xe9,
    0x55, 0x58, 0x89, 0xe7, 0xc6, 0x5e, 0x05, 0xf0, 0x5f, 0x6e, 0xd0, 0x53, 0x4b, 0x4e, 0x16, 0x9a,
    0xa3, 0xbe, 0x45, 0x8c, 0x5d, 0x47, 0xe9, 0x54, 0x5b, 0x03, 0x5e, 0xec, 0x15, 0x71, 0xf8, 0x47,
    0xfc, 0xeb, 0x33, 0xde, 0xef, 0x4e, 0xc6, 0xdf, 0x32, 0x93, 0xdf, 0x22, 0x50, 0xf2, 0x8c, 0xbf,
    0xd3, 0xa3, 0x94, 0xa4, 0xf3, 0x57, 0xff, 0xa8, 0xb2, 0x5c, 0x7f, 0x12, 0x5c, 0xa3, 0x81, 0x8f,
    0x30, 0x81, 0x8c, 0x30, 0x09, 0x06, 0x03, 0x55, 0x1d, 0x13, 0x04, 0x02, 0x30, 0x00, 0x30, 0x0e,
    0x06, 0x03, 0x55, 0x1d, 0x0f, 0x01, 0x01, 0xff, 0x04, 0x04, 0x03, 0x02, 0x05, 0xa0, 0x30, 0x13,
    0x06, 0x03, 0x55, 0x1d, 0x25, 0x04, 0x0c, 0x30, 0x0a, 0x06, 0x08, 0x2b, 0x06, 0x01, 0x05, 0x05,
    0x07, 0x03, 0x01, 0x30, 0x1a, 0x06, 0x03, 0x55, 0x1d, 0x11, 0x04, 0x13, 0x30, 0x11, 0x82, 0x09,
    0x6c, 0x6f, 0x63, 0x61, 0x6c, 0x68, 0x6f, 0x73, 0x74, 0x87, 0x04, 0x7f, 0x00, 0x00, 0x01, 0x30,
    0x1d, 0x06, 0x03, 0x55, 0x1d, 0x0e, 0x04, 0x16, 0x04, 0x14, 0x86, 0x03, 0xe1, 0xe2, 0x8a, 0x26,
    0x16, 0x3f, 0x55, 0xb8, 0x3e, 0xaa, 0x31, 0x2a, 0xca, 0x3e, 0xd3, 0x65, 0x04, 0xbf, 0x30, 0x1f,
    0x06, 0x03, 0x55, 0x1d, 0x23, 0x04, 0x18, 0x30, 0x16, 0x80, 0x14, 0x48, 0x17, 0x63, 0x74, 0x40,
    0xab, 0xaa, 0x18, 0xe8, 0xa7, 0x5f, 0x2a, 0xc2, 0xb0, 0x9b, 0xa9, 0x4b, 0x77, 0xd8, 0x14, 0x30,
    0x0a, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02, 0x03, 0x48, 0x00, 0x30, 0x45,
    0x02, 0x21, 0x00, 0xf7, 0x2d, 0xf4, 0x6c, 0xf0, 0x37, 0x42, 0x96, 0xe9, 0x1d, 0x39, 0xbe, 0xa9,
    0x96, 0x19, 0x80, 0x5d, 0x6d, 0x83, 0xb6, 0xc0, 0x0a, 0xec, 0x40, 0x08, 0x8a, 0xf8, 0x45, 0xf2,
    0xd6, 0x30, 0x1e, 0x02, 0x20, 0x69, 0x67, 0xce, 0x04, 0x69, 0xf0, 0xec, 0xac, 0xcb, 0x45, 0x57,
    0x43, 0x22, 0x6a, 0x5f, 0x0f, 0x98, 0x1a, 0xf5, 0x10, 0x2a, 0x7b, 0x65, 0xb7, 0x4e, 0x54, 0x2c,
    0x39, 0x16, 0xd6, 0x0b, 0x8e,
];
const TEST_SERVER_KEY_DER: &[u8] = &[
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02,
    0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x04, 0x6d, 0x30, 0x6b, 0x02,
    0x01, 0x01, 0x04, 0x20, 0x85, 0x70, 0x8c, 0xa7, 0xe2, 0xdb, 0xd1, 0x7d, 0x7d, 0xf1, 0x75, 0x61,
    0x7b, 0x2e, 0x93, 0x6d, 0x0c, 0xd1, 0x45, 0x19, 0xa6, 0xfe, 0x14, 0xc9, 0x6c, 0x5f, 0x32, 0xf4,
    0xab, 0x3b, 0x3d, 0x2a, 0xa1, 0x44, 0x03, 0x42, 0x00, 0x04, 0xcd, 0xa4, 0xe9, 0x55, 0x58, 0x89,
    0xe7, 0xc6, 0x5e, 0x05, 0xf0, 0x5f, 0x6e, 0xd0, 0x53, 0x4b, 0x4e, 0x16, 0x9a, 0xa3, 0xbe, 0x45,
    0x8c, 0x5d, 0x47, 0xe9, 0x54, 0x5b, 0x03, 0x5e, 0xec, 0x15, 0x71, 0xf8, 0x47, 0xfc, 0xeb, 0x33,
    0xde, 0xef, 0x4e, 0xc6, 0xdf, 0x32, 0x93, 0xdf, 0x22, 0x50, 0xf2, 0x8c, 0xbf, 0xd3, 0xa3, 0x94,
    0xa4, 0xf3, 0x57, 0xff, 0xa8, 0xb2, 0x5c, 0x7f, 0x12, 0x5c,
];

fn der_to_pem_cert(der: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for chunk in der.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        b64.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        b64.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        b64.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        b64.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
    for line in b64.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(line).unwrap());
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem
}

fn make_temp_dir(tag: &str) -> std::path::PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "slice_cloud_test_{}_{}_{}",
        tag,
        std::process::id(),
        n
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sample_profile(token: &str, access_exp: u64, refresh_exp: u64) -> ProfileCredentials {
    ProfileCredentials {
        api_url: "https://api.slicevm.com".to_string(),
        account_id: "acc_test_123".to_string(),
        email: "dev@example.com".to_string(),
        access_token: token.to_string(),
        access_expires_at: access_exp,
        refresh_token: "rt_initial_secret".to_string(),
        refresh_expires_at: refresh_exp,
        scopes: vec!["account:read".to_string(), "functions:write".to_string()],
        created_at: 1_700_000_000,
        device_name: None,
    }
}

#[test]
fn test_issue_269_cli_conventions_exit_codes_tty_and_json_errors() {
    assert_eq!(cloud_main(&["help".to_string()]), ExitCode::Ok.as_i32());
    assert_eq!(
        cloud_main(&["nope".to_string()]),
        ExitCode::UsageOrConfirm.as_i32()
    );
    assert_eq!(
        cloud_main(&["login".to_string(), "--unknown-flag".to_string()]),
        ExitCode::UsageOrConfirm.as_i32()
    );

    // OutputMode interactivity & NO_COLOR
    let tty_mode = OutputMode::from_parts(false, false, false, true, true, true, false);
    assert!(tty_mode.is_interactive());
    assert!(tty_mode.color);
    assert_eq!(tty_mode.check_destructive_confirmation("delete"), Ok(false));

    let no_color_mode = OutputMode::from_parts(false, false, false, true, true, true, true);
    assert!(!no_color_mode.color);

    let non_tty = OutputMode::from_parts(false, false, false, false, false, false, false);
    assert!(!non_tty.is_interactive());
    let err = non_tty
        .check_destructive_confirmation("delete server")
        .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::UsageOrConfirm);
    assert!(err.message.contains("--yes"));

    let non_tty_yes = OutputMode::from_parts(true, true, false, false, false, false, false);
    assert_eq!(
        non_tty_yes.check_destructive_confirmation("delete server"),
        Ok(true)
    );

    // Stable JSON error shape
    let api_err = CloudError::new("plan_stale", "plan hash changed", ExitCode::Conflict)
        .with_request_id(Some("req_abc123".to_string()));
    let j = api_err.to_json_value();
    assert_eq!(j["error"]["code"], "plan_stale");
    assert_eq!(
        j["error"]["message"],
        "plan hash changed (request_id: req_abc123)"
    );

    // Common flags: both --profile=work and --profile work
    let (f1, r1) =
        extract_common_flags(&["--profile=work".to_string(), "whoami".to_string()]).unwrap();
    assert_eq!(f1.profile.as_deref(), Some("work"));
    assert_eq!(r1, vec!["whoami".to_string()]);
    let (f2, r2) = extract_common_flags(&[
        "--profile".to_string(),
        "staging".to_string(),
        "--json".to_string(),
        "whoami".to_string(),
    ])
    .unwrap();
    assert_eq!(f2.profile.as_deref(), Some("staging"));
    assert!(f2.json);
    assert_eq!(r2, vec!["whoami".to_string()]);
}

#[test]
fn test_issue_270_tls_https_roundtrip_chunked_426_retries_proxy_and_redaction() {
    // 1. Base URL policy: plaintext http:// rejected except loopback
    assert!(validate_base_url("https://api.slicevm.com").is_ok());
    assert!(validate_base_url("http://127.0.0.1:8080").is_ok());
    assert!(validate_base_url("http://localhost:8080").is_ok());
    assert!(validate_base_url("http://[::1]:8080").is_ok());
    assert!(validate_base_url("http://api.slicevm.com").is_err());

    // 2. Redaction
    let redacted = redact_json_secrets(&json!({
        "accessToken": "slice_live_secret123",
        "refresh_token": "rt_999",
        "nested": { "clientSecret": "xyz", "email": "dev@example.com" }
    }));
    assert_eq!(redacted["accessToken"], "[REDACTED]");
    assert_eq!(redacted["refresh_token"], "[REDACTED]");
    assert_eq!(redacted["nested"]["clientSecret"], "[REDACTED]");
    assert_eq!(redacted["nested"]["email"], "dev@example.com");

    let rh = redact_headers_for_trace(&[
        (
            "Authorization".to_string(),
            "Bearer slice_live_abc".to_string(),
        ),
        ("Accept".to_string(), "application/json".to_string()),
    ]);
    assert_eq!(rh[0].1, "[REDACTED]");
    assert_eq!(rh[1].1, "application/json");

    // 3. NO_PROXY and Retry-After parsing
    assert!(matches_no_proxy(
        "api.slicevm.com",
        443,
        Some(".slicevm.com")
    ));
    assert!(matches_no_proxy("localhost", 8080, Some("localhost:8080")));
    assert!(!matches_no_proxy("localhost", 9090, Some("localhost:8080")));
    assert_eq!(parse_retry_after("12", 1000), Some(Duration::from_secs(12)));
    assert_eq!(
        parse_retry_after("999", 1000),
        Some(Duration::from_secs(60))
    );

    // 4. Real in-process TLS 1.3 server with custom PEM CA via SSL_CERT_FILE
    let tmp = make_temp_dir("tls");
    let ca_pem_path = tmp.join("test-ca.pem");
    std::fs::write(&ca_pem_path, der_to_pem_cert(TEST_ROOT_CA_DER)).unwrap();

    let tls_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls_port = tls_listener.local_addr().unwrap().port();
    let srv_handle = std::thread::spawn(move || {
        let cert = rustls::pki_types::CertificateDer::from(TEST_SERVER_CERT_DER.to_vec());
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(
            rustls::pki_types::PrivatePkcs8KeyDer::from(TEST_SERVER_KEY_DER.to_vec()),
        );
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let srv_cfg = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .unwrap(),
        );
        // Handle 3 sequential HTTPS requests:
        // (1) JSON OK with Slice-CLI-Latest
        // (2) Chunked response
        // (3) HTTP 426 cli_outdated
        for idx in 0..3 {
            let (tcp, _) = tls_listener.accept().unwrap();
            let conn = rustls::ServerConnection::new(Arc::clone(&srv_cfg)).unwrap();
            let mut tls = rustls::StreamOwned::new(conn, tcp);
            let mut buf = [0u8; 4096];
            let n = tls.read(&mut buf).unwrap_or(0);
            let req_txt = String::from_utf8_lossy(&buf[..n]);
            assert!(req_txt.contains("User-Agent: slice-cli/"));
            assert!(req_txt.contains("Slice-CLI-Version: "));
            let resp = match idx {
                0 => "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nx-slice-request-id: req_tls_1\r\nSlice-CLI-Latest: 9.9.9\r\nContent-Length: 14\r\n\r\n{\"ok\":true}\r\n ".to_string(),
                1 => "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: application/json\r\n\r\n8\r\n{\"chunk\"\r\n7\r\n:true}\n\r\n0\r\n\r\n".to_string(),
                _ => {
                    let body = r#"{"error":{"code":"cli_outdated","message":"please update","minVersion":"0.99.0"}}"#;
                    format!(
                        "HTTP/1.1 426 Upgrade Required\r\nx-slice-request-id: req_426\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    )
                }
            };
            let _ = tls.write_all(resp.as_bytes());
            let _ = tls.flush();
        }
    });

    let cfg = HttpClientConfig {
        base_url: format!("https://127.0.0.1:{}", tls_port),
        connect_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(5),
        max_attempts: 3,
        retry_base_delay: Duration::from_millis(10),
        ssl_cert_file: Some(ca_pem_path.to_string_lossy().to_string()),
        https_proxy: None,
        no_proxy: None,
        trace_enabled: false,
        cli_version: "0.16.0".to_string(),
    };
    let store = CredentialStore::from_dir(tmp.join("cfg"));
    let client = CloudHttpClient::new(cfg).unwrap().with_store(store.clone());

    let r1 = client
        .send(&HttpRequest::get("/v1/manage/me").with_bearer("slice_live_test"))
        .unwrap();
    assert_eq!(r1.status, 200);
    assert_eq!(r1.request_id().as_deref(), Some("req_tls_1"));
    let v1: serde_json::Value = r1.json().unwrap();
    assert_eq!(v1["ok"], true);
    assert_eq!(
        store
            .load_state()
            .unwrap()
            .last_seen_latest_version
            .as_deref(),
        Some("9.9.9")
    );

    let r2 = client.send(&HttpRequest::get("/v1/chunked")).unwrap();
    let v2: serde_json::Value = r2.json().unwrap();
    assert_eq!(v2["chunk"], true);

    let err_426 = client.send(&HttpRequest::get("/v1/old")).unwrap_err();
    assert_eq!(err_426.code, "cli_outdated");
    assert_eq!(err_426.exit_code, ExitCode::Unexpected);
    assert!(err_426.formatted_message().contains("0.99.0"));
    assert!(err_426.formatted_message().contains("req_426"));

    srv_handle.join().unwrap();

    // 5. Retries on 503/429 with Idempotency-Key vs NO retry on POST without key, plus oversize rejection
    let retry_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let retry_port = retry_listener.local_addr().unwrap().port();
    let seen_calls = Arc::new(AtomicUsize::new(0));
    let seen_calls_srv = Arc::clone(&seen_calls);
    let retry_srv = std::thread::spawn(move || {
        // Call 1: 503 with Retry-After: 0; Call 2: 200 OK (same Idempotency-Key)
        // Call 3: POST without key -> 503 (must NOT retry)
        // Call 4: Oversize Content-Length > 16 MiB
        let mut first_key = String::new();
        for seq in 0..4 {
            let (mut tcp, _) = retry_listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = tcp.read(&mut buf).unwrap_or(0);
            let txt = String::from_utf8_lossy(&buf[..n]);
            seen_calls_srv.fetch_add(1, Ordering::SeqCst);
            if seq == 0 {
                for line in txt.lines() {
                    if let Some(k) = line.strip_prefix("Idempotency-Key: ") {
                        first_key = k.trim().to_string();
                    }
                }
                let _ = tcp.write_all(b"HTTP/1.1 503 Service Unavailable\r\nRetry-After: 0\r\nContent-Length: 2\r\n\r\n{}");
            } else if seq == 1 {
                assert!(txt.contains(&format!("Idempotency-Key: {}", first_key)));
                let _ =
                    tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"retried\":1}");
            } else if seq == 2 {
                let _ = tcp
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 2\r\n\r\n{}");
            } else {
                let _ = tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20000000\r\n\r\n");
            }
            let _ = tcp.flush();
        }
    });

    let retry_client = CloudHttpClient::new(HttpClientConfig {
        base_url: format!("http://127.0.0.1:{}", retry_port),
        connect_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(5),
        max_attempts: 4,
        retry_base_delay: Duration::from_millis(5),
        ssl_cert_file: None,
        https_proxy: None,
        no_proxy: None,
        trace_enabled: false,
        cli_version: "0.16.0".to_string(),
    })
    .unwrap();

    let idem_key = CloudHttpClient::generate_idempotency_key();
    let ok_retry = retry_client
        .send(
            &HttpRequest::post_json("/v1/manage/functions/f/versions", &json!({"a":1}))
                .unwrap()
                .with_idempotency_key(idem_key),
        )
        .unwrap();
    assert_eq!(ok_retry.json::<serde_json::Value>().unwrap()["retried"], 1);
    assert_eq!(seen_calls.load(Ordering::SeqCst), 2);

    // Non-idempotent POST without key must NOT retry
    let no_retry_err = retry_client
        .send(&HttpRequest::post_json("/v1/functions/f/invoke", &json!({})).unwrap())
        .unwrap_err();
    assert_eq!(no_retry_err.exit_code, ExitCode::Network);
    assert_eq!(seen_calls.load(Ordering::SeqCst), 3);

    // Oversize >16 MiB response rejected
    let big_err = retry_client
        .send(&HttpRequest::get("/v1/huge"))
        .unwrap_err();
    assert_eq!(big_err.code, "response_too_large");

    retry_srv.join().unwrap();

    // 6. HTTPS_PROXY CONNECT tunnel with Basic auth
    let proxy_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_port = proxy_listener.local_addr().unwrap().port();
    let target_tls_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let target_tls_port = target_tls_listener.local_addr().unwrap().port();

    let proxy_srv = std::thread::spawn(move || {
        let (mut client_tcp, _) = proxy_listener.accept().unwrap();
        let mut buf = [0u8; 2048];
        let n = client_tcp.read(&mut buf).unwrap();
        let req_str = String::from_utf8_lossy(&buf[..n]);
        assert!(req_str.starts_with(&format!("CONNECT 127.0.0.1:{} HTTP/1.1", target_tls_port)));
        assert!(req_str.contains("Proxy-Authorization: Basic "));
        client_tcp
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .unwrap();
        client_tcp.flush().unwrap();

        let mut upstream = std::net::TcpStream::connect(("127.0.0.1", target_tls_port)).unwrap();
        let mut c_read = client_tcp.try_clone().unwrap();
        let mut u_write = upstream.try_clone().unwrap();
        let t1 = std::thread::spawn(move || {
            let _ = std::io::copy(&mut c_read, &mut u_write);
        });
        let _ = std::io::copy(&mut upstream, &mut client_tcp);
        let _ = t1.join();
    });

    let target_srv = std::thread::spawn(move || {
        let cert = rustls::pki_types::CertificateDer::from(TEST_SERVER_CERT_DER.to_vec());
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(
            rustls::pki_types::PrivatePkcs8KeyDer::from(TEST_SERVER_KEY_DER.to_vec()),
        );
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let srv_cfg = Arc::new(
            rustls::ServerConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(vec![cert], key)
                .unwrap(),
        );
        let (tcp, _) = target_tls_listener.accept().unwrap();
        let conn = rustls::ServerConnection::new(srv_cfg).unwrap();
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let mut buf = [0u8; 4096];
        let _ = tls.read(&mut buf);
        let _ = tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\n\r\n{\"proxied\":true}");
        let _ = tls.flush();
    });

    let proxied_client = CloudHttpClient::new(HttpClientConfig {
        base_url: format!("https://127.0.0.1:{}", target_tls_port),
        connect_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(5),
        max_attempts: 1,
        retry_base_delay: Duration::from_millis(5),
        ssl_cert_file: Some(ca_pem_path.to_string_lossy().to_string()),
        https_proxy: Some(format!("http://alice:s3cr3t@127.0.0.1:{}", proxy_port)),
        no_proxy: None,
        trace_enabled: false,
        cli_version: "0.16.0".to_string(),
    })
    .unwrap();
    let pr = proxied_client.send(&HttpRequest::get("/v1/ping")).unwrap();
    assert_eq!(pr.json::<serde_json::Value>().unwrap()["proxied"], true);
    target_srv.join().unwrap();
    proxy_srv.join().unwrap();

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_issue_271_credential_store_atomic_fail_closed_and_concurrent_single_refresh() {
    let tmp = make_temp_dir("creds");
    let store = CredentialStore::from_dir(tmp.clone());

    // 1. Save & load roundtrip + profile switching
    let mut profiles = BTreeMap::new();
    profiles.insert(
        "default".to_string(),
        sample_profile("slice_live_default", 2_000_000_000, 2_100_000_000),
    );
    profiles.insert(
        "work".to_string(),
        sample_profile("slice_live_work", 2_000_000_000, 2_100_000_000),
    );
    let file = CredentialsFile {
        version: CREDENTIALS_SCHEMA_VERSION,
        default: "default".to_string(),
        profiles,
    };
    store.save_credentials(&file).unwrap();
    assert_eq!(store.load_credentials().unwrap().unwrap(), file);

    // Profile selection via CLI flag
    let auth_work = store.resolve_auth(Some("work")).unwrap();
    assert_eq!(auth_work.bearer_token(), "slice_live_work");
    assert!(!auth_work.is_api_key());

    // 2. Concurrent refresh across 2 threads under credentials.lock calls refresh_fn EXACTLY ONCE
    let mut expiring = file.clone();
    expiring
        .profiles
        .get_mut("default")
        .unwrap()
        .access_expires_at = 1_000_100;
    store.save_credentials(&expiring).unwrap();

    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let s1 = store.clone();
    let s2 = store.clone();
    let c1 = Arc::clone(&refresh_calls);
    let c2 = Arc::clone(&refresh_calls);

    let t1 = std::thread::spawn(move || {
        s1.resolve_fresh_auth(None, 1_000_000, |_| {
            c1.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(80));
            Ok(RefreshedTokens {
                access_token: "slice_live_refreshed_once".to_string(),
                access_expires_at: 1_086_400,
                refresh_token: "rt_rotated_2".to_string(),
                refresh_expires_at: 1_900_000,
            })
        })
        .unwrap()
    });
    let t2 = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(15));
        s2.resolve_fresh_auth(None, 1_000_000, |_| {
            c2.fetch_add(1, Ordering::SeqCst);
            Ok(RefreshedTokens {
                access_token: "slice_live_should_not_run".to_string(),
                access_expires_at: 1_086_400,
                refresh_token: "rt_should_not_run".to_string(),
                refresh_expires_at: 1_900_000,
            })
        })
        .unwrap()
    });

    let a1 = t1.join().unwrap();
    let a2 = t2.join().unwrap();
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 1);
    assert_eq!(a1.bearer_token(), "slice_live_refreshed_once");
    assert_eq!(a2.bearer_token(), "slice_live_refreshed_once");

    // 3. Corrupt credentials.json fails closed
    std::fs::write(store.credentials_path(), "{not valid json").unwrap();
    let corrupt_err = store.load_credentials().unwrap_err();
    assert_eq!(corrupt_err.code, "credentials_corrupt");
    assert_eq!(corrupt_err.exit_code, ExitCode::Auth);

    // 4. Unsupported schema version fails closed
    std::fs::write(
        store.credentials_path(),
        r#"{"version":99,"default":"default","profiles":{}}"#,
    )
    .unwrap();
    let ver_err = store.load_credentials().unwrap_err();
    assert_eq!(ver_err.code, "credentials_unsupported_version");

    // 5. Unix 0644 insecure permissions fail closed with chmod 600 hint
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        store.save_credentials(&file).unwrap();
        std::fs::set_permissions(
            store.credentials_path(),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let perm_err = store.load_credentials().unwrap_err();
        assert_eq!(perm_err.code, "credentials_insecure_permissions");
        assert!(perm_err.message.contains("chmod 600"));
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_issue_271_env_precedence_via_child_process() {
    if std::env::var("SLICE_CLOUD_ENV_PREC_CHILD").is_ok() {
        let dir = slice_cloud::credentials::resolve_config_dir().unwrap();
        let store = CredentialStore::from_dir(dir);
        let auth = store.resolve_auth(None).unwrap();
        match auth {
            ResolvedAuth::ApiKey { token } => println!("APIKEY:{}", token),
            ResolvedAuth::Profile {
                profile_name,
                creds,
            } => println!("PROFILE:{}:{}", profile_name, creds.access_token),
        }
        return;
    }

    let tmp = make_temp_dir("env_prec");
    let store = CredentialStore::from_dir(tmp.clone());
    let mut profiles = BTreeMap::new();
    profiles.insert(
        "default".to_string(),
        sample_profile("slice_live_def", 2_000_000_000, 2_100_000_000),
    );
    profiles.insert(
        "prod".to_string(),
        sample_profile("slice_live_prod", 2_000_000_000, 2_100_000_000),
    );
    store
        .save_credentials(&CredentialsFile {
            version: CREDENTIALS_SCHEMA_VERSION,
            default: "default".to_string(),
            profiles,
        })
        .unwrap();

    // Case A: SLICE_API_KEY overrides everything
    let out_key = std::process::Command::new(std::env::current_exe().unwrap())
        .env("SLICE_CLOUD_ENV_PREC_CHILD", "1")
        .env("SLICE_CONFIG_DIR", &tmp)
        .env("SLICE_PROFILE", "prod")
        .env("SLICE_API_KEY", "slice_live_ci_override")
        .arg("--exact")
        .arg("test_issue_271_env_precedence_via_child_process")
        .arg("--nocapture")
        .output()
        .unwrap();
    assert!(out_key.status.success());
    assert!(String::from_utf8_lossy(&out_key.stdout).contains("APIKEY:slice_live_ci_override"));

    // Case B: SLICE_PROFILE selects named profile when SLICE_API_KEY is unset
    let out_prof = std::process::Command::new(std::env::current_exe().unwrap())
        .env("SLICE_CLOUD_ENV_PREC_CHILD", "1")
        .env("SLICE_CONFIG_DIR", &tmp)
        .env("SLICE_PROFILE", "prod")
        .env_remove("SLICE_API_KEY")
        .arg("--exact")
        .arg("test_issue_271_env_precedence_via_child_process")
        .arg("--nocapture")
        .output()
        .unwrap();
    assert!(out_prof.status.success());
    assert!(String::from_utf8_lossy(&out_prof.stdout).contains("PROFILE:prod:slice_live_prod"));

    let _ = std::fs::remove_dir_all(&tmp);
}
