//! Host-side blocking HTTPS/1.1 client for the Slice Cloud control plane (#270).
//!
//! Built strictly on crates already linked by the workspace (`std::net::TcpStream`, `rustls`,
//! `ring`, `webpki-roots`, `rustls-pki-types`, `serde_json`). Completely separate from the
//! guest outbound network stack in `slice-engine`.

use crate::cli::{CloudError, ExitCode};
use crate::credentials::{CredentialStore, now_unix_secs};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Default Slice Cloud control-plane base URL.
pub const DEFAULT_API_URL: &str = "https://api.slicevm.com";

/// Maximum accepted response header block size (64 KiB).
pub const MAX_HEADER_BYTES: usize = 64 * 1024;

/// Maximum accepted response body size (16 MiB).
pub const MAX_RESPONSE_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Default connect / TLS handshake timeout.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Default whole-request timeout.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Maximum retry attempts for eligible operations.
pub const MAX_RETRY_ATTEMPTS: usize = 4;

/// Maximum Retry-After cap (60 seconds).
pub const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);

/// Minimum upload throughput assumed when computing upload timeout (256 KiB/s).
const MIN_UPLOAD_BYTES_PER_SEC: usize = 256 * 1024;

/// Parsed HTTP response returned by `CloudHttpClient`.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn request_id(&self) -> Option<String> {
        self.header("x-slice-request-id").map(str::to_string)
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, CloudError> {
        serde_json::from_slice(&self.body).map_err(|e| {
            CloudError::new(
                "invalid_json_response",
                format!("invalid JSON response from Slice Cloud: {}", e),
                ExitCode::Unexpected,
            )
            .with_request_id(self.request_id())
        })
    }
}

/// Configuration for `CloudHttpClient`.
#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    pub base_url: String,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub max_attempts: usize,
    pub retry_base_delay: Duration,
    pub ssl_cert_file: Option<String>,
    pub https_proxy: Option<String>,
    pub no_proxy: Option<String>,
    pub trace_enabled: bool,
    pub cli_version: String,
}

impl HttpClientConfig {
    /// Builds configuration from environment variables (`SLICE_API_URL`, `SSL_CERT_FILE`,
    /// `HTTPS_PROXY`/`https_proxy`, `NO_PROXY`/`no_proxy`, `SLICE_TRACE`).
    pub fn from_env() -> Result<Self, CloudError> {
        let base_url = env::var("SLICE_API_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_API_URL.to_string());
        validate_base_url(&base_url)?;

        let ssl_cert_file = env::var("SSL_CERT_FILE")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let https_proxy = env::var("HTTPS_PROXY")
            .or_else(|_| env::var("https_proxy"))
            .ok()
            .filter(|v| !v.trim().is_empty());
        let no_proxy = env::var("NO_PROXY")
            .or_else(|_| env::var("no_proxy"))
            .ok()
            .filter(|v| !v.trim().is_empty());
        let trace_enabled = env::var("SLICE_TRACE")
            .ok()
            .is_some_and(|v| v.split(',').any(|p| p.trim().eq_ignore_ascii_case("cloud")));

        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            max_attempts: MAX_RETRY_ATTEMPTS,
            retry_base_delay: Duration::from_millis(250),
            ssl_cert_file,
            https_proxy,
            no_proxy,
            trace_enabled,
            cli_version: env!("CARGO_PKG_VERSION").to_string(),
        })
    }
}

/// Outbound request specification.
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path_or_url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
    pub bearer_token: Option<String>,
    pub idempotency_key: Option<String>,
}

