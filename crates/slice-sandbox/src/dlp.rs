//! Centralized Multi-Encoding Outbound Egress Secret DLP Scanner (`AhoCorasickKind::DFA`).
//!
//! Expands registered audit secrets into raw, lowercase/uppercase hexadecimal, percent-encoded
//! (`encodeURIComponent`, `application/x-www-form-urlencoded`, and full `%XX`/`%xx`), and all 3
//! Base64 / Base64URL byte-alignment (`offset = 0, 1, 2`) interior slices, then compiles and caches
//! a thread-local `AhoCorasickKind::DFA` automaton for single-pass `O(candidate)` scanning.

use crate::compartment::SandboxViolation;

#[inline]
fn base64_encode_dlp(data: &[u8], url_safe: bool) -> String {
    const STD_TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL_TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let table = if url_safe { URL_TABLE } else { STD_TABLE };
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let (chunks, rem) = data.as_chunks::<3>();
    for chunk in chunks {
        let triple = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(table[((triple >> 18) & 0x3f) as usize] as char);
        out.push(table[((triple >> 12) & 0x3f) as usize] as char);
        out.push(table[((triple >> 6) & 0x3f) as usize] as char);
        out.push(table[(triple & 0x3f) as usize] as char);
    }
    if !rem.is_empty() {
        let b0 = rem[0] as u32;
        let b1 = if rem.len() > 1 { rem[1] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8);
        out.push(table[((triple >> 18) & 0x3f) as usize] as char);
        out.push(table[((triple >> 12) & 0x3f) as usize] as char);
        if rem.len() > 1 {
            out.push(table[((triple >> 6) & 0x3f) as usize] as char);
        } else if !url_safe {
            out.push('=');
        }
        if !url_safe {
            out.push('=');
        }
    }
    out
}

#[inline]
fn push_unique_dlp_pattern(out: &mut Vec<String>, pat: String) {
    if !pat.is_empty() && !out.contains(&pat) {
        out.push(pat);
    }
}

#[inline]
fn hex_encode_bytes(bytes: &[u8], uppercase: bool) -> String {
    let lut: &[u8; 16] = if uppercase {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(lut[(b >> 4) as usize] as char);
        out.push(lut[(b & 0x0f) as usize] as char);
    }
    out
}

#[inline]
fn url_encode_uri_component(bytes: &[u8], uppercase: bool, form_plus: bool) -> String {
    let lut: &[u8; 16] = if uppercase {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        if form_plus && b == b' ' {
            out.push('+');
            continue;
        }
        let unescaped = if form_plus {
            b.is_ascii_alphanumeric() || matches!(b, b'*' | b'-' | b'.' | b'_')
        } else {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
                )
        };
        if unescaped {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(lut[(b >> 4) as usize] as char);
            out.push(lut[(b & 0x0f) as usize] as char);
        }
    }
    out
}

