//! Fail-closed `.env` loader, `--audit-egress-file` secret ingestion, and Auto-DLP registration.

use anyhow::{Context, Result};
use slice_sandbox::CapabilityToken;
use std::path::Path;

#[inline]
pub(crate) fn push_unique_audit_secret(audit_secrets: &mut Vec<String>, secret: String) {
    if !secret.is_empty() && !audit_secrets.contains(&secret) {
        audit_secrets.push(secret);
    }
}

#[inline]
pub(crate) fn maybe_register_sensitive_env_dlp(
    key: &str,
    val: &str,
    audit_secrets: &mut Vec<String>,
) {
    if slice_sandbox::is_auto_dlp_env_entry(key, val) {
        push_unique_audit_secret(audit_secrets, val.to_string());
    }
}

#[inline]
fn unquote_secret_value(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

#[inline]
fn is_dotenv_identifier(key: &str) -> bool {
    !key.is_empty()
        && !key.as_bytes()[0].is_ascii_digit()
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Parses and registers secrets from an `--audit-egress-file` / `SLICE_AUDIT_EGRESS_FILE` path.
///
/// Security: Fails closed if `sec_path` is missing, unreadable, a directory, or invalid UTF-8.
/// Supports `.env`-style `KEY=VALUE` / `export KEY="VALUE"` entries (for any `KEY` identifier,
/// regardless of key naming heuristics), raw one-secret-per-line entries, and raw Base64 tokens
/// ending in `=` or `==` padding.
pub(crate) fn load_audit_egress_file(
    sec_path: &Path,
    audit_secrets: &mut Vec<String>,
) -> Result<usize> {
    let raw = std::fs::read_to_string(sec_path)
        .with_context(|| format!("Failed to read --audit-egress-file {}", sec_path.display()))?;
    let before = audit_secrets.len();
    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let stripped = line
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(line);
        if let Some((raw_k, raw_v)) = stripped.split_once('=') {
            let k = raw_k.trim();
            let v_trimmed = raw_v.trim();
            // Distinguish `KEY=VALUE` from a bare Base64 token with `=` / `==` padding on its own line.
            let looks_like_b64_padding =
                raw_line.trim_start() == stripped && (v_trimmed.is_empty() || v_trimmed == "=");
            if is_dotenv_identifier(k) && !looks_like_b64_padding {
                let val = unquote_secret_value(v_trimmed);
                push_unique_audit_secret(audit_secrets, val.to_string());
                continue;
            }
        }
        let secret = unquote_secret_value(line);
        push_unique_audit_secret(audit_secrets, secret.to_string());
    }
    Ok(audit_secrets.len().saturating_sub(before))
}

/// Registers a comma-delimited `--audit-egress` / `audit_egress` specification (`"auto"` or literal tokens).
pub(crate) fn register_audit_egress_spec(
    spec: &str,
    base_dir: Option<&Path>,
    caps: &CapabilityToken,
    audit_secrets: &mut Vec<String>,
) -> Result<()> {
    for token in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if token.eq_ignore_ascii_case("auto") {
            if let Some(dir) = base_dir {
                let dotenv_path = dir.join(".env");
                if dotenv_path.exists() {
                    let raw = std::fs::read_to_string(&dotenv_path).with_context(|| {
                        format!(
                            "Failed to read {} for --audit-egress=auto",
                            dotenv_path.display()
                        )
                    })?;
                    let (_, secrets) = slice_sandbox::parse_dotenv_content(&raw);
                    for sec in secrets {
                        push_unique_audit_secret(audit_secrets, sec);
                    }
                }
            }
            for (k, v) in &caps.allowed_env_keys {
                maybe_register_sensitive_env_dlp(k, v, audit_secrets);
            }
        } else {
            push_unique_audit_secret(audit_secrets, token.to_string());
        }
    }
    Ok(())
}

