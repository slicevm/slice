# Chapter 10: Slice Cloud from the CLI (`slice cloud`)

`slice cloud` connects your local Slice CLI to **Slice Cloud (`slicevm.com`)** so you can sign up, authenticate, bundle and deploy TypeScript functions, manage hosted MCP servers, mint scoped API keys for CI, and bridge stdio-only MCP clients to hosted servers -- all without leaving the terminal and with zero startup or dependency overhead for local `slice run` / `slice serve` workflows.

---

## 1. Authentication (`signup`, `login`, `logout`, `whoami`)

### Browser PKCE Flow (Default)
```bash
# Create a new account and authenticate
slice cloud signup

# Sign in to an existing account
slice cloud login
```
`slice cloud login` discovers endpoints from `/.well-known/oauth-authorization-server` (RFC 8414), starts a temporary loopback listener on `127.0.0.1:0` / `[::1]:0` (RFC 8252), and opens the browser with PKCE `S256` and a random `state` token verified in constant time.

### Headless / SSH Device Flow (`--device`)
When `SSH_CONNECTION`, `SSH_TTY`, or headless Linux (no `DISPLAY`/`WAYLAND_DISPLAY`) is detected -- or when you pass `--device` -- Slice automatically uses the RFC 8628 Device Authorization Grant:
```bash
slice cloud login --device
```
It prints the verification URL and short user code (`ABCD-1234`), polls with `slow_down` backoff, and never prints a pre-filled `verification_uri_complete` link.

### Managing Profiles & Credentials
- **Where credentials live**:
  - Linux / BSD: `$XDG_CONFIG_HOME/slice/credentials.json` (default `~/.config/slice/credentials.json`, file mode `0600`, directory mode `0700`)
  - macOS: `~/Library/Application Support/slice/credentials.json` (or `$XDG_CONFIG_HOME/slice/credentials.json` if set, file mode `0600`, directory mode `0700`)
  - Windows: `%APPDATA%\slice\credentials.json`
  - Override directory with `SLICE_CONFIG_DIR=/path/to/dir`
- **Named profiles**: pass `--profile <name>` or set `SLICE_PROFILE=<name>`.
- **Inspect active session**:
  ```bash
  slice cloud whoami
  slice cloud whoami --json
  ```
- **Remove credentials & revoke remote session**:
  ```bash
  slice cloud logout          # active profile
  slice cloud logout --all    # all local profiles
  ```

---

## 2. Declarative `slice.toml` `[cloud.*]` Reference

Scaffold a starter Slice Cloud project (one function, one MCP server with one tool, and a unit test) with:
```bash
slice init my-cloud-app --template=cloud
```
The generated `[cloud.functions.sales_chart]` table intentionally omits `memory_kb` and `fuel` so new functions inherit your Slice Cloud plan's defaults until you override them.

`slice.toml` supports `[cloud]`, `[cloud.functions.*]`, `[cloud.mcp.*]`, and `[cloud.mcp.*.tools.*]`. Local runtime commands (`slice run`, `slice serve`, `slice test`, `slice pack`) safely ignore all `[cloud.*]` sections.

```toml
[cloud]
account = "acc_your_account_id"   # Optional guard checked before any write (exit 3 on mismatch)

[cloud.functions.sales_chart]
entry = "./src/sales_chart.ts"
description = "Summarize quarterly sales totals by region"
memory_kb = 16384                 # Optional: 256..1_048_576 KB (default 16384)
fuel = 25_000_000                 # Optional: 1_000..10_000_000_000 (default 25_000_000)
timeout_ms = 5000                 # Optional: 50..300_000 ms (default 5000)
max_in_flight = 2                 # Optional: 1..1024 (default 2)
allow_net = ["api.example.com"]
log_inputs = false
smoke_input = '{"region":"emea","amounts":[120,240,180]}'

[cloud.mcp.reports]
description = "Hosted MCP server exposing sales reporting functions"
code_mode = true
run_code = false                  # Optional: allow sandboxed code-mode execution
daily_run_cap = 10000             # Optional: 1..10_000_000
log_inputs = false

[cloud.mcp.reports.tools.sales_chart]
function = "sales_chart"
version = 1                       # Optional: pin a specific function version (>= 1)
description = "Return total and average sales for a region"
read_only = true
destructive = false
rate_per_min = 60                 # Optional: 1..100_000
```