#[inline]
fn full_percent_encode_bytes(bytes: &[u8], uppercase: bool) -> String {
    let lut: &[u8; 16] = if uppercase {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    let mut out = String::with_capacity(bytes.len() * 3);
    for &b in bytes {
        out.push('%');
        out.push(lut[(b >> 4) as usize] as char);
        out.push(lut[(b & 0x0f) as usize] as char);
    }
    out
}

/// Expands a registered audit `secret` into its deterministic exfiltration encodings:
/// - Raw `secret`
/// - Standard Base64 (`=`-padded and unpadded) and URL-safe Base64 (`-`, `_`) at offset 0
/// - All 3 Base64 / Base64URL triplet byte-alignment (`offset = 0, 1, 2`) interior quantum
///   slices (catching `btoa(prefix + secret + suffix)` for any surrounding prefix/suffix)
/// - Lowercase and uppercase hexadecimal (`hex_lower`, `hex_upper`) and full `%xx`/`%XX`
///   percent-encoding for secrets `>= 3` bytes
/// - `encodeURIComponent` and `URLSearchParams` (`+` form-encoded) percent-encodings
pub fn expand_egress_secret_variants(secret: &str, out: &mut Vec<String>) {
    if secret.is_empty() {
        return;
    }
    let bytes = secret.as_bytes();
    push_unique_dlp_pattern(out, secret.to_string());

    // Offset-0 full Base64 (padded + unpadded) and Base64URL
    let b64_std = base64_encode_dlp(bytes, false);
    let b64_url = base64_encode_dlp(bytes, true);
    let b64_std_unpadded = b64_std.trim_end_matches('=').to_string();
    push_unique_dlp_pattern(out, b64_std);
    push_unique_dlp_pattern(out, b64_std_unpadded);
    push_unique_dlp_pattern(out, b64_url);

    // All 3 byte-alignment (`offset = 0, 1, 2`) interior Base64 & Base64URL slices.
    // For `offset` leading pad bytes (`P = [0u8; offset] + bytes`, `total = offset + len`):
    // - `start_char`: `0` (`offset = 0`), `2` (`offset = 1`), `3` (`offset = 2`)
    // - `end_char`: `(total / 3) * 4` (drops any trailing partial quantum mixed with suffix bytes)
    if bytes.len() >= 5 {
        let mut scratch = Vec::with_capacity(bytes.len() + 2);
        for (offset, start_char) in [(0usize, 0usize), (1usize, 2usize), (2usize, 3usize)] {
            scratch.clear();
            scratch.resize(offset, 0u8);
            scratch.extend_from_slice(bytes);
            let end_char = (scratch.len() / 3) * 4;
            if end_char >= start_char + 5 {
                let enc_std = base64_encode_dlp(&scratch, false);
                if end_char <= enc_std.len() {
                    push_unique_dlp_pattern(out, enc_std[start_char..end_char].to_string());
                }
                let enc_url = base64_encode_dlp(&scratch, true);
                if end_char <= enc_url.len() {
                    push_unique_dlp_pattern(out, enc_url[start_char..end_char].to_string());
                }
            }
        }
    }

    // Hexadecimal and full `%xx`/`%XX` encodings for secrets `>= 3` bytes
    if bytes.len() >= 3 {
        push_unique_dlp_pattern(out, hex_encode_bytes(bytes, false));
        push_unique_dlp_pattern(out, hex_encode_bytes(bytes, true));
        push_unique_dlp_pattern(out, full_percent_encode_bytes(bytes, false));
        push_unique_dlp_pattern(out, full_percent_encode_bytes(bytes, true));
    }

    // `encodeURIComponent` and `application/x-www-form-urlencoded` percent-encodings
    let uri_upper = url_encode_uri_component(bytes, true, false);
    if uri_upper != secret {
        push_unique_dlp_pattern(out, uri_upper);
        push_unique_dlp_pattern(out, url_encode_uri_component(bytes, false, false));
    }
    let form_upper = url_encode_uri_component(bytes, true, true);
    if form_upper != secret {
        push_unique_dlp_pattern(out, form_upper);
        push_unique_dlp_pattern(out, url_encode_uri_component(bytes, false, true));
    }
}

#[inline]
fn hash_dlp_pattern_slice(secrets: &[String]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    secrets.len().hash(&mut h);
    for s in secrets {
        s.hash(&mut h);
    }
    h.finish()
}

/// Returns `true` if `secrets` was already produced by [`expand_egress_secret_variants`]
/// (avoiding double-expansion when callers pre-expand at registration time, while automatically
/// expanding raw secret slices passed directly to [`verify_egress_secrets_slice`]).
#[inline]
fn is_already_expanded_dlp_slice(secrets: &[String]) -> bool {
    let Some(first) = secrets.iter().find(|s| !s.is_empty()) else {
        return true;
    };
    let expected_b64 = base64_encode_dlp(first.as_bytes(), false);
    secrets.contains(&expected_b64)
}

type EgressDlpCacheEntry = (u64, usize, std::sync::Arc<aho_corasick::AhoCorasick>);

thread_local! {
    static EGRESS_DLP_AUTOMATON_CACHE: std::cell::RefCell<
        smallvec::SmallVec<[EgressDlpCacheEntry; 8]>,
    > = const { std::cell::RefCell::new(smallvec::SmallVec::new_const()) };
}

#[inline]
fn get_or_build_dlp_automaton(
    secrets: &[String],
) -> Option<std::sync::Arc<aho_corasick::AhoCorasick>> {
    if secrets.is_empty() {
        return None;
    }
    let key_hash = hash_dlp_pattern_slice(secrets);
    let key_len = secrets.len();
    EGRESS_DLP_AUTOMATON_CACHE.with(|cache_cell| {
        {
            let cache = cache_cell.borrow();
            for (h, len, ac) in cache.iter().rev() {
                if *h == key_hash && *len == key_len {
                    return Some(std::sync::Arc::clone(ac));
                }
            }
        }
        let expanded_owned: Vec<String>;
        let pattern_source: &[String] = if is_already_expanded_dlp_slice(secrets) {
            secrets
        } else {
            let mut out = Vec::with_capacity(secrets.len() * 14);
            for s in secrets {
                expand_egress_secret_variants(s, &mut out);
            }
            expanded_owned = out;
            &expanded_owned
        };
        let non_empty: Vec<&[u8]> = pattern_source
            .iter()
            .filter(|s| !s.is_empty())
            .map(String::as_bytes)
            .collect();
        if non_empty.is_empty() {
            return None;
        }
        let ac = aho_corasick::AhoCorasick::builder()
            .kind(Some(aho_corasick::AhoCorasickKind::DFA))
            .build(&non_empty)
            .or_else(|_| aho_corasick::AhoCorasick::new(&non_empty))
            .ok()?;
        let arc = std::sync::Arc::new(ac);
        let mut cache = cache_cell.borrow_mut();
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push((key_hash, key_len, std::sync::Arc::clone(&arc)));
        Some(arc)
    })
}

/// Scans `candidate` in a single `O(candidate)` pass using a thread-local cached
/// `AhoCorasickKind::DFA` automaton built over all raw, hex, percent-encoded, and
/// 0/1/2-byte-shifted Base64 + Base64URL secret variants.
#[inline]
pub fn verify_egress_secrets_slice(
    tenant_id: &str,
    secrets: &[String],
    candidate: &str,
) -> Result<(), SandboxViolation> {
    if secrets.is_empty() || candidate.is_empty() {
        return Ok(());
    }
    let candidate_bytes = candidate.as_bytes();
    if let Some(ac) = get_or_build_dlp_automaton(secrets) {
        if ac.is_match(candidate_bytes) {
            return Err(SandboxViolation::EgressSecretLeakBlocked {
                tenant_id: tenant_id.to_string(),
            });
        }
        return Ok(());
    }
    for pat in secrets {
        if !pat.is_empty() && memchr::memmem::find(candidate_bytes, pat.as_bytes()).is_some() {
            return Err(SandboxViolation::EgressSecretLeakBlocked {
                tenant_id: tenant_id.to_string(),
            });
        }
    }
    Ok(())
}

/// Stateful rolling-window Ring 4 Egress DLP scanner for incremental streaming responses
/// (`ReadableStream` / `text/event-stream` SSE) (`#133`).
///
/// Retains the trailing `max_pattern_len - 1` bytes from each chunk so a secret (raw, hex,
/// percent-encoded, Base64, or Base64URL) split across two adjacent `controller.enqueue()`
/// boundaries is still detected in `O(chunk)` time.
#[derive(Debug, Clone)]
pub struct RollingEgressDlpScanner {
    tenant_id: String,
    secrets: Vec<String>,
    overlap_len: usize,
    tail: Vec<u8>,
}

impl RollingEgressDlpScanner {
    /// Creates a new rolling DLP scanner for `tenant_id` and pre-expanded `secrets`.
    pub fn new(tenant_id: impl Into<String>, secrets: Vec<String>) -> Self {
        let max_len = secrets.iter().map(String::len).max().unwrap_or(0);
        let overlap_len = max_len.saturating_sub(1).min(4096);
        Self {
            tenant_id: tenant_id.into(),
            secrets,
            overlap_len,
            tail: Vec::new(),
        }
    }

    /// Returns `true` when no secrets are registered (zero-cost fast path).
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }

    /// Scans `chunk` together with the rolling overlap window from the previous chunk.
    pub fn scan_chunk(&mut self, chunk: &[u8]) -> Result<(), SandboxViolation> {
        if self.secrets.is_empty() || chunk.is_empty() {
            return Ok(());
        }
        let combined: std::borrow::Cow<'_, [u8]> = if self.tail.is_empty() {
            std::borrow::Cow::Borrowed(chunk)
        } else {
            let mut buf = Vec::with_capacity(self.tail.len() + chunk.len());
            buf.extend_from_slice(&self.tail);
            buf.extend_from_slice(chunk);
            std::borrow::Cow::Owned(buf)
        };

        let lossy = String::from_utf8_lossy(&combined);
        verify_egress_secrets_slice(&self.tenant_id, &self.secrets, &lossy)?;

        if !combined.is_ascii() {
            let b64 = base64_encode_dlp(&combined, false);
            verify_egress_secrets_slice(&self.tenant_id, &self.secrets, &b64)?;
        }

        if self.overlap_len > 0 {
            let keep = combined.len().min(self.overlap_len);
            let start = combined.len() - keep;
            self.tail.clear();
            self.tail.extend_from_slice(&combined[start..]);
        }
        Ok(())
    }
}

