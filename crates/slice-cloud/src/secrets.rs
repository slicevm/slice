//! `slice cloud secrets list|set|delete` and client-side v1 X25519 + HKDF-SHA256 + AES-256-GCM sealing (#335).

use crate::auth::{resolve_authenticated_client, send_authenticated};
use crate::cli::{CloudError, ExitCode, GlobalCloudFlags, OutputMode, parse_flag_value};
use crate::http::{CloudHttpClient, HttpRequest};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral};
use ring::hkdf::{HKDF_SHA256, KeyType, Salt};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::path::Path;

/// Maximum secret value size in bytes (4096 bytes).
pub const MAX_SECRET_VALUE_BYTES: usize = 4096;

/// Maximum number of hosts per secret.
pub const MAX_SECRET_HOSTS: usize = 5;

const SEAL_INFO_V1: &[u8] = b"slice-secret-v1";

struct Aes256KeyLen;

impl KeyType for Aes256KeyLen {
    fn len(&self) -> usize {
        32
    }
}

/// Validates a cloud secret name against `^[A-Z][A-Z0-9_]{0,63}$`.
pub fn validate_secret_name(name: &str) -> Result<(), CloudError> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return Err(CloudError::validation(format!(
            "invalid secret name '{}': must match ^[A-Z][A-Z0-9_]{{0,63}}$",
            name
        )));
    }
    if !bytes[0].is_ascii_uppercase()
        || !bytes[1..]
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
    {
        return Err(CloudError::validation(format!(
            "invalid secret name '{}': must match ^[A-Z][A-Z0-9_]{{0,63}}$",
            name
        )));
    }
    Ok(())
}

/// Validates a secret's host allowlist: 1 to 5 exact host names (or `host:port`), no wildcards.
pub fn validate_secret_hosts(hosts: &[String]) -> Result<(), CloudError> {
    if hosts.is_empty() || hosts.len() > MAX_SECRET_HOSTS {
        return Err(CloudError::validation(format!(
            "secret must specify between 1 and {} exact hosts (got {})",
            MAX_SECRET_HOSTS,
            hosts.len()
        )));
    }
    for h in hosts {
        let trimmed = h.trim();
        if trimmed.is_empty()
            || trimmed.contains('*')
            || trimmed.contains("://")
            || trimmed.contains('/')
            || trimmed.bytes().any(|b| b.is_ascii_whitespace())
        {
            return Err(CloudError::validation(format!(
                "invalid secret host '{}': must be an exact host name (no wildcards, scheme, or path)",
                h
            )));
        }
    }
    Ok(())
}

/// Validates a secret's mode (`egress` or `code`).
pub fn validate_secret_mode(mode: &str) -> Result<&'static str, CloudError> {
    match mode {
        "egress" => Ok("egress"),
        "code" => Ok("code"),
        other => Err(CloudError::validation(format!(
            "invalid secret mode '{}': expected 'egress' or 'code'",
            other
        ))),
    }
}

/// Validates a secret value (non-empty and <= 4096 bytes) without ever echoing the value.
pub fn validate_secret_value(value: &str) -> Result<(), CloudError> {
    if value.is_empty() {
        return Err(CloudError::validation("secret value cannot be empty"));
    }
    if value.len() > MAX_SECRET_VALUE_BYTES {
        return Err(CloudError::validation(format!(
            "secret value exceeds maximum length of {} bytes",
            MAX_SECRET_VALUE_BYTES
        )));
    }
    Ok(())
}

/// Encodes `data` as unpadded Base64URL (RFC 4648 Section 5).
pub fn base64url_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
    }
    out
}