Quoted table segments such as `[cloud.mcp."Support desk"]` are supported. Function and tool slugs must match `^[a-z][a-z0-9_-]{0,62}$`, and MCP server names must match `^[A-Za-z0-9][A-Za-z0-9 ._-]{0,63}$`. Unknown keys, duplicate sections, and out-of-range values fail closed with exit code `7` and `file:line` diagnostics.

> **Omitted settings semantics:** Any optional setting omitted from `[cloud.functions.*]` or `[cloud.mcp.*]` is omitted from the deploy payload so Slice Cloud applies your plan's default on create and **preserves the currently deployed value** on update (avoiding overwriting settings changed outside `slice.toml` or triggering plan clamping warnings). To explicitly disable a boolean setting such as `code_mode` or `log_inputs` on an already-deployed resource, set it to `false` (for example `code_mode = false`) rather than removing the line.

---

## 3. Cloud Function Contract, Schema Inference & Local Testing

Every Slice Cloud function exports a single top-level `export default` function:
```typescript
export interface SalesInput {
    /** Target sales region code. */
    region: string;
    /** Line-item sales amounts in USD. */
    amounts: number[];
}

export default function salesChart(input: SalesInput) {
    const total = input.amounts.reduce((a, b) => a + b, 0);
    return { region: input.region, total };
}
```

Inspect the inferred JSON Schema or invoke the function locally in a fresh pure-compute isolate before deploying:
```bash
slice cloud fn schema sales_chart
slice cloud fn invoke sales_chart --local --input '{"region":"emea","amounts":[120,240]}'
```

### Local MCP Parity (`slice mcp --functions`)
Run your `[cloud.functions.*]` or `[cloud.mcp.<name>.tools.*]` locally over stdio MCP with the exact same tool names, annotations (`readOnlyHint`, `destructiveHint`), and inferred JSON Schema validation they receive in Slice Cloud:
```bash
# Expose all [cloud.functions.*] alongside built-in Slice MCP tools
slice mcp --functions

# Expose only the tools configured on a specific [cloud.mcp.<name>] server, with watch reload
slice mcp --functions --server reports --functions-only --watch

# Run a self-contained CI smoke test
slice mcp --smoke-test --functions
```

---

## 4. Deploying (`slice cloud deploy`) & Plan/Apply

```bash
# Preview changes without uploading or mutating anything
slice cloud deploy --dry-run

# Deploy a single function
slice cloud deploy sales_chart

# Full declarative plan/apply across functions and MCP servers
slice cloud deploy
slice cloud deploy --prune --yes
```

1. **Bundle**: Oxc bundles each function and its local/`node_modules` imports into a self-contained JS module ending with a single `export default __slice_entry;`.
2. **Verify locally**: Compiles locally to catch syntax errors, infers each function's JSON Schema (sent in the `schema` field of the plan/apply spec), and runs `smoke_input` if configured. **Compiled bytecode is never uploaded** -- only the bundled JS source and its SHA-256 digest are sent.
3. **Plan & Apply**: When `[cloud.mcp.*]` is declared (or `--prune` is passed), `POST /v1/manage/plan` computes a server-side diff and `POST /v1/manage/apply` runs the changes in order (functions, then servers, then deletions) with `planHash` concurrency protection (`409 plan_stale` -> exit `4`). Apply is not atomic: if a step fails, the response includes the `applied` list of changes already made, which the CLI prints before exiting non-zero; re-running `slice cloud deploy` converges the remaining changes. Destructive changes require TTY confirmation or `--yes`.

### Managing Functions & Hosted MCP Servers
```bash
# Functions
slice cloud fn list
slice cloud fn show sales_chart
slice cloud fn versions sales_chart                     # prints v<N> <digest-or-(source)> (active)
slice cloud fn rollback sales_chart [2] --yes           # omits version -> previous active version (fails closed with exit 7 if none active)
slice cloud fn invoke sales_chart --input '{"region":"emea","amounts":[10,20]}'   # supports --input-file, --version, --local
slice cloud fn runs sales_chart --limit 10              # prints timestamp, status, duration (+ vm ms), via, and error

# Hosted MCP servers
slice cloud mcp list
slice cloud mcp show reports
slice cloud mcp create reports --description "Sales tools" --code-mode
slice cloud mcp update reports --code-mode off --add-tool sales_chart:chart
slice cloud mcp delete reports --yes

# Stdio-to-Streamable-HTTP bridge (resolves server names via GET /v1/manage/mcp/servers/<name> to /mcp/<id>, or /mcp for default)
slice cloud mcp proxy reports
```