impl HttpRequest {
    pub fn get(path_or_url: impl Into<String>) -> Self {
        Self {
            method: "GET".to_string(),
            path_or_url: path_or_url.into(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: None,
            bearer_token: None,
            idempotency_key: None,
        }
    }

    pub fn delete(path_or_url: impl Into<String>) -> Self {
        Self {
            method: "DELETE".to_string(),
            path_or_url: path_or_url.into(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: None,
            bearer_token: None,
            idempotency_key: None,
        }
    }

    pub fn post_json(
        path_or_url: impl Into<String>,
        payload: &serde_json::Value,
    ) -> Result<Self, CloudError> {
        let body = serde_json::to_vec(payload).map_err(|e| {
            CloudError::new(
                "json_encode_error",
                format!("failed to encode request JSON: {}", e),
                ExitCode::Unexpected,
            )
        })?;
        Ok(Self {
            method: "POST".to_string(),
            path_or_url: path_or_url.into(),
            headers: Vec::new(),
            body,
            content_type: Some("application/json".to_string()),
            bearer_token: None,
            idempotency_key: None,
        })
    }

    pub fn post_bytes(
        path_or_url: impl Into<String>,
        content_type: impl Into<String>,
        body: Vec<u8>,
    ) -> Self {
        Self {
            method: "POST".to_string(),
            path_or_url: path_or_url.into(),
            headers: Vec::new(),
            body,
            content_type: Some(content_type.into()),
            bearer_token: None,
            idempotency_key: None,
        }
    }

    pub fn with_bearer(mut self, token: impl Into<String>) -> Self {
        self.bearer_token = Some(token.into());
        self
    }

    pub fn with_idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// Host-side blocking HTTPS client for Slice Cloud.
pub struct CloudHttpClient {
    config: HttpClientConfig,
    tls_config: Arc<rustls::ClientConfig>,
    store: Option<CredentialStore>,
}

impl CloudHttpClient {
    pub fn new(config: HttpClientConfig) -> Result<Self, CloudError> {
        validate_base_url(&config.base_url)?;
        let tls_config = build_client_tls_config(config.ssl_cert_file.as_deref())?;
        Ok(Self {
            config,
            tls_config,
            store: None,
        })
    }

    pub fn with_store(mut self, store: CredentialStore) -> Self {
        self.store = Some(store);
        self
    }

    pub fn base_url(&self) -> &str {
        &self.config.base_url
    }

    /// Generates a cryptographically random `Idempotency-Key` (16 random bytes as 32 hex chars).
    pub fn generate_idempotency_key() -> String {
        let mut bytes = [0u8; 16];
        let rng = SystemRandom::new();
        let _ = rng.fill(&mut bytes);
        hex_encode(&bytes)
    }

    /// Executes an HTTP request with retry policy, timeout enforcement, HTTP 426 version gate,
    /// `Slice-CLI-Latest` daily notice, and redacted `SLICE_TRACE=cloud` logging.
    pub fn send(&self, req: &HttpRequest) -> Result<HttpResponse, CloudError> {
        let full_url =
            if req.path_or_url.starts_with("http://") || req.path_or_url.starts_with("https://") {
                validate_base_url(&req.path_or_url)?;
                req.path_or_url.clone()
            } else {
                let path = if req.path_or_url.starts_with('/') {
                    req.path_or_url.as_str()
                } else {
                    return Err(CloudError::new(
                        "invalid_request_path",
                        format!("request path must start with '/': '{}'", req.path_or_url),
                        ExitCode::Unexpected,
                    ));
                };
                format!("{}{}", self.config.base_url, path)
            };

        let parsed_url = parse_url(&full_url)?;
        let can_retry = req.method.eq_ignore_ascii_case("GET") || req.idempotency_key.is_some();
        let max_attempts = if can_retry {
            self.config.max_attempts.max(1)
        } else {
            1
        };

        let upload_secs = req.body.len() / MIN_UPLOAD_BYTES_PER_SEC;
        let effective_timeout = self
            .config
            .request_timeout
            .max(Duration::from_secs(upload_secs as u64));

        for attempt in 1..=max_attempts {
            let started = Instant::now();
            match self.send_once(&parsed_url, req, effective_timeout) {
                Ok(resp) => {
                    if self.config.trace_enabled {
                        let rid = resp.request_id().unwrap_or_else(|| "-".to_string());
                        eprintln!(
                            "[slice-cloud] {} {} -> {} ({:.1}ms, request_id={})",
                            req.method,
                            redact_url_for_trace(&full_url),
                            resp.status,
                            started.elapsed().as_secs_f64() * 1000.0,
                            rid
                        );
                    }

                    if let Some(latest) = resp.header("slice-cli-latest") {
                        self.maybe_emit_update_notice(latest);
                    }

                    if resp.status == 426 {
                        return Err(map_426_error(&resp));
                    }

                    let retryable_status = resp.status == 503
                        || (resp.status == 429 && is_rate_limited_body(&resp.body));
                    if retryable_status && attempt < max_attempts {
                        let delay = retry_delay(
                            resp.header("retry-after"),
                            self.config.retry_base_delay,
                            attempt,
                        );
                        std::thread::sleep(delay);
                        continue;
                    }

                    if resp.status >= 400 {
                        return Err(map_http_error(&resp));
                    }
                    return Ok(resp);
                }
                Err(net_err) => {
                    if self.config.trace_enabled {
                        eprintln!(
                            "[slice-cloud] {} {} -> NETWORK_ERR ({:.1}ms): {}",
                            req.method,
                            redact_url_for_trace(&full_url),
                            started.elapsed().as_secs_f64() * 1000.0,
                            net_err.formatted_message()
                        );
                    }
                    if attempt < max_attempts && is_retryable_network_error(&net_err) {
                        let delay = retry_delay(None, self.config.retry_base_delay, attempt);
                        std::thread::sleep(delay);
                        continue;
                    }
                    return Err(net_err);
                }
            }
        }

        Err(CloudError::new(
            "network_error",
            "Slice Cloud request failed after maximum retry attempts",
            ExitCode::Network,
        ))
    }

    fn maybe_emit_update_notice(&self, latest: &str) {
        let trimmed = latest.trim();
        if !crate::upgrade::is_strictly_newer(trimmed, &self.config.cli_version) {
            return;
        }
        let should_emit = match &self.store {
            Some(store) => store.should_emit_update_notice(trimmed, now_unix_secs()),
            None => false,
        };
        if should_emit && !crate::upgrade::is_update_notice_suppressed() {
            let method = crate::upgrade::detect_install_method();
            eprintln!(
                "{}",
                crate::upgrade::format_update_notice(trimmed, &self.config.cli_version, method)
            );
        }
    }

    fn send_once(
        &self,
        url: &ParsedUrl,
        req: &HttpRequest,
        timeout: Duration,
    ) -> Result<HttpResponse, CloudError> {
        let use_proxy = url.is_https
            && self.config.https_proxy.is_some()
            && !matches_no_proxy(&url.host, url.port, self.config.no_proxy.as_deref());

        let tcp = if use_proxy {
            let proxy_raw = self.config.https_proxy.as_deref().unwrap_or("");
            let proxy = parse_proxy_url(proxy_raw)?;
            let mut stream = connect_tcp(&proxy.host, proxy.port, self.config.connect_timeout)?;
            let _ = stream.set_read_timeout(Some(self.config.connect_timeout));
            let _ = stream.set_write_timeout(Some(self.config.connect_timeout));
            establish_connect_tunnel(
                &mut stream,
                &url.host,
                url.port,
                proxy.basic_auth.as_deref(),
            )?;
            stream
        } else {
            connect_tcp(&url.host, url.port, self.config.connect_timeout)?
        };

        let _ = tcp.set_read_timeout(Some(timeout));
        let _ = tcp.set_write_timeout(Some(timeout));

        let raw_req = build_http11_request(url, req, &self.config.cli_version);

        if url.is_https {
            let server_name = ServerName::try_from(url.host.clone()).map_err(|_| {
                CloudError::new(
                    "invalid_tls_host",
                    format!("invalid TLS server name '{}'", url.host),
                    ExitCode::Network,
                )
            })?;
            let conn = rustls::ClientConnection::new(Arc::clone(&self.tls_config), server_name)
                .map_err(|e| {
                    CloudError::new(
                        "tls_init_failed",
                        format!("failed to initialize TLS connection: {}", e),
                        ExitCode::Network,
                    )
                })?;
            let mut tls_stream = rustls::StreamOwned::new(conn, tcp);
            tls_stream.write_all(&raw_req).map_err(|e| {
                CloudError::new(
                    "tls_write_failed",
                    format!("failed to send HTTPS request to '{}': {}", url.host, e),
                    ExitCode::Network,
                )
            })?;
            tls_stream.flush().map_err(|e| {
                CloudError::new(
                    "tls_flush_failed",
                    format!("failed to flush HTTPS request to '{}': {}", url.host, e),
                    ExitCode::Network,
                )
            })?;
            read_http11_response(tls_stream)
        } else {
            let mut plain = tcp;
            plain.write_all(&raw_req).map_err(|e| {
                CloudError::new(
                    "http_write_failed",
                    format!("failed to send HTTP request to '{}': {}", url.host, e),
                    ExitCode::Network,
                )
            })?;
            plain.flush().map_err(|e| {
                CloudError::new(
                    "http_flush_failed",
                    format!("failed to flush HTTP request to '{}': {}", url.host, e),
                    ExitCode::Network,
                )
            })?;
            read_http11_response(plain)
        }
    }
}

/// Redacts sensitive headers (`Authorization`) and any JSON fields whose keys contain
/// `token` or `secret` (case-insensitive) for safe debug/trace diagnostics.
pub fn redact_json_secrets(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let lower = k.to_ascii_lowercase();
                if lower.contains("token")
                    || lower.contains("secret")
                    || lower == "authorization"
                    || lower == "password"
                    || lower == "apikey"
                    || lower == "api_key"
                {
                    out.insert(
                        k.clone(),
                        serde_json::Value::String("[REDACTED]".to_string()),
                    );
                } else {
                    out.insert(k.clone(), redact_json_secrets(v));
                }
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(redact_json_secrets).collect())
        }
        other => other.clone(),
    }
}