/// Fail-closed `.env` file reader that grants `KEY=VALUE` environment variables in `caps`
/// (preserving any higher-precedence keys already set unless `override_existing` is `true`) and
/// auto-registers sensitive credentials (`*_SECRET*`, `*_TOKEN*`, `*_KEY*`, `*_PASSWORD*`,
/// `*_PRIVATE*`, `*_CREDENTIAL*`, `*_AUTH*`) into `audit_secrets`.
pub(crate) fn apply_dotenv_file_with_precedence(
    dotenv_path: &Path,
    caps: &mut CapabilityToken,
    audit_secrets: &mut Vec<String>,
    override_existing: bool,
) -> Result<usize> {
    let raw = std::fs::read_to_string(dotenv_path)
        .with_context(|| format!("Failed to read --env-file {}", dotenv_path.display()))?;
    let (pairs, secrets) = slice_sandbox::parse_dotenv_content(&raw);
    for (k, v) in pairs {
        if override_existing {
            caps.allowed_env_keys.insert(k, v);
        } else {
            caps.allowed_env_keys.entry(k).or_insert(v);
        }
    }
    let count = secrets.len();
    for sec in secrets {
        push_unique_audit_secret(audit_secrets, sec);
    }
    Ok(count)
}

#[inline]
pub(crate) fn apply_dotenv_file_to_caps_and_dlp(
    dotenv_path: &Path,
    caps: &mut CapabilityToken,
    audit_secrets: &mut Vec<String>,
) -> Result<usize> {
    apply_dotenv_file_with_precedence(dotenv_path, caps, audit_secrets, false)
}

/// Parses a `--secret=NAME@host[,host...]` or `--secret-plain=NAME@host[,host...]` specification.
pub(crate) fn parse_scoped_secret_cli_spec(
    spec: &str,
    flag_name: &str,
) -> Result<(String, Vec<String>)> {
    let Some((raw_name, raw_hosts)) = spec.split_once('@') else {
        anyhow::bail!(
            "Invalid {} spec {:?}: expected NAME@host[,host...]",
            flag_name,
            spec
        );
    };
    let name = raw_name.trim();
    if name.is_empty() {
        anyhow::bail!(
            "Invalid {} spec {:?}: secret env var name cannot be empty",
            flag_name,
            spec
        );
    }
    let hosts: Vec<String> = raw_hosts
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(ToString::to_string)
        .collect();
    if hosts.is_empty() {
        anyhow::bail!(
            "Invalid {} spec {:?}: at least one allowed host is required after '@'",
            flag_name,
            spec
        );
    }
    Ok((name.to_string(), hosts))
}

/// Resolves host-scoped secret bindings (`--secret`, `--secret-plain`, and `slice.toml` `secrets`)
/// from process environment or `--env-file` (`caps.allowed_env_keys`), removes their real values
/// from plain `audit_secrets` so env-name heuristics never override scoping, and exposes either
/// an opaque per-run placeholder or the plaintext value in `caps.allowed_env_keys` (`#333`).
pub(crate) fn resolve_scoped_secrets(
    specs: &[(String, Vec<String>, bool)],
    caps: &mut CapabilityToken,
    audit_secrets: &mut Vec<String>,
    scoped_secrets: &mut Vec<slice_sandbox::ScopedSecret>,
) -> Result<()> {
    for (name, hosts, use_placeholder) in specs {
        let value = std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| {
                caps.allowed_env_keys
                    .get(name)
                    .filter(|v| !v.is_empty())
                    .cloned()
            })
            .with_context(|| {
                format!(
                    "Scoped secret '{}' is not set in --env-file or process environment",
                    name
                )
            })?;

        audit_secrets.retain(|s| s != &value);
        if *use_placeholder {
            let placeholder = slice_engine::SliceIsolate::generate_scoped_secret_placeholder();
            caps.allowed_env_keys
                .insert(name.clone(), placeholder.clone());
            scoped_secrets.push(slice_sandbox::ScopedSecret {
                value,
                hosts: hosts.clone(),
                placeholder: Some(placeholder),
            });
        } else {
            caps.allowed_env_keys.insert(name.clone(), value.clone());
            scoped_secrets.push(slice_sandbox::ScopedSecret {
                value,
                hosts: hosts.clone(),
                placeholder: None,
            });
        }
    }
    Ok(())
}
