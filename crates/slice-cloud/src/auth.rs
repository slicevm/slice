//! OAuth 2.0 browser PKCE (RFC 8252 / RFC 7636) + Device Authorization Grant (RFC 8628)
//! and `slice cloud signup | login | logout | whoami` commands (#272).

use crate::cli::{CloudError, ExitCode, GlobalCloudFlags, OutputMode, parse_flag_value};
use crate::credentials::{
    CredentialStore, ProfileCredentials, RefreshedTokens, ResolvedAuth, now_unix_secs,
};
use crate::http::{CloudHttpClient, HttpClientConfig, HttpRequest};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::json;
use std::env;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::time::{Duration, Instant};

const OAUTH_CLIENT_ID: &str = "slice-cli";
const OAUTH_SCOPE: &str = "cli";
const MAX_DEVICE_NAME_LEN: usize = 48;
const LOOPBACK_ACCEPT_TIMEOUT: Duration = Duration::from_secs(300);
const LOOPBACK_READ_TIMEOUT: Duration = Duration::from_secs(5);
const LOOPBACK_MAX_REQUEST_BYTES: usize = 4096;

/// RFC 8414 OAuth 2.0 Authorization Server Metadata.
#[derive(Debug, Clone, Deserialize)]
pub struct OAuthMetadata {
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default)]
    pub device_authorization_endpoint: Option<String>,
    #[serde(default)]
    pub revocation_endpoint: Option<String>,
}

/// Validated OAuth token response from `token_endpoint`.
#[derive(Debug, Clone, Deserialize)]
pub struct TokenResponse {
    pub token_type: String,
    pub access_token: String,
    pub expires_in: u64,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub refresh_expires_in: Option<u64>,
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct DeviceAuthResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    #[serde(default = "default_device_interval")]
    interval: u64,
}

fn default_device_interval() -> u64 {
    5
}

/// Fetches `/.well-known/oauth-authorization-server`.
pub fn discover_oauth_metadata(client: &CloudHttpClient) -> Result<OAuthMetadata, CloudError> {
    let resp = client.send(&HttpRequest::get("/.well-known/oauth-authorization-server"))?;
    resp.json()
}

/// Exchanges a rotating refresh token for a fresh access/refresh token pair.
pub fn refresh_oauth_token(
    client: &CloudHttpClient,
    meta: &OAuthMetadata,
    refresh_token: &str,
) -> Result<RefreshedTokens, CloudError> {
    let body = form_urlencode(&[
        ("grant_type", "refresh_token"),
        ("client_id", OAUTH_CLIENT_ID),
        ("refresh_token", refresh_token),
    ]);
    let req = HttpRequest::post_bytes(
        &meta.token_endpoint,
        "application/x-www-form-urlencoded",
        body.into_bytes(),
    );
    let resp = client.send(&req)?;
    let tok: TokenResponse = resp.json()?;
    validate_token_response(&tok)?;
    let now = now_unix_secs();
    Ok(RefreshedTokens {
        access_token: tok.access_token,
        access_expires_at: now.saturating_add(tok.expires_in),
        refresh_token: tok
            .refresh_token
            .unwrap_or_else(|| refresh_token.to_string()),
        refresh_expires_at: now.saturating_add(tok.refresh_expires_in.unwrap_or(90 * 86_400)),
    })
}

/// Resolves a fresh bearer token from `SLICE_API_KEY` or the credential store, proactively
/// refreshing under `credentials.lock` when expiring within 5 minutes.
pub fn resolve_authenticated_client(
    profile: Option<&str>,
) -> Result<(CloudHttpClient, CredentialStore, ResolvedAuth), CloudError> {
    let cfg = HttpClientConfig::from_env()?;
    let store = CredentialStore::open_default()?;
    let client = CloudHttpClient::new(cfg)?.with_store(store.clone());
    let auth = store.resolve_fresh_auth(profile, now_unix_secs(), |creds| {
        let meta = discover_oauth_metadata(&client)?;
        refresh_oauth_token(&client, &meta, &creds.refresh_token)
    })?;
    Ok((client, store, auth))
}

/// Executes an authenticated request, refreshing once and retrying once on HTTP 401
/// (when not using `SLICE_API_KEY`).
pub fn send_authenticated(
    client: &CloudHttpClient,
    store: &CredentialStore,
    auth: &mut ResolvedAuth,
    req: &HttpRequest,
) -> Result<crate::http::HttpResponse, CloudError> {
    let mut authed = req.clone();
    authed.bearer_token = Some(auth.bearer_token().to_string());
    match client.send(&authed) {
        Ok(resp) => Ok(resp),
        Err(err) if err.http_status == Some(401) && !auth.is_api_key() => {
            if let ResolvedAuth::Profile { profile_name, .. } = auth.clone()
                && let Ok(refreshed) =
                    store.refresh_profile_locked(&profile_name, now_unix_secs(), true, |creds| {
                        let meta = discover_oauth_metadata(client)?;
                        refresh_oauth_token(client, &meta, &creds.refresh_token)
                    })
            {
                *auth = refreshed;
                let mut retry_req = req.clone();
                retry_req.bearer_token = Some(auth.bearer_token().to_string());
                return client.send(&retry_req);
            }
            Err(err)
        }
        Err(err) => Err(err),
    }
}