Example stdio MCP client config using `slice cloud mcp proxy`:
```json
{
  "mcpServers": {
    "reports": {
      "command": "slice",
      "args": ["cloud", "mcp", "proxy", "reports"]
    }
  }
}
```

---

## 5. Scoped API Keys & CI Usage (`slice cloud keys`)

```bash
slice cloud keys list
slice cloud keys create github-ci --deploy --expires-days 90
slice cloud keys create worker-invoke --invoke sales_chart
slice cloud keys create claude-mcp --mcp reports
slice cloud keys revoke github-ci --yes
```

- `keys list` displays each key's `id`, `name`, `kind`, prefix (`slice_live_...`), `scopes`, and `expires` timestamp.
- `keys create` prints the secret **once to stdout** and writes the warning to stderr.
- Wildcard `*` scope is refused unless `--allow-full-access` is explicitly passed. Interactive CLI OAuth login sessions are always rejected (`full_access_requires_api_key`, exit `3`) when requesting `*` or `--allow-full-access` -- minting a full-access key requires an existing full-access `SLICE_API_KEY` or the Slice Cloud web console.
- In CI pipelines, set `SLICE_API_KEY` (bypasses the local credential store):
  ```bash
  SLICE_API_KEY="$SLICE_DEPLOY_KEY" slice cloud deploy --yes
  ```

---

## 6. Exit Codes & Environment Variables

| Exit Code | Meaning |
| :---: | :--- |
| `0` | Success |
| `1` | Unexpected error, remote function run failed, or CLI upgrade required (`HTTP 426`) |
| `2` | Usage error, unknown flag, or missing `--yes` / `--force` confirmation in non-interactive mode |
| `3` | Authentication error (not logged in, expired token, missing scope, or `[cloud] account` mismatch) |
| `4` | Conflict (`409 version_conflict` or `409 plan_stale`) |
| `5` | Network error or service unavailable after retries |
| `6` | Plan limit or quota exceeded (e.g. `HTTP 413` bundle size cap) |
| `7` | Local validation error (invalid manifest, bundler error, schema error, or failed `smoke_input`) |

| Environment Variable | Purpose |
| :--- | :--- |
| `SLICE_API_KEY` | Scoped API key for CI/automation (bypasses `credentials.json`). |
| `SLICE_API_URL` | Control-plane base URL (default: `https://api.slicevm.com`). Must be `https://` except `127.0.0.1` / `[::1]` / `localhost`. |
| `SLICE_CONFIG_DIR` | Override credentials/config directory. |
| `SLICE_PROFILE` | Default credential profile name (overridden by `--profile`). |
| `SLICE_TRACE=cloud` | Log redacted HTTP method, URL, status, timing, and `X-Slice-Request-Id` to stderr. |
| `HTTPS_PROXY` / `NO_PROXY` | Outbound HTTPS CONNECT proxy configuration. |
| `SSL_CERT_FILE` | Additional PEM CA certificate bundle for corporate TLS inspection proxies. |
| `NO_COLOR` | Disable ANSI colors on stderr. |

---

## 7. Troubleshooting

- **Corporate TLS proxy**: Export `SSL_CERT_FILE=/path/to/corporate-ca.pem` and `HTTPS_PROXY=http://proxy.corp:8080`.
- **`HTTP 426 Upgrade Required` (exit 1)**: Your local `slice` binary is older than the minimum control-plane API version. Update via `curl -fsSL https://raw.githubusercontent.com/slicevm/slice/main/scripts/install.sh | sh` (or `install.ps1` on Windows).
- **Debugging requests safely**: Run with `SLICE_TRACE=cloud` to inspect request IDs and latency without leaking `Authorization` tokens or API keys.