/// Decodes unpadded Base64URL (RFC 4648 Section 5).
pub fn base64url_decode(input: &str) -> Result<Vec<u8>, CloudError> {
    let bytes = input.as_bytes();
    if bytes.len() % 4 == 1 {
        return Err(CloudError::validation("invalid base64url length"));
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for &b in bytes {
        let val: u32 = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'-' => 62,
            b'_' => 63,
            _ => {
                return Err(CloudError::validation("invalid base64url character"));
            }
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    if bits > 0 && (buf & ((1u32 << bits) - 1)) != 0 {
        return Err(CloudError::validation(
            "invalid non-zero trailing base64url bits",
        ));
    }
    Ok(out)
}

/// Seals a plaintext secret value on the client into a v1 envelope using X25519 + HKDF-SHA256 + AES-256-GCM:
///
/// `v1.<keyId>.<b64url(eph.public)>.<b64url(nonce)>.<b64url(ciphertext || tag)>`
///
/// AAD binds the envelope to `"slice-secret-v1|<accountId>|<NAME>"`.
pub fn seal_secret_v1(
    key_id: &str,
    public_key_b64url: &str,
    account_id: &str,
    name: &str,
    value: &str,
) -> Result<String, CloudError> {
    if key_id.is_empty() || account_id.is_empty() {
        return Err(CloudError::new(
            "invalid_public_key",
            "service returned incomplete secret public key metadata",
            ExitCode::Unexpected,
        ));
    }
    validate_secret_name(name)?;
    validate_secret_value(value)?;

    let peer_pub_bytes = base64url_decode(public_key_b64url).map_err(|_| {
        CloudError::new(
            "invalid_public_key",
            "service returned invalid base64url secret public key",
            ExitCode::Unexpected,
        )
    })?;
    if peer_pub_bytes.len() != 32 {
        return Err(CloudError::new(
            "invalid_public_key",
            format!(
                "expected 32-byte X25519 public key, got {} bytes",
                peer_pub_bytes.len()
            ),
            ExitCode::Unexpected,
        ));
    }

    let rng = SystemRandom::new();
    let eph_priv = EphemeralPrivateKey::generate(&X25519, &rng).map_err(|_| {
        CloudError::new(
            "seal_error",
            "failed to generate ephemeral X25519 key pair",
            ExitCode::Unexpected,
        )
    })?;
    let eph_pub = eph_priv.compute_public_key().map_err(|_| {
        CloudError::new(
            "seal_error",
            "failed to derive ephemeral X25519 public key",
            ExitCode::Unexpected,
        )
    })?;
    let eph_pub_bytes = eph_pub.as_ref().to_vec();

    let mut nonce_bytes = [0u8; 12];
    rng.fill(&mut nonce_bytes).map_err(|_| {
        CloudError::new(
            "seal_error",
            "failed to generate random AES-GCM nonce",
            ExitCode::Unexpected,
        )
    })?;

    let peer_pub = UnparsedPublicKey::new(&X25519, &peer_pub_bytes);
    let sealed_bytes: Vec<u8> = agree_ephemeral(eph_priv, &peer_pub, |shared| {
        if shared.len() != 32 || shared.iter().all(|&b| b == 0) {
            return Err(CloudError::new(
                "seal_error",
                "rejected low-order X25519 shared secret",
                ExitCode::Unexpected,
            ));
        }

        let mut salt_bytes = [0u8; 64];
        salt_bytes[..32].copy_from_slice(&eph_pub_bytes);
        salt_bytes[32..].copy_from_slice(&peer_pub_bytes);
        let salt = Salt::new(HKDF_SHA256, &salt_bytes);
        let prk = salt.extract(shared);
        let okm = prk.expand(&[SEAL_INFO_V1], Aes256KeyLen).map_err(|_| {
            CloudError::new(
                "seal_error",
                "HKDF-SHA256 key expansion failed",
                ExitCode::Unexpected,
            )
        })?;
        let mut key_bytes = [0u8; 32];
        okm.fill(&mut key_bytes).map_err(|_| {
            CloudError::new(
                "seal_error",
                "HKDF-SHA256 key material extraction failed",
                ExitCode::Unexpected,
            )
        })?;

        let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes).map_err(|_| {
            CloudError::new(
                "seal_error",
                "AES-256-GCM key initialization failed",
                ExitCode::Unexpected,
            )
        })?;
        let key = LessSafeKey::new(unbound);
        let aad_str = format!("slice-secret-v1|{}|{}", account_id, name);
        let mut in_out = value.as_bytes().to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce_bytes),
            Aad::from(aad_str.as_bytes()),
            &mut in_out,
        )
        .map_err(|_| {
            CloudError::new(
                "seal_error",
                "AES-256-GCM encryption failed",
                ExitCode::Unexpected,
            )
        })?;
        Ok(in_out)
    })
    .map_err(|_| {
        CloudError::new(
            "seal_error",
            "X25519 key agreement failed (invalid or low-order public key)",
            ExitCode::Unexpected,
        )
    })??;

    Ok(format!(
        "v1.{}.{}.{}.{}",
        key_id,
        base64url_encode(&eph_pub_bytes),
        base64url_encode(&nonce_bytes),
        base64url_encode(&sealed_bytes)
    ))
}