/// Validates OAuth token responses (`Bearer`, `slice_live_` prefix, sane `expires_in`).
pub fn validate_token_response(tok: &TokenResponse) -> Result<(), CloudError> {
    if !tok.token_type.eq_ignore_ascii_case("bearer") {
        return Err(CloudError::auth(
            "invalid_token_response",
            format!("unexpected OAuth token_type '{}'", tok.token_type),
        ));
    }
    if !tok.access_token.starts_with("slice_live_") {
        return Err(CloudError::auth(
            "invalid_token_response",
            "OAuth access_token missing expected 'slice_live_' prefix",
        ));
    }
    if tok.expires_in == 0 || tok.expires_in > 365 * 86_400 {
        return Err(CloudError::auth(
            "invalid_token_response",
            format!("OAuth expires_in '{}' out of sane range", tok.expires_in),
        ));
    }
    Ok(())
}

/// Generates a 32-byte cryptographically random base64url string (used for `state` & PKCE verifier).
pub fn generate_random_base64url(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    let _ = SystemRandom::new().fill(&mut buf);
    base64url_encode(&buf)
}

/// Computes RFC 7636 PKCE `S256` challenge: `BASE64URL(SHA256(verifier))`.
pub fn pkce_s256_challenge(verifier: &str) -> String {
    let d = digest(&SHA256, verifier.as_bytes());
    base64url_encode(d.as_ref())
}

/// Sanitizes a device name to at most 48 printable ASCII characters (`0x20..=0x7E`),
/// trimmed of leading and trailing whitespace.
pub fn sanitize_device_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .bytes()
        .filter(|&b| (0x20..=0x7e).contains(&b))
        .map(|b| b as char)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let capped: String = trimmed.chars().take(MAX_DEVICE_NAME_LEN).collect();
    let capped = capped.trim_end();
    if capped.is_empty() {
        None
    } else {
        Some(capped.to_string())
    }
}

/// Reads the OS hostname with zero `unsafe` code and no extra crate dependencies.
pub fn system_hostname() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        for path in ["/proc/sys/kernel/hostname", "/etc/hostname"] {
            if let Ok(raw) = std::fs::read_to_string(path)
                && let Some(clean) = sanitize_device_name(&raw)
            {
                return Some(clean);
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(val) = env::var("COMPUTERNAME")
            && let Some(clean) = sanitize_device_name(&val)
        {
            return Some(clean);
        }
    }
    for var in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(val) = env::var(var)
            && let Some(clean) = sanitize_device_name(&val)
        {
            return Some(clean);
        }
    }
    if let Ok(out) = Command::new("hostname").output()
        && out.status.success()
        && let Ok(s) = std::str::from_utf8(&out.stdout)
        && let Some(clean) = sanitize_device_name(s)
    {
        return Some(clean);
    }
    None
}

/// Resolves the CLI `device_name` sent during OAuth sign-in:
/// `--device-name` override -> `SLICE_DEVICE_NAME` env var -> OS hostname -> `"slice-cli"`.
pub fn resolve_device_name(cli_override: Option<&str>) -> String {
    if let Some(raw) = cli_override
        && let Some(clean) = sanitize_device_name(raw)
    {
        return clean;
    }
    if let Ok(env_val) = env::var("SLICE_DEVICE_NAME")
        && let Some(clean) = sanitize_device_name(&env_val)
    {
        return clean;
    }
    system_hostname().unwrap_or_else(|| "slice-cli".to_string())
}

/// Builds the RFC 8252 loopback authorization URL including PKCE S256 and `device_name`.
pub fn build_loopback_authorize_url(
    meta: &OAuthMetadata,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
    is_signup: bool,
    device_name: &str,
) -> String {
    let mut params = vec![
        ("client_id", OAUTH_CLIENT_ID),
        ("response_type", "code"),
        ("redirect_uri", redirect_uri),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        ("scope", OAUTH_SCOPE),
        ("device_name", device_name),
    ];
    if is_signup {
        params.push(("prompt", "signup"));
    }
    let sep = if meta.authorization_endpoint.contains('?') {
        '&'
    } else {
        '?'
    };
    format!(
        "{}{}{}",
        meta.authorization_endpoint,
        sep,
        form_urlencode(&params)
    )
}