/// A credential that sandboxed code may send only to explicitly allowlisted hosts (`#333`).
///
/// - When `placeholder` is `Some(p)`, guest code holds `p` instead of `value`. On outbound
///   requests to a host in `hosts` (after `allow_net` verification), the runtime substitutes
///   `p -> value` in URL path/query and header values before any byte leaves the wire, and
///   scrubs `value -> p` in response headers and bodies returned to the guest.
/// - When `placeholder` is `None`, guest code holds `value` directly (e.g. for HMAC/SigV4/JWT
///   signing) while DLP still blocks `value` to any host outside `hosts` and on console/non-host sinks.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScopedSecret {
    /// The real secret value substituted on the wire for allowed hosts.
    pub value: String,
    /// Exact host names (or `host:port`) permitted to receive this secret.
    pub hosts: Vec<String>,
    /// Optional opaque placeholder exposed to guest code instead of `value`.
    pub placeholder: Option<String>,
}

/// Pre-compiled representation of a [`ScopedSecret`] with canonicalized host set and
/// pre-expanded multi-encoding DLP variants for single-pass Aho-Corasick scanning.
#[derive(Debug, Clone)]
pub struct CompiledScopedSecret {
    pub value: String,
    pub hosts: rustc_hash::FxHashSet<String>,
    pub placeholder: Option<String>,
    pub value_dlp_variants: Vec<String>,
    pub placeholder_dlp_variants: Vec<String>,
}

