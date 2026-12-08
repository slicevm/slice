# Security Policy

Slice (`Nexus-JS`) is designed from the ground up as a **100% pure-Rust, Zero-Trust multi-tenant JavaScript/TypeScript runtime** for untrusted edge workloads and AI Agent "Code Mode" sandboxes. We treat any bypass of our isolation or capability boundaries as a critical security issue.

---

## Supported Versions

Security updates are applied to the latest release series on `main`:

| Version | Supported |
| :--- | :--- |
| `0.16.x` (Current) | Yes |
| `< 0.16.0` | No (Upgrade to `>= 0.16.0`) |

---

## What Qualifies as a Security Vulnerability

We specifically welcome reports affecting any of Slice's **5 Isolation & Defense Rings**:

1. **Ring 1 - Object-Capability (OCap) Boundary Bypass (`slice-sandbox`)**:
   - Reading or writing host paths outside `allow_read` / `allow_write` (e.g., via symlink traversal, path normalization edge cases, or file descriptor confusion).
   - Initiating outbound HTTP/WebSocket/TCP/TLS/UDP connections to hosts or ports not listed in `allow_net`.
   - Reading `process.env` keys not listed in `allow_env` or spawning subprocesses without `allow_exec`.
   - Child isolates (`Slice.evalSandbox(code, childCaps)` or `new Worker(..., { sliceCapabilities })`) escalating privileges beyond their parent isolate's capabilities.
2. **Ring 2 - Dynamic SES (Hardened JavaScript) Escape (`slice-engine`)**:
   - Mutating frozen primordials across any execution tier (29 prototypes, constructors, and singleton namespaces including `Object.prototype`, `Array.prototype`, `Function.prototype`, `Promise.prototype`, `Map.prototype`, `Set.prototype`, `Date.prototype`, `Uint8Array.prototype`, `Reflect`, `JSON`, `Math`, and their constructors).
   - Accessing raw unattenuated `__slice_*` host bridge functions directly from user/tenant code after prelude bootstrap.
3. **Ring 3 - Deterministic CPU Fuel & Byte-Level Heap Cage Escape**:
   - Bypassing `max_cpu_fuel` via un-metered loops, native intrinsics, or regex/compression amplification (zip bombs, KDF memory exhaustion).
   - Allocating unbounded host memory outside the isolate's `max_memory_bytes` / `BOA_KV_MEM_BUDGET` ceiling.
4. **Ring 4 - Resolved-IP SSRF Shield & Egress DLP Bypass**:
   - Reaching link-local or cloud metadata endpoints (`169.254.169.254`, `169.254.170.2`, `169.254.170.23`, `168.63.129.16`, `100.100.100.200`, `fd00:ec2::254`, `fd00:ec2::23`), loopback, CGNAT, or RFC-1918/ULA private networks via any DNS hostname (whether under wildcard `allow_net = ["*"]` or an explicit hostname grant without `allow_private_networks = true`), including via DNS rebinding, HTTP redirects, IPv4-mapped IPv6, octal/leading-zero/hex/decimal IP literals, percent-encoded authority delimiters, or URL authority confusion.
   - Exfiltrating registered secrets (`--audit-egress` / `SliceIsolate::add_egress_audit_secret`) through `stdout`, HTTP responses, WebSockets, subprocess stdio, or raw sockets in raw, hex, URL/percent-encoded, or Base64/Base64URL (padded, unpadded, or byte-shifted) form.
5. **Ring 5 - Cryptographic & Memory Safety Defects**:
   - Weak entropy in CSPRNG/UUID generation, timing side-channels in authentication tags, or memory safety issues in any `unsafe` hardware SIMD/MPK block.

---

## Slice Cloud CLI (`slice cloud`) Security

- **Local Credential Store**: OAuth tokens are written atomically to `$XDG_CONFIG_HOME/slice/credentials.json` (default `~/.config/slice/credentials.json` on Linux/BSD, `~/Library/Application Support/slice/credentials.json` on macOS when `XDG_CONFIG_HOME` is unset, or `%APPDATA%\slice\credentials.json` on Windows; overridable via `SLICE_CONFIG_DIR`). On Unix, credentials are stored with mode `0600` in a `0700` directory and `slice cloud` fails closed if the file is readable by group or other (`mode & 0o077 != 0`). Tokens and `SLICE_API_KEY` values are redacted from all error messages and `SLICE_TRACE=cloud` logs.
- **Never-Upload-Bytecode Rule**: `slice cloud deploy` compiles bundles locally only to verify syntax and run optional `smoke_input` checks. Compiled bytecode (`SLICEBC` / `SLICESNP`) is **never** uploaded to Slice Cloud -- only bundled JavaScript/TypeScript source text and its SHA-256 digest are transmitted.
- **Leaked Tokens or API Keys**: If a `slice_live_...` API key or OAuth refresh token is exposed, immediately revoke it via `slice cloud keys revoke <name-or-id> --yes`, `slice cloud logout --all`, or the Slice Cloud console, and report any suspected compromise privately via GitHub Private Vulnerability Reporting below.

---

## Reporting a Vulnerability

**Please do NOT open a public GitHub issue for security vulnerabilities.**

Instead, please report suspected vulnerabilities privately via **GitHub Private Vulnerability Reporting** on the repository's **Security -> Advisories -> Report a vulnerability** tab:

- **URL**: `https://github.com/slicevm/slice/security/advisories/new`

### What to Include in Your Report
- A minimal JavaScript/TypeScript reproduction script and the CLI flags or `slice.toml` configuration used to run it.
- Which capability boundary or isolation ring was bypassed.
- Expected behavior vs. observed behavior.

We aim to acknowledge reports within **48 hours** and provide a remediation timeline or patch within **7 days** for confirmed vulnerabilities.