/// Entrypoint for `slice cloud login` and `slice cloud signup`.
pub fn cmd_login_or_signup(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
    is_signup: bool,
) -> Result<(), CloudError> {
    let mut use_device = false;
    let mut no_browser = false;
    let mut force = false;
    let mut device_name_override: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        if let Some(dn) = parse_flag_value(args, &mut i, "--device-name")? {
            device_name_override = Some(dn);
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "--device" => use_device = true,
            "--no-browser" => no_browser = true,
            "--force" => force = true,
            other => {
                return Err(CloudError::usage(format!(
                    "unknown argument '{}' for 'slice cloud {}'",
                    other,
                    if is_signup { "signup" } else { "login" }
                )));
            }
        }
        i += 1;
    }

    let device_name = resolve_device_name(device_name_override.as_deref());

    let cfg = HttpClientConfig::from_env()?;
    let store = CredentialStore::open_default()?;
    let client = CloudHttpClient::new(cfg.clone())?.with_store(store.clone());

    let profile_name = global
        .profile
        .clone()
        .or_else(|| env::var("SLICE_PROFILE").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "default".to_string());

    // Guard against silently overwriting an existing profile unless --force or confirmed.
    if let Some(existing) = store.load_credentials()?
        && existing.profiles.contains_key(&profile_name)
        && !force
    {
        if !mode.is_interactive() {
            return Err(CloudError::confirmation_required(
                &format!("replace existing profile '{}'", profile_name),
                "--force",
            ));
        }
        eprint!(
            "Profile '{}' already exists. Replace it? [y/N]: ",
            profile_name
        );
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(CloudError::usage("login cancelled"));
        }
    }

    let meta = discover_oauth_metadata(&client)?;
    let auto_device = !use_device && should_auto_use_device_flow();

    let tok = if use_device || auto_device {
        run_device_flow_with_device_name(&client, &meta, Duration::from_secs(300), &device_name)?
    } else {
        match run_loopback_pkce_flow_with_device_name(
            &client,
            &meta,
            is_signup,
            no_browser,
            LOOPBACK_ACCEPT_TIMEOUT,
            &device_name,
        ) {
            Ok(t) => t,
            Err(e)
                if e.code == "browser_open_failed"
                    && meta.device_authorization_endpoint.is_some() =>
            {
                eprintln!("Could not open browser; falling back to device code flow.");
                run_device_flow_with_device_name(
                    &client,
                    &meta,
                    Duration::from_secs(300),
                    &device_name,
                )?
            }
            Err(e) => return Err(e),
        }
    };

    validate_token_response(&tok)?;

    // Query /v1/manage/me to record accountId, email, and plan.
    let me_resp = client.send(&HttpRequest::get("/v1/manage/me").with_bearer(&tok.access_token))?;
    let me_val: serde_json::Value = me_resp.json()?;
    let account_id = me_val["account"]["id"]
        .as_str()
        .unwrap_or("acc_unknown")
        .to_string();
    let email = me_val["account"]["email"]
        .as_str()
        .unwrap_or("unknown")
        .to_string();
    let plan = me_val["account"]["plan"]
        .as_str()
        .unwrap_or("free")
        .to_string();

    let now = now_unix_secs();
    let scopes = tok
        .scope
        .as_deref()
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .unwrap_or_else(|| vec![OAUTH_SCOPE.to_string()]);

    let profile_creds = ProfileCredentials {
        api_url: client.base_url().to_string(),
        account_id: account_id.clone(),
        email: email.clone(),
        access_token: tok.access_token,
        access_expires_at: now.saturating_add(tok.expires_in),
        refresh_token: tok.refresh_token.unwrap_or_default(),
        refresh_expires_at: now.saturating_add(tok.refresh_expires_in.unwrap_or(90 * 86_400)),
        scopes,
        created_at: now,
        device_name: Some(device_name.clone()),
    };

    let _lock = store.acquire_lock(Duration::from_secs(30))?;
    let mut creds_file = store.load_credentials()?.unwrap_or_default();
    if creds_file.profiles.is_empty() {
        creds_file.default = profile_name.clone();
    }
    creds_file
        .profiles
        .insert(profile_name.clone(), profile_creds);
    store.save_credentials(&creds_file)?;

    if mode.json {
        mode.write_json(&json!({
            "profile": profile_name,
            "accountId": account_id,
            "email": email,
            "plan": plan,
        }))?;
    } else {
        println!("Logged in as {} ({})", email, plan);
    }
    Ok(())
}