/// Redacts `Authorization` and `Proxy-Authorization` headers from header lists.
pub fn redact_headers_for_trace(headers: &[(String, String)]) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            if lower == "authorization"
                || lower == "proxy-authorization"
                || lower.contains("token")
                || lower.contains("secret")
            {
                (k.clone(), "[REDACTED]".to_string())
            } else {
                (k.clone(), v.clone())
            }
        })
        .collect()
}

fn redact_url_for_trace(url: &str) -> String {
    match url.split_once('?') {
        Some((base, _)) => format!("{}?[redacted-query]", base),
        None => url.to_string(),
    }
}

/// Validates that a control-plane base URL uses `https://` (or `http://` strictly on loopback).
pub fn validate_base_url(url: &str) -> Result<(), CloudError> {
    let parsed = parse_url(url)?;
    if !parsed.is_https && !is_loopback_host(&parsed.host) {
        return Err(CloudError::new(
            "insecure_api_url",
            format!(
                "refusing plaintext http:// API URL '{}'; https:// is required except for localhost/127.0.0.1/[::1]",
                url
            ),
            ExitCode::UsageOrConfirm,
        ));
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn build_client_tls_config(
    ssl_cert_file: Option<&str>,
) -> Result<Arc<rustls::ClientConfig>, CloudError> {
    let mut root_store = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };

    if let Some(pem_path) = ssl_cert_file {
        let pem_bytes = fs::read(pem_path).map_err(|e| {
            CloudError::new(
                "ssl_cert_file_unreadable",
                format!("failed to read SSL_CERT_FILE '{}': {}", pem_path, e),
                ExitCode::UsageOrConfirm,
            )
        })?;
        let mut added = 0usize;
        for cert_res in CertificateDer::pem_slice_iter(&pem_bytes) {
            let cert = cert_res.map_err(|e| {
                CloudError::new(
                    "ssl_cert_file_invalid",
                    format!(
                        "invalid PEM certificate in SSL_CERT_FILE '{}': {}",
                        pem_path, e
                    ),
                    ExitCode::UsageOrConfirm,
                )
            })?;
            root_store.add(cert).map_err(|e| {
                CloudError::new(
                    "ssl_cert_file_invalid",
                    format!("failed to load CA certificate from '{}': {}", pem_path, e),
                    ExitCode::UsageOrConfirm,
                )
            })?;
            added += 1;
        }
        if added == 0 {
            return Err(CloudError::new(
                "ssl_cert_file_empty",
                format!("SSL_CERT_FILE '{}' contained no PEM certificates", pem_path),
                ExitCode::UsageOrConfirm,
            ));
        }
    }

    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| {
            CloudError::new(
                "tls_config_failed",
                format!("failed to configure TLS versions: {}", e),
                ExitCode::Unexpected,
            )
        })?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

#[derive(Debug, Clone)]
struct ParsedUrl {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_url(raw: &str) -> Result<ParsedUrl, CloudError> {
    let (is_https, rest) = if let Some(r) = raw.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(CloudError::new(
            "invalid_url",
            format!("URL '{}' must start with https:// or http://", raw),
            ExitCode::UsageOrConfirm,
        ));
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };

    if authority.is_empty() || authority.contains('@') {
        return Err(CloudError::new(
            "invalid_url",
            format!("invalid URL authority in '{}'", raw),
            ExitCode::UsageOrConfirm,
        ));
    }

    let default_port = if is_https { 443 } else { 80 };
    let (host, port) = parse_host_port(authority, default_port)?;
    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

fn parse_host_port(authority: &str, default_port: u16) -> Result<(String, u16), CloudError> {
    if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open.find(']').ok_or_else(|| {
            CloudError::new(
                "invalid_url",
                format!("unclosed IPv6 literal in '{}'", authority),
                ExitCode::UsageOrConfirm,
            )
        })?;
        let host = after_open[..close].to_string();
        let tail = &after_open[close + 1..];
        let port = if tail.is_empty() {
            default_port
        } else if let Some(p_str) = tail.strip_prefix(':') {
            p_str.parse::<u16>().map_err(|_| {
                CloudError::new(
                    "invalid_url",
                    format!("invalid port '{}' in '{}'", p_str, authority),
                    ExitCode::UsageOrConfirm,
                )
            })?
        } else {
            return Err(CloudError::new(
                "invalid_url",
                format!("invalid IPv6 authority '{}'", authority),
                ExitCode::UsageOrConfirm,
            ));
        };
        Ok((host, port))
    } else if let Some((h, p_str)) = authority.rsplit_once(':') {
        let port = p_str.parse::<u16>().map_err(|_| {
            CloudError::new(
                "invalid_url",
                format!("invalid port '{}' in '{}'", p_str, authority),
                ExitCode::UsageOrConfirm,
            )
        })?;
        Ok((h.to_string(), port))
    } else {
        Ok((authority.to_string(), default_port))
    }
}

struct ParsedProxy {
    host: String,
    port: u16,
    basic_auth: Option<String>,
}

fn parse_proxy_url(raw: &str) -> Result<ParsedProxy, CloudError> {
    let stripped = raw
        .strip_prefix("http://")
        .or_else(|| raw.strip_prefix("https://"))
        .unwrap_or(raw);
    let authority = stripped.split('/').next().unwrap_or("");
    let (auth_opt, host_port) = match authority.rsplit_once('@') {
        Some((creds, hp)) => (Some(base64_encode(creds.as_bytes())), hp),
        None => (None, authority),
    };
    let (host, port) = parse_host_port(host_port, 8080)?;
    Ok(ParsedProxy {
        host,
        port,
        basic_auth: auth_opt,
    })
}

/// Checks `NO_PROXY` rules (comma-separated `*`, exact host, `.suffix`, or `host:port`).
pub fn matches_no_proxy(host: &str, port: u16, no_proxy: Option<&str>) -> bool {
    let Some(raw) = no_proxy else {
        return false;
    };
    let host_lower = host.to_ascii_lowercase();
    for entry in raw.split(',') {
        let rule = entry.trim().to_ascii_lowercase();
        if rule.is_empty() {
            continue;
        }
        if rule == "*" {
            return true;
        }
        let (rule_host, rule_port) = match rule.rsplit_once(':') {
            Some((h, p)) if !h.starts_with('[') && p.chars().all(|c| c.is_ascii_digit()) => {
                (h, p.parse::<u16>().ok())
            }
            _ => (rule.as_str(), None),
        };
        if let Some(rp) = rule_port
            && rp != port
        {
            continue;
        }
        if let Some(suffix) = rule_host.strip_prefix('.') {
            if host_lower == suffix || host_lower.ends_with(rule_host) {
                return true;
            }
        } else if host_lower == rule_host || host_lower.ends_with(&format!(".{}", rule_host)) {
            return true;
        }
    }
    false
}

fn connect_tcp(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, CloudError> {
    let addr_spec = if host.contains(':') {
        format!("[{}]:{}", host, port)
    } else {
        format!("{}:{}", host, port)
    };
    let addrs: Vec<_> = addr_spec
        .to_socket_addrs()
        .map_err(|e| {
            CloudError::new(
                "dns_resolution_failed",
                format!("failed to resolve '{}': {}", addr_spec, e),
                ExitCode::Network,
            )
        })?
        .collect();
    if addrs.is_empty() {
        return Err(CloudError::new(
            "dns_resolution_failed",
            format!("no addresses resolved for '{}'", addr_spec),
            ExitCode::Network,
        ));
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(CloudError::new(
        "connect_failed",
        format!(
            "failed to connect to '{}': {}",
            addr_spec,
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unknown error".to_string())
        ),
        ExitCode::Network,
    ))
}

fn establish_connect_tunnel(
    stream: &mut TcpStream,
    target_host: &str,
    target_port: u16,
    basic_auth: Option<&str>,
) -> Result<(), CloudError> {
    let host_port = if target_host.contains(':') {
        format!("[{}]:{}", target_host, target_port)
    } else {
        format!("{}:{}", target_host, target_port)
    };
    let mut req = format!(
        "CONNECT {hp} HTTP/1.1\r\nHost: {hp}\r\nProxy-Connection: keep-alive\r\n",
        hp = host_port
    );
    if let Some(auth) = basic_auth {
        req.push_str("Proxy-Authorization: Basic ");
        req.push_str(auth);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| {
        CloudError::new(
            "proxy_connect_failed",
            format!("failed to send HTTPS_PROXY CONNECT: {}", e),
            ExitCode::Network,
        )
    })?;
    stream.flush().map_err(|e| {
        CloudError::new(
            "proxy_connect_failed",
            format!("failed to flush HTTPS_PROXY CONNECT: {}", e),
            ExitCode::Network,
        )
    })?;

    let mut header_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while !header_buf.ends_with(b"\r\n\r\n") {
        let n = stream.read(&mut byte).map_err(|e| {
            CloudError::new(
                "proxy_connect_failed",
                format!("failed to read HTTPS_PROXY CONNECT response: {}", e),
                ExitCode::Network,
            )
        })?;
        if n == 0 {
            return Err(CloudError::new(
                "proxy_connect_failed",
                "HTTPS_PROXY closed connection during CONNECT handshake",
                ExitCode::Network,
            ));
        }
        header_buf.push(byte[0]);
        if header_buf.len() > MAX_HEADER_BYTES {
            return Err(CloudError::new(
                "proxy_connect_failed",
                "HTTPS_PROXY response headers exceeded 64 KiB cap",
                ExitCode::Network,
            ));
        }
    }
    let header_str = String::from_utf8_lossy(&header_buf);
    let first_line = header_str.lines().next().unwrap_or("");
    let status = first_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    if !(200..300).contains(&status) {
        return Err(CloudError::new(
            "proxy_connect_rejected",
            format!(
                "HTTPS_PROXY rejected CONNECT to '{}': {}",
                host_port, first_line
            ),
            ExitCode::Network,
        ));
    }
    Ok(())
}

fn build_http11_request(url: &ParsedUrl, req: &HttpRequest, cli_version: &str) -> Vec<u8> {
    let default_port = if url.is_https { 443 } else { 80 };
    let host_header = if url.port == default_port {
        if url.host.contains(':') {
            format!("[{}]", url.host)
        } else {
            url.host.clone()
        }
    } else if url.host.contains(':') {
        format!("[{}]:{}", url.host, url.port)
    } else {
        format!("{}:{}", url.host, url.port)
    };

    let mut out = Vec::with_capacity(256 + req.body.len());
    let _ = write!(
        out,
        "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: slice-cli/{} ({}; {})\r\nSlice-CLI-Version: {}\r\nAccept: application/json\r\nConnection: close\r\nContent-Length: {}\r\n",
        req.method,
        url.path_and_query,
        host_header,
        cli_version,
        env::consts::OS,
        env::consts::ARCH,
        cli_version,
        req.body.len()
    );
    if let Some(ct) = &req.content_type {
        let _ = write!(out, "Content-Type: {}\r\n", ct);
    }
    if let Some(tok) = &req.bearer_token {
        let _ = write!(out, "Authorization: Bearer {}\r\n", tok);
    }
    if let Some(key) = &req.idempotency_key {
        let _ = write!(out, "Idempotency-Key: {}\r\n", key);
    }
    for (k, v) in &req.headers {
        let _ = write!(out, "{}: {}\r\n", k, v);
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&req.body);
    out
}

fn read_http11_response<R: Read>(stream: R) -> Result<HttpResponse, CloudError> {
    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    let n = read_line_capped(&mut reader, &mut status_line, MAX_HEADER_BYTES)?;
    if n == 0 {
        return Err(CloudError::new(
            "empty_response",
            "Slice Cloud server closed connection without sending an HTTP response",
            ExitCode::Network,
        ));
    }

    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| {
            CloudError::new(
                "malformed_http_response",
                format!("malformed HTTP status line: '{}'", status_line.trim()),
                ExitCode::Network,
            )
        })?;

    let mut headers = Vec::new();
    let mut total_header_bytes = status_line.len();
    loop {
        let mut line = String::new();
        let read_n = read_line_capped(
            &mut reader,
            &mut line,
            MAX_HEADER_BYTES.saturating_sub(total_header_bytes),
        )?;
        if read_n == 0 {
            break;
        }
        total_header_bytes += read_n;
        if total_header_bytes > MAX_HEADER_BYTES {
            return Err(CloudError::new(
                "response_headers_too_large",
                "HTTP response headers exceeded 64 KiB cap",
                ExitCode::Network,
            ));
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    let is_chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
    });
    let content_length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok());

    let body = if status == 204 || status == 304 {
        Vec::new()
    } else if is_chunked {
        read_chunked_body(&mut reader, MAX_RESPONSE_BODY_BYTES)?
    } else if let Some(len) = content_length {
        if len > MAX_RESPONSE_BODY_BYTES {
            return Err(CloudError::new(
                "response_too_large",
                format!("HTTP response body ({} bytes) exceeds 16 MiB cap", len),
                ExitCode::Network,
            ));
        }
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf).map_err(|e| {
            CloudError::new(
                "http_read_failed",
                format!("failed to read HTTP response body: {}", e),
                ExitCode::Network,
            )
        })?;
        buf
    } else {
        let mut buf = Vec::new();
        let mut limited = reader.take((MAX_RESPONSE_BODY_BYTES + 1) as u64);
        limited.read_to_end(&mut buf).map_err(|e| {
            CloudError::new(
                "http_read_failed",
                format!("failed to read HTTP response body: {}", e),
                ExitCode::Network,
            )
        })?;
        if buf.len() > MAX_RESPONSE_BODY_BYTES {
            return Err(CloudError::new(
                "response_too_large",
                "HTTP response body exceeded 16 MiB cap",
                ExitCode::Network,
            ));
        }
        buf
    };

    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

fn read_line_capped<R: BufRead>(
    reader: &mut R,
    out: &mut String,
    max_bytes: usize,
) -> Result<usize, CloudError> {
    let mut total = 0usize;
    loop {
        let avail = reader.fill_buf().map_err(|e| {
            CloudError::new(
                "http_read_failed",
                format!("failed to read HTTP response: {}", e),
                ExitCode::Network,
            )
        })?;
        if avail.is_empty() {
            return Ok(total);
        }
        let (consume, done) = match memchr::memchr(b'\n', avail) {
            Some(pos) => (pos + 1, true),
            None => (avail.len(), false),
        };
        if total + consume > max_bytes {
            return Err(CloudError::new(
                "response_headers_too_large",
                "HTTP header line exceeded size cap",
                ExitCode::Network,
            ));
        }
        out.push_str(&String::from_utf8_lossy(&avail[..consume]));
        reader.consume(consume);
        total += consume;
        if done {
            return Ok(total);
        }
    }
}

fn read_chunked_body<R: BufRead>(reader: &mut R, max_bytes: usize) -> Result<Vec<u8>, CloudError> {
    let mut body = Vec::new();
    loop {
        let mut size_line = String::new();
        let n = read_line_capped(reader, &mut size_line, 1024)?;
        if n == 0 {
            return Err(CloudError::new(
                "malformed_chunked_body",
                "unexpected EOF while reading chunked HTTP body",
                ExitCode::Network,
            ));
        }
        let hex_part = size_line.trim().split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16).map_err(|_| {
            CloudError::new(
                "malformed_chunked_body",
                format!("invalid chunk size '{}'", hex_part),
                ExitCode::Network,
            )
        })?;
        if chunk_len == 0 {
            // Drain trailer lines up to final CRLF
            loop {
                let mut trailer = String::new();
                let tn = read_line_capped(reader, &mut trailer, 4096)?;
                if tn == 0 || trailer == "\r\n" || trailer == "\n" {
                    break;
                }
            }
            break;
        }
        if body.len().saturating_add(chunk_len) > max_bytes {
            return Err(CloudError::new(
                "response_too_large",
                "chunked HTTP response body exceeded 16 MiB cap",
                ExitCode::Network,
            ));
        }
        let start = body.len();
        body.resize(start + chunk_len, 0);
        reader.read_exact(&mut body[start..]).map_err(|e| {
            CloudError::new(
                "http_read_failed",
                format!("failed to read chunked HTTP body: {}", e),
                ExitCode::Network,
            )
        })?;
        // Consume trailing CRLF after chunk data
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf).map_err(|e| {
            CloudError::new(
                "malformed_chunked_body",
                format!("missing CRLF after HTTP chunk: {}", e),
                ExitCode::Network,
            )
        })?;
    }
    Ok(body)
}