impl CompiledScopedSecret {
    /// Compiles a [`ScopedSecret`], returning `None` if `value` is empty.
    /// Wildcard `"*"` entries in `hosts` are intentionally ignored so a scoped secret
    /// can never be widened to arbitrary hosts.
    pub fn from_scoped(secret: ScopedSecret) -> Option<Self> {
        if secret.value.is_empty() {
            return None;
        }
        let mut hosts = rustc_hash::FxHashSet::default();
        for h in secret.hosts {
            if let Some(canon) = crate::net::canonicalize_net_grant_entry(&h)
                && canon != "*"
            {
                hosts.insert(canon);
            }
        }
        let mut value_dlp_variants = Vec::with_capacity(14);
        expand_egress_secret_variants(&secret.value, &mut value_dlp_variants);

        let placeholder = secret.placeholder.filter(|p| !p.is_empty());
        let mut placeholder_dlp_variants = Vec::new();
        if let Some(ref p) = placeholder {
            placeholder_dlp_variants.reserve(14);
            expand_egress_secret_variants(p, &mut placeholder_dlp_variants);
        }

        Some(Self {
            value: secret.value,
            hosts,
            placeholder,
            value_dlp_variants,
            placeholder_dlp_variants,
        })
    }

    /// Returns `true` iff `(clean_host, port)` is explicitly permitted by this scoped secret.
    #[inline]
    pub fn allows_host(&self, clean_host: &str, port: u16) -> bool {
        crate::net::check_net_host_grant(&self.hosts, clean_host, port, false).0
    }
}

/// Removes all expanded DLP variants of `value` from `global_secrets` so that registering a
/// [`ScopedSecret`] overrides any earlier env-name heuristic (`*_KEY`, `*_TOKEN`, etc.).
pub fn remove_secret_variants(global_secrets: &mut Vec<String>, value: &str) {
    if global_secrets.is_empty() || value.is_empty() {
        return;
    }
    let mut variants = Vec::with_capacity(14);
    expand_egress_secret_variants(value, &mut variants);
    global_secrets.retain(|existing| !variants.iter().any(|v| v == existing));
}

/// Scans `candidates` against `global_secrets` plus all [`CompiledScopedSecret`] entries that
/// are **not** permitted for `(clean_host, port)` in a single Aho-Corasick pass per candidate.
///
/// Zero-cost fast path when `scoped_secrets` is empty.
pub fn verify_egress_secrets_for_host(
    tenant_id: &str,
    global_secrets: &[String],
    scoped_secrets: &[CompiledScopedSecret],
    clean_host: &str,
    port: u16,
    candidates: &[&str],
) -> Result<(), SandboxViolation> {
    if scoped_secrets.is_empty() {
        if global_secrets.is_empty() {
            return Ok(());
        }
        for &c in candidates {
            verify_egress_secrets_slice(tenant_id, global_secrets, c)?;
        }
        return Ok(());
    }

    let mut blocked_len = global_secrets.len();
    for s in scoped_secrets {
        if !s.allows_host(clean_host, port) {
            blocked_len += s.value_dlp_variants.len() + s.placeholder_dlp_variants.len();
        }
    }
    if blocked_len == 0 {
        return Ok(());
    }

    let mut blocked = Vec::with_capacity(blocked_len);
    blocked.extend(global_secrets.iter().cloned());
    for s in scoped_secrets {
        if !s.allows_host(clean_host, port) {
            blocked.extend(s.value_dlp_variants.iter().cloned());
            blocked.extend(s.placeholder_dlp_variants.iter().cloned());
        }
    }

    for &c in candidates {
        verify_egress_secrets_slice(tenant_id, &blocked, c)?;
    }
    Ok(())
}