/// Runs RFC 8252 loopback + PKCE S256 login flow with the resolved `device_name`.
pub fn run_loopback_pkce_flow(
    client: &CloudHttpClient,
    meta: &OAuthMetadata,
    is_signup: bool,
    no_browser: bool,
    timeout: Duration,
) -> Result<TokenResponse, CloudError> {
    let device_name = resolve_device_name(None);
    run_loopback_pkce_flow_with_device_name(
        client,
        meta,
        is_signup,
        no_browser,
        timeout,
        &device_name,
    )
}

/// Runs RFC 8252 loopback + PKCE S256 login flow with an explicit `device_name`.
pub fn run_loopback_pkce_flow_with_device_name(
    client: &CloudHttpClient,
    meta: &OAuthMetadata,
    is_signup: bool,
    no_browser: bool,
    timeout: Duration,
    device_name: &str,
) -> Result<TokenResponse, CloudError> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .or_else(|_| TcpListener::bind("[::1]:0"))
        .map_err(|e| {
            CloudError::new(
                "loopback_bind_failed",
                format!("failed to bind loopback OAuth callback listener: {}", e),
                ExitCode::Network,
            )
        })?;
    let local_addr = listener.local_addr().map_err(|e| {
        CloudError::new(
            "loopback_addr_failed",
            format!("failed to read loopback listener address: {}", e),
            ExitCode::Network,
        )
    })?;
    let redirect_uri = if local_addr.is_ipv6() {
        format!("http://[::1]:{}/callback", local_addr.port())
    } else {
        format!("http://127.0.0.1:{}/callback", local_addr.port())
    };

    let state = generate_random_base64url(32);
    let verifier = generate_random_base64url(32);
    let challenge = pkce_s256_challenge(&verifier);

    let clean_device = sanitize_device_name(device_name).unwrap_or_else(|| "slice-cli".to_string());
    let auth_url = build_loopback_authorize_url(
        meta,
        &redirect_uri,
        &challenge,
        &state,
        is_signup,
        &clean_device,
    );

    eprintln!("Open this URL to continue:\n  {}", auth_url);
    if !no_browser && open_browser_url(&auth_url).is_err() {
        return Err(CloudError::new(
            "browser_open_failed",
            "failed to launch system browser",
            ExitCode::Network,
        ));
    }

    let code =
        wait_for_loopback_callback_for_origin(&listener, &state, timeout, Some(client.base_url()))?;

    let body = form_urlencode(&[
        ("grant_type", "authorization_code"),
        ("client_id", OAUTH_CLIENT_ID),
        ("code", code.as_str()),
        ("redirect_uri", redirect_uri.as_str()),
        ("code_verifier", verifier.as_str()),
    ]);
    let req = HttpRequest::post_bytes(
        &meta.token_endpoint,
        "application/x-www-form-urlencoded",
        body.into_bytes(),
    );
    let resp = client.send(&req)?;
    resp.json()
}

// The redirect targets are stored as whole header lines, ending in CRLF, so the URL in the
// binary is followed by a line break and not by the next string literal. Tools that extract
// URLs from the binary otherwise read the neighbouring text as part of the path.

/// `Location` header line of the hosted Slice Cloud post-login landing page (used for the `302`
/// redirect when targeting `slicevm.com`).
pub const CLI_SIGNED_IN_LOCATION: &str = "Location: https://slicevm.com/console/cli-signed-in/\r\n";

/// `Location` header line of the hosted Slice Cloud denied-consent landing page (used for the
/// `302` redirect when targeting `slicevm.com`).
pub const CLI_DENIED_LOCATION: &str = "Location: https://slicevm.com/console/cli-denied/\r\n";