fn is_retryable_network_error(err: &CloudError) -> bool {
    matches!(
        err.code.as_str(),
        "dns_resolution_failed"
            | "connect_failed"
            | "proxy_connect_failed"
            | "tls_init_failed"
            | "tls_write_failed"
            | "tls_flush_failed"
            | "http_write_failed"
            | "http_flush_failed"
            | "http_read_failed"
            | "empty_response"
    )
}

fn is_rate_limited_body(body: &[u8]) -> bool {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    val.get("error")
        .and_then(|e| e.get("code"))
        .and_then(|c| c.as_str())
        == Some("rate_limited")
}

fn map_426_error(resp: &HttpResponse) -> CloudError {
    let rid = resp.request_id();
    let hint = crate::upgrade::format_update_hint(crate::upgrade::detect_install_method());
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&resp.body)
        && let Some(err) = val.get("error")
    {
        let min_ver = err
            .get("minVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("latest");
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .map(|m| format!("upgrade slice to {} or newer ({}). {}", min_ver, m, hint))
            .unwrap_or_else(|| format!("upgrade slice to {} or newer. {}", min_ver, hint));
        return CloudError::new("cli_outdated", msg, ExitCode::Unexpected).with_request_id(rid);
    }
    CloudError::new(
        "cli_outdated",
        format!(
            "upgrade slice to the latest version to talk to Slice Cloud. {}",
            hint
        ),
        ExitCode::Unexpected,
    )
    .with_request_id(rid)
}