/// Scans `candidate` on a non-host-bound sink (stdout, stderr, return value, inbound HTTP
/// response, artifacts, child process output) against `global_secrets` and all scoped secret
/// real `value` variants (never blocking opaque placeholders so guest code may log them).
#[inline]
pub fn verify_egress_secrets_non_host(
    tenant_id: &str,
    global_secrets: &[String],
    scoped_secrets: &[CompiledScopedSecret],
    candidate: &str,
) -> Result<(), SandboxViolation> {
    if candidate.is_empty() {
        return Ok(());
    }
    if !global_secrets.is_empty() {
        verify_egress_secrets_slice(tenant_id, global_secrets, candidate)?;
    }
    if scoped_secrets.is_empty() {
        return Ok(());
    }
    let total: usize = scoped_secrets
        .iter()
        .map(|s| s.value_dlp_variants.len())
        .sum();
    if total == 0 {
        return Ok(());
    }
    let mut all_vals = Vec::with_capacity(total);
    for s in scoped_secrets {
        all_vals.extend(s.value_dlp_variants.iter().cloned());
    }
    verify_egress_secrets_slice(tenant_id, &all_vals, candidate)
}

/// Substitutes `placeholder -> value` in `input` for every [`CompiledScopedSecret`] whose
/// host allowlist permits `(clean_host, port)`.
pub fn substitute_scoped_placeholders_for_host<'a>(
    scoped_secrets: &[CompiledScopedSecret],
    clean_host: &str,
    port: u16,
    input: &'a str,
) -> std::borrow::Cow<'a, str> {
    if scoped_secrets.is_empty() || input.is_empty() {
        return std::borrow::Cow::Borrowed(input);
    }
    let mut current: std::borrow::Cow<'a, str> = std::borrow::Cow::Borrowed(input);
    for s in scoped_secrets {
        let Some(ref placeholder) = s.placeholder else {
            continue;
        };
        if s.allows_host(clean_host, port) && current.contains(placeholder.as_str()) {
            current = std::borrow::Cow::Owned(current.replace(placeholder.as_str(), &s.value));
        }
    }
    current
}

/// Scrubs occurrences of every placeholder-backed scoped secret's real `value` back to its
/// `placeholder` in a string (e.g. response header values or final URL).
pub fn scrub_scoped_secret_values_in_str<'a>(
    scoped_secrets: &[CompiledScopedSecret],
    input: &'a str,
) -> std::borrow::Cow<'a, str> {
    if scoped_secrets.is_empty() || input.is_empty() {
        return std::borrow::Cow::Borrowed(input);
    }
    let mut current: std::borrow::Cow<'a, str> = std::borrow::Cow::Borrowed(input);
    for s in scoped_secrets {
        let Some(ref placeholder) = s.placeholder else {
            continue;
        };
        if current.contains(s.value.as_str()) {
            current = std::borrow::Cow::Owned(current.replace(s.value.as_str(), placeholder));
        }
    }
    current
}

/// Scrubs occurrences of every placeholder-backed scoped secret's real `value` bytes back to
/// its `placeholder` bytes in an arbitrary byte buffer (response body or WebSocket payload).
pub fn scrub_scoped_secret_values_in_bytes(
    scoped_secrets: &[CompiledScopedSecret],
    data: &mut Vec<u8>,
) {
    if scoped_secrets.is_empty() || data.is_empty() {
        return;
    }
    for s in scoped_secrets {
        let Some(ref placeholder) = s.placeholder else {
            continue;
        };
        let needle = s.value.as_bytes();
        let repl = placeholder.as_bytes();
        if needle.is_empty() || memchr::memmem::find(data, needle).is_none() {
            continue;
        }
        let mut out = Vec::with_capacity(data.len());
        let mut cursor = 0usize;
        while let Some(rel) = memchr::memmem::find(&data[cursor..], needle) {
            let idx = cursor + rel;
            out.extend_from_slice(&data[cursor..idx]);
            out.extend_from_slice(repl);
            cursor = idx + needle.len();
        }
        out.extend_from_slice(&data[cursor..]);
        *data = out;
    }
}