/// Entrypoint for `slice cloud secrets <list|set|delete>`.
pub fn cmd_secrets(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.is_empty() {
        return Err(CloudError::usage(
            "usage: slice cloud secrets <list|set|delete> [options]",
        ));
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    match sub {
        "list" => cmd_secrets_list(rest, global, mode),
        "set" => cmd_secrets_set(rest, global, mode),
        "delete" => cmd_secrets_delete(rest, global, mode),
        other => Err(CloudError::usage(format!(
            "unknown 'slice cloud secrets' subcommand '{}'; expected list, set, or delete",
            other
        ))),
    }
}

fn cmd_secrets_list(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if let Some(bad) = args.first() {
        return Err(CloudError::usage(format!(
            "unexpected argument '{}' for 'slice cloud secrets list'",
            bad
        )));
    }
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get("/v1/manage/secrets"),
    )?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }
    let secrets = val["secrets"]
        .as_array()
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();
    if secrets.is_empty() {
        println!("No secrets configured.");
        return Ok(());
    }
    for s in &secrets {
        let name = s["name"].as_str().unwrap_or("-");
        let hosts = s["hosts"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        let smode = s["mode"].as_str().unwrap_or("egress");
        let last_used = s["lastUsedAt"].as_str().unwrap_or("never");
        let used_by = s["usedBy"]
            .as_array()
            .map(|arr| {
                let items: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
                if items.is_empty() {
                    "-".to_string()
                } else {
                    items.join(",")
                }
            })
            .unwrap_or_else(|| "-".to_string());
        println!(
            "{}  hosts=[{}]  mode={}  lastUsed={}  usedBy=[{}]",
            name, hosts, smode, last_used, used_by
        );
    }
    Ok(())
}

fn read_secret_value_from_dotenv(path: &Path, name: &str) -> Result<String, CloudError> {
    let raw = std::fs::read_to_string(path).map_err(|e| {
        CloudError::validation(format!(
            "failed to read dotenv file '{}': {}",
            path.display(),
            e
        ))
    })?;
    let (pairs, _) = slice_sandbox::parse_dotenv_content(&raw);
    for (k, v) in pairs {
        if k == name {
            return Ok(v);
        }
    }
    Err(CloudError::validation(format!(
        "secret '{}' not found in dotenv file '{}'",
        name,
        path.display()
    )))
}

fn read_secret_value_from_stdin_or_prompt(
    name: &str,
    mode: &OutputMode,
) -> Result<String, CloudError> {
    if !mode.stdin_tty {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf).map_err(|e| {
            CloudError::validation(format!("failed to read secret value from stdin: {}", e))
        })?;
        if buf.ends_with("\r\n") {
            buf.truncate(buf.len() - 2);
        } else if buf.ends_with('\n') {
            buf.pop();
        }
        return Ok(buf);
    }

    if mode.non_interactive {
        return Err(CloudError::usage(
            "cannot prompt for secret value in --non-interactive mode; pipe via stdin or use --from-env / --from-dotenv",
        ));
    }

    eprint!("Enter secret value for {}: ", name);
    let _ = std::io::stderr().flush();

    #[cfg(unix)]
    {
        let _ = std::process::Command::new("stty")
            .arg("-echo")
            .stdin(std::process::Stdio::inherit())
            .status();
        let mut line = String::new();
        let read_res = std::io::stdin().read_line(&mut line);
        let _ = std::process::Command::new("stty")
            .arg("echo")
            .stdin(std::process::Stdio::inherit())
            .status();
        eprintln!();
        read_res.map_err(|e| {
            CloudError::validation(format!("failed to read secret value from prompt: {}", e))
        })?;
        if line.ends_with("\r\n") {
            line.truncate(line.len() - 2);
        } else if line.ends_with('\n') {
            line.pop();
        }
        Ok(line)
    }

    #[cfg(windows)]
    {
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "$s = Read-Host -AsSecureString; $b = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($s); try { [Runtime.InteropServices.Marshal]::PtrToStringAuto($b) } finally { [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($b) }",
            ])
            .stdin(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::inherit())
            .output()
            .map_err(|e| {
                CloudError::validation(format!("failed to read hidden secret prompt: {}", e))
            })?;
        let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
        if s.ends_with("\r\n") {
            s.truncate(s.len() - 2);
        } else if s.ends_with('\n') {
            s.pop();
        }
        Ok(s)
    }
}