fn map_http_error(resp: &HttpResponse) -> CloudError {
    let rid = resp.request_id();
    let parsed_val = serde_json::from_slice::<serde_json::Value>(&resp.body).ok();
    let (code, message) = if let Some(val) = &parsed_val
        && let Some(err) = val.get("error")
    {
        if let Some(err_str) = err.as_str() {
            // RFC 6749 / RFC 8628 OAuth error shape: {"error": "authorization_pending", "error_description": "..."}
            let m = val
                .get("error_description")
                .and_then(|v| v.as_str())
                .unwrap_or(err_str)
                .to_string();
            (err_str.to_string(), m)
        } else {
            let c = err
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("api_error")
                .to_string();
            let m = err
                .get("message")
                .and_then(|v| v.as_str())
                .or_else(|| val.get("error_description").and_then(|v| v.as_str()))
                .unwrap_or("Slice Cloud request failed")
                .to_string();
            (c, m)
        }
    } else {
        (
            format!("http_{}", resp.status),
            format!("Slice Cloud returned HTTP {}", resp.status),
        )
    };
    let applied = parsed_val.as_ref().and_then(|val| {
        val.get("applied")
            .or_else(|| val.get("error").and_then(|e| e.get("applied")))
            .and_then(|v| v.as_array())
            .cloned()
    });

    let mut message = message;
    if resp.status == 409
        && code == "in_use"
        && let Some(val) = &parsed_val
        && let Some(used_by) = val
            .get("usedBy")
            .or_else(|| val.get("error").and_then(|e| e.get("usedBy")))
            .or_else(|| val.get("functions"))
            .or_else(|| val.get("error").and_then(|e| e.get("functions")))
            .and_then(|v| v.as_array())
    {
        let names: Vec<&str> = used_by.iter().filter_map(|v| v.as_str()).collect();
        if !names.is_empty() && !names.iter().all(|n| message.contains(n)) {
            message = format!("{} (used by: {})", message, names.join(", "));
        }
    }

    let exit_code = match resp.status {
        400 => ExitCode::Validation,
        401 | 403 => ExitCode::Auth,
        409 if code == "limit" => ExitCode::Quota,
        409 => ExitCode::Conflict,
        413 => ExitCode::Quota,
        429 if code != "rate_limited" => ExitCode::Quota,
        429 | 502 | 503 | 504 => ExitCode::Network,
        _ => ExitCode::Unexpected,
    };

    CloudError::new(code, message, exit_code)
        .with_request_id(rid)
        .with_applied(applied)
        .with_http_status(Some(resp.status))
}