/// Returns `true` when `api_base_url` points at the hosted `slicevm.com` control plane.
pub(crate) fn is_hosted_slicevm_origin(api_base_url: Option<&str>) -> bool {
    let Some(raw) = api_base_url else {
        return false;
    };
    let trimmed = raw.trim();
    let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("HTTPS://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "slicevm.com" || host.ends_with(".slicevm.com")
}

/// Accepts loopback HTTP callback requests until a valid `GET /callback?code=...&state=...` arrives
/// or `timeout` elapses. Exposed for mock-server integration testing.
pub fn wait_for_loopback_callback(
    listener: &TcpListener,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, CloudError> {
    wait_for_loopback_callback_for_origin(listener, expected_state, timeout, None)
}

/// Like [`wait_for_loopback_callback`], redirecting to hosted `slicevm.com` completion/denial pages
/// when `api_base_url` targets `slicevm.com`, and serving styled self-contained HTML for local
/// error states or non-`slicevm.com` API origins (`#315`).
pub fn wait_for_loopback_callback_for_origin(
    listener: &TcpListener,
    expected_state: &str,
    timeout: Duration,
    api_base_url: Option<&str>,
) -> Result<String, CloudError> {
    let use_hosted_redirect = is_hosted_slicevm_origin(api_base_url);
    let _ = listener.set_nonblocking(true);
    let deadline = Instant::now() + timeout;

    loop {
        if Instant::now() >= deadline {
            return Err(CloudError::auth(
                "oauth_timeout",
                "timed out waiting for browser OAuth callback",
            ));
        }

        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(LOOPBACK_READ_TIMEOUT));
                let _ = stream.set_write_timeout(Some(LOOPBACK_READ_TIMEOUT));

                let mut buf = vec![0u8; LOOPBACK_MAX_REQUEST_BYTES + 1];
                let mut total = 0usize;
                while total < buf.len() {
                    match stream.read(&mut buf[total..]) {
                        Ok(0) => break,
                        Ok(n) => {
                            total += n;
                            if buf[..total].windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                if total > LOOPBACK_MAX_REQUEST_BYTES {
                    let body = render_callback_html(
                        "Request too large",
                        "Request too large",
                        "Please retry from the Slice CLI.",
                    );
                    let _ = write_http_html(&mut stream, 413, "Payload Too Large", &body);
                    continue;
                }
                let req_str = String::from_utf8_lossy(&buf[..total]);
                let first_line = req_str.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let target = parts.next().unwrap_or("");

                if method != "GET" || !target.starts_with("/callback") {
                    let body = render_callback_html(
                        "Not Found",
                        "Not Found",
                        "Return to your terminal and retry from the Slice CLI.",
                    );
                    let _ = write_http_html(&mut stream, 404, "Not Found", &body);
                    continue;
                }

                let query = target.split_once('?').map(|(_, q)| q).unwrap_or("");
                let params = parse_query_params(query);

                let got_state = params
                    .iter()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("");

                if !constant_time_eq(got_state.as_bytes(), expected_state.as_bytes()) {
                    let body = render_callback_html(
                        "Invalid OAuth state",
                        "Invalid OAuth state",
                        "Please retry from the Slice CLI.",
                    );
                    let _ = write_http_html(&mut stream, 400, "Bad Request", &body);
                    continue;
                }

                if let Some((_, err_code)) = params.iter().find(|(k, _)| k == "error") {
                    if use_hosted_redirect {
                        let _ = write_http_redirect(&mut stream, CLI_DENIED_LOCATION);
                    } else {
                        let body = render_callback_html(
                            "Authorization denied",
                            "Authorization denied",
                            "You can close this tab and return to your terminal.",
                        );
                        let _ = write_http_html(&mut stream, 400, "Authorization Denied", &body);
                    }
                    return Err(CloudError::auth(
                        err_code.clone(),
                        format!("authorization failed: {}", err_code),
                    ));
                }

                if let Some((_, code)) = params.iter().find(|(k, _)| k == "code")
                    && !code.is_empty()
                {
                    if use_hosted_redirect {
                        let _ = write_http_redirect(&mut stream, CLI_SIGNED_IN_LOCATION);
                    } else {
                        let body = render_callback_html(
                            "Signed in to Slice Cloud",
                            "Signed in to Slice Cloud",
                            "You can close this tab and return to your terminal.",
                        );
                        let _ = write_http_html(&mut stream, 200, "OK", &body);
                    }
                    return Ok(code.clone());
                }

                let body = render_callback_html(
                    "Missing authorization code",
                    "Missing authorization code",
                    "Please retry from the Slice CLI.",
                );
                let _ = write_http_html(&mut stream, 400, "Bad Request", &body);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                return Err(CloudError::new(
                    "loopback_accept_failed",
                    format!("OAuth callback listener error: {}", e),
                    ExitCode::Network,
                ));
            }
        }
    }
}

/// Runs RFC 8628 Device Authorization Grant flow with the resolved `device_name`.
pub fn run_device_flow(
    client: &CloudHttpClient,
    meta: &OAuthMetadata,
    max_wait: Duration,
) -> Result<TokenResponse, CloudError> {
    let device_name = resolve_device_name(None);
    run_device_flow_with_device_name(client, meta, max_wait, &device_name)
}

/// Runs RFC 8628 Device Authorization Grant flow with an explicit `device_name`.
pub fn run_device_flow_with_device_name(
    client: &CloudHttpClient,
    meta: &OAuthMetadata,
    max_wait: Duration,
    device_name: &str,
) -> Result<TokenResponse, CloudError> {
    let device_ep = meta
        .device_authorization_endpoint
        .as_deref()
        .ok_or_else(|| {
            CloudError::new(
                "device_flow_unsupported",
                "authorization server does not advertise device_authorization_endpoint",
                ExitCode::Unexpected,
            )
        })?;

    let clean_device = sanitize_device_name(device_name).unwrap_or_else(|| "slice-cli".to_string());
    let init_body = form_urlencode(&[
        ("client_id", OAUTH_CLIENT_ID),
        ("scope", OAUTH_SCOPE),
        ("device_name", clean_device.as_str()),
    ]);
    let init_resp = client.send(&HttpRequest::post_bytes(
        device_ep,
        "application/x-www-form-urlencoded",
        init_body.into_bytes(),
    ))?;
    let dev: DeviceAuthResponse = init_resp.json()?;

    // Never print or open verification_uri_complete: typing user_code protects against phishing.
    eprintln!("Visit: {}", dev.verification_uri);
    eprintln!("Enter code: {}", dev.user_code);

    let mut interval = Duration::from_secs(dev.interval.max(1));
    let deadline = Instant::now() + max_wait.min(Duration::from_secs(dev.expires_in.max(1)));

    loop {
        if Instant::now() >= deadline {
            return Err(CloudError::auth(
                "expired_token",
                "device authorization code expired; run 'slice cloud login --device' again",
            ));
        }
        std::thread::sleep(interval);

        let poll_body = form_urlencode(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", OAUTH_CLIENT_ID),
            ("device_code", dev.device_code.as_str()),
        ]);
        let req = HttpRequest::post_bytes(
            &meta.token_endpoint,
            "application/x-www-form-urlencoded",
            poll_body.into_bytes(),
        );
        match client.send(&req) {
            Ok(resp) => return resp.json(),
            Err(err) => match err.code.as_str() {
                "authorization_pending" => continue,
                "slow_down" => {
                    interval += Duration::from_secs(5);
                    continue;
                }
                "access_denied" => {
                    return Err(CloudError::auth(
                        "access_denied",
                        "device authorization was denied in the browser",
                    ));
                }
                "expired_token" => {
                    return Err(CloudError::auth(
                        "expired_token",
                        "device authorization code expired; run 'slice cloud login --device' again",
                    ));
                }
                _ => return Err(err),
            },
        }
    }
}

/// Entrypoint for `slice cloud logout [--all]`.
pub fn cmd_logout(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut remove_all = false;
    for arg in args {
        match arg.as_str() {
            "--all" => remove_all = true,
            other => {
                return Err(CloudError::usage(format!(
                    "unknown argument '{}' for 'slice cloud logout'",
                    other
                )));
            }
        }
    }

    let store = CredentialStore::open_default()?;
    let _lock = store.acquire_lock(Duration::from_secs(30))?;
    let Some(mut creds_file) = store.load_credentials()? else {
        if mode.json {
            mode.write_json(&json!({ "loggedOut": true, "removedProfiles": [] }))?;
        } else {
            println!("Already logged out.");
        }
        return Ok(());
    };

    let targets: Vec<(String, ProfileCredentials)> = if remove_all {
        creds_file.profiles.drain_all_vec()
    } else {
        let name = global
            .profile
            .clone()
            .or_else(|| env::var("SLICE_PROFILE").ok().filter(|v| !v.is_empty()))
            .unwrap_or_else(|| creds_file.default.clone());
        match creds_file.profiles.remove(&name) {
            Some(p) => vec![(name, p)],
            None => Vec::new(),
        }
    };

    // Best-effort revocation at revocation_endpoint; always delete locally even if unreachable.
    let mut revoke_warnings = Vec::new();
    for (name, prof) in &targets {
        if prof.refresh_token.is_empty() {
            continue;
        }
        let revoke_ok = (|| -> Result<(), CloudError> {
            let mut cfg = HttpClientConfig::from_env()?;
            cfg.base_url = prof.api_url.clone();
            let client = CloudHttpClient::new(cfg)?;
            let meta = discover_oauth_metadata(&client)?;
            if let Some(rev_ep) = &meta.revocation_endpoint {
                let body = form_urlencode(&[
                    ("token", prof.refresh_token.as_str()),
                    ("token_type_hint", "refresh_token"),
                    ("client_id", OAUTH_CLIENT_ID),
                ]);
                let _ = client.send(&HttpRequest::post_bytes(
                    rev_ep,
                    "application/x-www-form-urlencoded",
                    body.into_bytes(),
                ))?;
            }
            Ok(())
        })();
        if let Err(e) = revoke_ok {
            let warn = format!(
                "warning: could not reach server to revoke session for profile '{}' ({}); local credentials were deleted, and the remote session remains valid until expiry or manual revocation in the console",
                name, e
            );
            eprintln!("{}", warn);
            revoke_warnings.push(warn);
        }
    }

    if creds_file.profiles.is_empty() {
        store.delete_credentials()?;
    } else {
        if !creds_file.profiles.contains_key(&creds_file.default)
            && let Some(first) = creds_file.profiles.keys().next().cloned()
        {
            creds_file.default = first;
        }
        store.save_credentials(&creds_file)?;
    }

    let removed_names: Vec<String> = targets.into_iter().map(|(n, _)| n).collect();
    if mode.json {
        mode.write_json(&json!({
            "loggedOut": true,
            "removedProfiles": removed_names,
            "warnings": revoke_warnings,
        }))?;
    } else if removed_names.is_empty() {
        println!("No matching profile found; already logged out.");
    } else {
        println!("Logged out (removed: {}).", removed_names.join(", "));
    }
    Ok(())
}

/// Entrypoint for `slice cloud whoami [--json]`.
pub fn cmd_whoami(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut i = 0;
    while i < args.len() {
        if parse_flag_value(args, &mut i, "--profile")?.is_some() {
            i += 1;
            continue;
        }
        return Err(CloudError::usage(format!(
            "unknown argument '{}' for 'slice cloud whoami'",
            args[i]
        )));
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get("/v1/manage/me"),
    )?;
    let me: serde_json::Value = resp.json()?;

    let (profile_name, source, scopes, access_expires_at, stored_device_name) = match &auth {
        ResolvedAuth::ApiKey { .. } => (None, "SLICE_API_KEY", None, None, None),
        ResolvedAuth::Profile {
            profile_name,
            creds,
        } => (
            Some(profile_name.clone()),
            "credentials",
            Some(creds.scopes.clone()),
            Some(creds.access_expires_at),
            creds.device_name.clone(),
        ),
    };

    let session_name = me["session"]["name"]
        .as_str()
        .or_else(|| me["session"]["deviceName"].as_str())
        .or_else(|| me["sessionName"].as_str())
        .or_else(|| me["deviceName"].as_str())
        .map(str::to_string)
        .or(stored_device_name);

    if mode.json {
        mode.write_json(&json!({
            "profile": profile_name,
            "credentialSource": source,
            "account": me["account"],
            "limits": me["limits"],
            "scopes": scopes,
            "accessExpiresAt": access_expires_at,
            "session": session_name,
        }))?;
    } else {
        let email = me["account"]["email"].as_str().unwrap_or("-");
        let plan = me["account"]["plan"].as_str().unwrap_or("-");
        let acc_id = me["account"]["id"].as_str().unwrap_or("-");
        println!("Email      : {}", email);
        println!("Plan       : {}", plan);
        println!("Account ID : {}", acc_id);
        println!(
            "Profile    : {}",
            profile_name.as_deref().unwrap_or("(SLICE_API_KEY)")
        );
        if let Some(sess) = &session_name {
            println!("Session    : {}", sess);
        }
        println!("Source     : {}", source);
    }
    Ok(())
}

trait DrainAllBTree<K, V> {
    fn drain_all_vec(&mut self) -> Vec<(K, V)>;
}

impl<K: Ord, V> DrainAllBTree<K, V> for std::collections::BTreeMap<K, V> {
    fn drain_all_vec(&mut self) -> Vec<(K, V)> {
        let taken = std::mem::take(self);
        taken.into_iter().collect()
    }
}

fn should_auto_use_device_flow() -> bool {
    let over_ssh = env::var_os("SSH_CONNECTION").is_some() || env::var_os("SSH_TTY").is_some();
    #[cfg(all(unix, not(target_os = "macos")))]
    let headless_linux =
        env::var_os("DISPLAY").is_none() && env::var_os("WAYLAND_DISPLAY").is_none();
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let headless_linux = false;
    over_ssh || headless_linux
}

/// Opens a URL in the system browser without invoking a shell (`cmd /c start` breaks on `&`).
fn open_browser_url(url: &str) -> Result<(), std::io::Error> {
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer.exe").arg(url).spawn().map(|_| ())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn().map(|_| ())
    }
}