fn fetch_public_key(
    client: &CloudHttpClient,
    store: &crate::credentials::CredentialStore,
    auth: &mut crate::credentials::ResolvedAuth,
) -> Result<(String, String, String), CloudError> {
    let resp = send_authenticated(
        client,
        store,
        auth,
        &HttpRequest::get("/v1/manage/secrets/public-key"),
    )?;
    let val: Value = resp.json()?;
    let key_id = val["keyId"].as_str().unwrap_or("").to_string();
    let public_key = val["publicKey"].as_str().unwrap_or("").to_string();
    let account_id = val["accountId"].as_str().unwrap_or("").to_string();
    if key_id.is_empty() || public_key.is_empty() || account_id.is_empty() {
        return Err(CloudError::new(
            "invalid_public_key",
            "service returned incomplete /v1/manage/secrets/public-key response",
            ExitCode::Unexpected,
        ));
    }
    Ok((key_id, public_key, account_id))
}

fn cmd_secrets_set(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut name: Option<String> = None;
    let mut hosts: Vec<String> = Vec::new();
    let mut secret_mode: Option<&'static str> = None;
    let mut from_env: Option<String> = None;
    let mut from_dotenv: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        if let Some(h) = parse_flag_value(args, &mut i, "--host")? {
            for part in h.split(',') {
                let p = part.trim();
                if !p.is_empty() {
                    hosts.push(p.to_string());
                }
            }
        } else if let Some(m) = parse_flag_value(args, &mut i, "--mode")? {
            secret_mode = Some(validate_secret_mode(m.trim())?);
        } else if let Some(var) = parse_flag_value(args, &mut i, "--from-env")? {
            if var.trim().is_empty() {
                return Err(CloudError::usage("--from-env requires an env var name"));
            }
            from_env = Some(var.trim().to_string());
        } else if let Some(file) = parse_flag_value(args, &mut i, "--from-dotenv")? {
            if file.trim().is_empty() {
                return Err(CloudError::usage("--from-dotenv requires a file path"));
            }
            from_dotenv = Some(file.trim().to_string());
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud secrets set'",
                args[i]
            )));
        } else if name.is_none() {
            name = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(
                "refusing to accept secret value as a positional argument; pipe via stdin, use --from-env, --from-dotenv, or enter at the prompt",
            ));
        }
        i += 1;
    }

    let name = name.ok_or_else(|| {
        CloudError::usage(
            "usage: slice cloud secrets set NAME [--host H ...] [--mode egress|code] [--from-env VAR | --from-dotenv FILE]",
        )
    })?;
    validate_secret_name(&name)?;

    if !hosts.is_empty() {
        validate_secret_hosts(&hosts)?;
    }
    if from_env.is_some() && from_dotenv.is_some() {
        return Err(CloudError::usage(
            "--from-env and --from-dotenv cannot be used together",
        ));
    }

    let value = if let Some(var) = from_env {
        std::env::var(&var).map_err(|_| {
            CloudError::validation(format!("environment variable '{}' is not set", var))
        })?
    } else if let Some(file) = from_dotenv {
        read_secret_value_from_dotenv(Path::new(&file), &name)?
    } else {
        read_secret_value_from_stdin_or_prompt(&name, mode)?
    };
    validate_secret_value(&value)?;

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;

    let mut attempt = 0;
    let resp = loop {
        attempt += 1;
        let (key_id, public_key, account_id) = fetch_public_key(&client, &store, &mut auth)?;
        let envelope = seal_secret_v1(&key_id, &public_key, &account_id, &name, &value)?;

        let mut payload = Map::new();
        payload.insert("envelope".to_string(), json!(envelope));
        if !hosts.is_empty() {
            payload.insert("hosts".to_string(), json!(hosts));
        }
        if let Some(m) = secret_mode {
            payload.insert("mode".to_string(), json!(m));
        }

        let req = HttpRequest::post_json(
            format!("/v1/manage/secrets/{}", name),
            &Value::Object(payload),
        )?
        .with_idempotency_key(CloudHttpClient::generate_idempotency_key());

        match send_authenticated(&client, &store, &mut auth, &req) {
            Ok(r) => break r,
            Err(err) if attempt == 1 && err.http_status == Some(409) && err.code == "stale_key" => {
                // Public key rotated on the service; fetch fresh key and reseal once.
                continue;
            }
            Err(err) => return Err(err),
        }
    };

    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }
    let created = val["created"].as_bool().unwrap_or(resp.status == 201);
    let verb = if created { "created" } else { "updated" };
    println!("Secret '{}' {}.", name, verb);
    Ok(())
}