/// Parses `Retry-After` header (integer seconds or IMF-fixdate HTTP date), capped at 60s.
pub fn parse_retry_after(header_val: &str, now_secs: u64) -> Option<Duration> {
    let trimmed = header_val.trim();
    if let Ok(secs) = trimmed.parse::<u64>() {
        return Some(Duration::from_secs(secs).min(MAX_RETRY_AFTER));
    }
    if let Some(target_unix) = parse_imf_fixdate(trimmed) {
        let delta = target_unix.saturating_sub(now_secs);
        return Some(Duration::from_secs(delta).min(MAX_RETRY_AFTER));
    }
    None
}

fn retry_delay(retry_after_hdr: Option<&str>, base_delay: Duration, attempt: usize) -> Duration {
    if let Some(hdr) = retry_after_hdr
        && let Some(d) = parse_retry_after(hdr, now_unix_secs())
    {
        return d;
    }
    let exp_mult = 1u64 << (attempt.saturating_sub(1).min(6));
    let cap_ms = (base_delay.as_millis() as u64)
        .saturating_mul(exp_mult)
        .min(MAX_RETRY_AFTER.as_millis() as u64)
        .max(1);
    let mut rnd = [0u8; 8];
    let _ = SystemRandom::new().fill(&mut rnd);
    let jitter_ms = u64::from_le_bytes(rnd) % (cap_ms + 1);
    Duration::from_millis(jitter_ms.max(1))
}

/// Parses RFC 9110 IMF-fixdate (e.g., `Sun, 06 Nov 1994 08:49:37 GMT`) into UNIX seconds.
fn parse_imf_fixdate(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() != 6 || parts[5] != "GMT" {
        return None;
    }
    let day: u32 = parts[1].parse().ok()?;
    let month: u32 = match parts[2] {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[3].parse().ok()?;
    let hms: Vec<&str> = parts[4].split(':').collect();
    if hms.len() != 3 {
        return None;
    }
    let hour: u64 = hms[0].parse().ok()?;
    let min: u64 = hms[1].parse().ok()?;
    let sec: u64 = hms[2].parse().ok()?;
    if year < 1970 || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    // Howard Hinnant's civil-from-days inverse algorithm (exact for proleptic Gregorian).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    if days < 0 {
        return None;
    }
    Some((days as u64) * 86_400 + hour * 3600 + min * 60 + sec)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