fn render_callback_html(title: &str, heading: &str, message: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title} - Slice CLI</title>\
         <style>\
         :root{{color-scheme:light dark;--bg:#fafafa;--card:#fff;--fg:#0a0a0b;--muted:#52525b;--border:#e8e8eb}}\
         @media(prefers-color-scheme:dark){{:root{{--bg:#0a0a0b;--card:#141417;--fg:#fafafa;--muted:#a1a1aa;--border:#27272a}}}}\
         body{{margin:0;font:16px/1.6 system-ui,-apple-system,'Segoe UI',sans-serif;background:var(--bg);color:var(--fg);display:grid;place-items:center;min-height:100vh}}\
         main{{max-width:440px;margin:24px;padding:28px 32px;background:var(--card);border:1px solid var(--border);border-radius:14px}}\
         h1{{margin:0 0 8px;font-size:22px;line-height:1.3}}\
         p{{margin:0;color:var(--muted)}}\
         </style></head><body><main><h1>{heading}</h1><p>{message}</p></main></body></html>"
    )
}

/// Writes a `302` response. `location_line` is a whole `Location: <url>\r\n` header line.
fn write_http_redirect(
    stream: &mut std::net::TcpStream,
    location_line: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 302 Found\r\n{location_line}Cache-Control: no-store\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream.write_all(resp.as_bytes())?;
    stream.flush()
}

fn write_http_html(
    stream: &mut std::net::TcpStream,
    status: u16,
    reason: &str,
    body: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        status,
        reason,
        body.len(),
        body
    );
    stream.write_all(resp.as_bytes())?;
    stream.flush()
}

fn parse_query_params(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (url_decode(k), url_decode(v)),
            None => (url_decode(pair), String::new()),
        })
        .collect()
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn form_urlencode(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (idx, (k, v)) in pairs.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        percent_encode_into(k, &mut out);
        out.push('=');
        percent_encode_into(v, &mut out);
    }
    out
}

fn percent_encode_into(s: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
}

fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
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
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        }
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    fn send_loopback_request(addr: std::net::SocketAddr, path: &str) -> String {
        let mut s = TcpStream::connect(addr).expect("connect loopback");
        s.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
        s.write_all(req.as_bytes()).expect("write request");
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        resp
    }

    #[test]
    fn test_issue_315_is_hosted_slicevm_origin() {
        assert!(is_hosted_slicevm_origin(Some("https://api.slicevm.com")));
        assert!(is_hosted_slicevm_origin(Some("https://slicevm.com")));
        assert!(is_hosted_slicevm_origin(Some(
            "https://api.slicevm.com:443/v1"
        )));
        assert!(!is_hosted_slicevm_origin(Some("http://127.0.0.1:8787")));
        assert!(!is_hosted_slicevm_origin(Some("http://api.slicevm.com")));
        assert!(!is_hosted_slicevm_origin(Some("https://evilslicevm.com")));
        assert!(!is_hosted_slicevm_origin(None));
    }

    #[test]
    fn test_issue_315_hosted_origin_redirects_signed_in_and_denied_without_leaking_params() {
        // 1. Hosted signed-in -> 302 Location: https://slicevm.com/console/cli-signed-in/
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            send_loopback_request(addr, "/callback?code=secret_code_123&state=state_ok")
        });
        let code = wait_for_loopback_callback_for_origin(
            &listener,
            "state_ok",
            Duration::from_secs(5),
            Some("https://api.slicevm.com"),
        )
        .expect("code should be returned");
        assert_eq!(code, "secret_code_123");
        let resp = handle.join().unwrap();
        assert!(resp.starts_with("HTTP/1.1 302 Found\r\n"), "resp: {resp}");
        assert!(
            resp.contains("Location: https://slicevm.com/console/cli-signed-in/\r\n"),
            "resp: {resp}"
        );
        assert!(
            !resp.contains("secret_code_123") && !resp.contains("state_ok"),
            "redirect must not carry sensitive query params: {resp}"
        );

        // 2. Hosted access_denied -> 302 Location: https://slicevm.com/console/cli-denied/
        let listener2 = TcpListener::bind("127.0.0.1:0").expect("bind2");
        let addr2 = listener2.local_addr().unwrap();
        let handle2 = std::thread::spawn(move || {
            send_loopback_request(addr2, "/callback?error=access_denied&state=state_ok")
        });
        let err = wait_for_loopback_callback_for_origin(
            &listener2,
            "state_ok",
            Duration::from_secs(5),
            Some("https://api.slicevm.com"),
        )
        .expect_err("denied must return auth error");
        assert_eq!(err.code, "access_denied");
        let resp2 = handle2.join().unwrap();
        assert!(
            resp2.starts_with("HTTP/1.1 302 Found\r\n"),
            "resp2: {resp2}"
        );
        assert!(
            resp2.contains("Location: https://slicevm.com/console/cli-denied/\r\n"),
            "resp2: {resp2}"
        );
    }

    #[test]
    fn test_issue_315_local_origin_and_invalid_state_return_styled_html() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let bad = send_loopback_request(addr, "/callback?code=x&state=wrong");
            let ok = send_loopback_request(addr, "/callback?code=local_code&state=good");
            (bad, ok)
        });
        let code = wait_for_loopback_callback_for_origin(
            &listener,
            "good",
            Duration::from_secs(5),
            Some("http://127.0.0.1:8787"),
        )
        .expect("local callback succeeds");
        assert_eq!(code, "local_code");
        let (bad_resp, ok_resp) = handle.join().unwrap();
        assert!(bad_resp.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        assert!(bad_resp.contains("<style>") && bad_resp.contains("Invalid OAuth state"));
        assert!(ok_resp.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(ok_resp.contains("<style>") && ok_resp.contains("Signed in to Slice Cloud"));
    }
}