fn cmd_secrets_delete(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut name: Option<String> = None;
    let mut force = false;

    let mut i = 0;
    while i < args.len() {
        if args[i] == "--force" {
            force = true;
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud secrets delete'",
                args[i]
            )));
        } else if name.is_none() {
            name = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud secrets delete'",
                args[i]
            )));
        }
        i += 1;
    }

    let name =
        name.ok_or_else(|| CloudError::usage("usage: slice cloud secrets delete NAME [--force]"))?;
    validate_secret_name(&name)?;

    let path = if force {
        format!("/v1/manage/secrets/{}?force=1", name)
    } else {
        format!("/v1/manage/secrets/{}", name)
    };
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(&client, &store, &mut auth, &HttpRequest::delete(path))?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }
    println!("Secret '{}' deleted.", name);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_secret_v1_for_test(
        envelope: &str,
        priv_b64url: &str,
        pub_b64url: &str,
        account_id: &str,
        name: &str,
    ) -> Result<String, String> {
        let parts: Vec<&str> = envelope.split('.').collect();
        if parts.len() != 5 || parts[0] != "v1" {
            return Err("invalid envelope format".to_string());
        }
        let eph_pub_vec = base64url_decode(parts[2]).map_err(|e| e.message)?;
        let nonce_vec = base64url_decode(parts[3]).map_err(|e| e.message)?;
        let mut sealed = base64url_decode(parts[4]).map_err(|e| e.message)?;
        let priv_vec = base64url_decode(priv_b64url).map_err(|e| e.message)?;
        let pub_vec = base64url_decode(pub_b64url).map_err(|e| e.message)?;

        let priv_arr: [u8; 32] = priv_vec.try_into().map_err(|_| "priv len")?;
        let eph_arr: [u8; 32] = eph_pub_vec.clone().try_into().map_err(|_| "eph len")?;
        let nonce_arr: [u8; 12] = nonce_vec.try_into().map_err(|_| "nonce len")?;

        let static_sec = x25519_dalek::StaticSecret::from(priv_arr);
        let eph_pub = x25519_dalek::PublicKey::from(eph_arr);
        let shared = static_sec.diffie_hellman(&eph_pub);
        if shared.as_bytes().iter().all(|&b| b == 0) {
            return Err("all-zero shared secret".to_string());
        }

        let mut salt_bytes = [0u8; 64];
        salt_bytes[..32].copy_from_slice(&eph_pub_vec);
        salt_bytes[32..].copy_from_slice(&pub_vec);
        let salt = Salt::new(HKDF_SHA256, &salt_bytes);
        let prk = salt.extract(shared.as_bytes());
        let okm = prk
            .expand(&[SEAL_INFO_V1], Aes256KeyLen)
            .map_err(|_| "hkdf expand")?;
        let mut key_bytes = [0u8; 32];
        okm.fill(&mut key_bytes).map_err(|_| "hkdf fill")?;

        let unbound = UnboundKey::new(&AES_256_GCM, &key_bytes).map_err(|_| "aes key")?;
        let key = LessSafeKey::new(unbound);
        let aad_str = format!("slice-secret-v1|{}|{}", account_id, name);
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_arr),
                Aad::from(aad_str.as_bytes()),
                &mut sealed,
            )
            .map_err(|_| "aes-gcm open failed")?;
        String::from_utf8(plain.to_vec()).map_err(|e| e.to_string())
    }

    #[test]
    fn test_issue_335_interop_vector_and_roundtrip_aad_binding() {
        let priv_b64 = "2D-k6ibDW47O_YN1IR9uUUjEOEl2LBhoiEWk7Svz61c";
        let pub_b64 = "z-Xzzt6eH0MrdbqL_sl_qW56wBPWZf23GxKcWhawkWA";
        let key_id = "a0511353084cb181";
        let account_id = "acc_aaaaaaaaaaaaaaaa";
        let name = "OPENAI_API_KEY";
        let expected_val = "sk-interop-0123456789";
        let vector_env = "v1.a0511353084cb181.SwnI4Xg6tAM02edA0snqQ_INPno6eYIrH4g1kDwTlRE.paaIVWwcBRyEXLW9.hPUGCA3aKegOiCb0RuDVvdCJ7J8BzLrKqqO-en6_JOM37qOtqg";

        // 1. Open the exact interop test vector from #335.
        let opened_vec = open_secret_v1_for_test(vector_env, priv_b64, pub_b64, account_id, name)
            .expect("must open #335 interop vector");
        assert_eq!(opened_vec, expected_val);

        // 2. Seal fresh envelope with our client implementation and open it with the throwaway private key.
        let sealed = seal_secret_v1(key_id, pub_b64, account_id, name, expected_val)
            .expect("seal_secret_v1 should succeed");
        assert!(sealed.starts_with("v1.a0511353084cb181."));
        assert!(!sealed.contains('='));
        assert!(!sealed.contains(expected_val));

        let opened = open_secret_v1_for_test(&sealed, priv_b64, pub_b64, account_id, name)
            .expect("freshly sealed envelope must open");
        assert_eq!(opened, expected_val);

        // 3. AAD binding: wrong secret name or wrong accountId must fail to open.
        assert!(
            open_secret_v1_for_test(&sealed, priv_b64, pub_b64, account_id, "OTHER_KEY").is_err(),
            "different secret name must fail AAD verification"
        );
        assert!(
            open_secret_v1_for_test(&sealed, priv_b64, pub_b64, "acc_bbbbbbbbbbbbbbbb", name)
                .is_err(),
            "different accountId must fail AAD verification"
        );
    }

    #[test]
    fn test_issue_335_validators() {
        assert!(validate_secret_name("OPENAI_API_KEY").is_ok());
        assert!(validate_secret_name("A").is_ok());
        assert!(validate_secret_name(&"A".repeat(64)).is_ok());
        assert!(validate_secret_name(&"A".repeat(65)).is_err());
        assert!(validate_secret_name("lowercase").is_err());
        assert!(validate_secret_name("1BAD").is_err());
        assert!(validate_secret_name("BAD-NAME").is_err());

        assert!(validate_secret_hosts(&["api.openai.com".to_string()]).is_ok());
        assert!(validate_secret_hosts(&[]).is_err());
        assert!(validate_secret_hosts(&["*.openai.com".to_string()]).is_err());
        assert!(validate_secret_hosts(&["https://api.openai.com".to_string()]).is_err());
        assert!(validate_secret_hosts(&vec!["a.com".to_string(); 6]).is_err());

        assert_eq!(validate_secret_mode("egress").unwrap(), "egress");
        assert_eq!(validate_secret_mode("code").unwrap(), "code");
        assert!(validate_secret_mode("plain").is_err());

        assert!(validate_secret_value("x").is_ok());
        assert!(validate_secret_value("").is_err());
        assert!(validate_secret_value(&"x".repeat(4097)).is_err());
    }
}
