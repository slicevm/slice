use crate::commands::artifacts::{
    ArtifactMetadata, detect_artifact_mime, detect_raster_image_magic, is_inline_text_mime,
    path_to_file_uri, write_single_artifact_safely,
};
use crate::config::ResolvedExecutionConfig;
use anyhow::Result;
use rustc_hash::FxHashSet;
use slice_engine::{
    ExtCallCtx, ExtError, ExtMethod, ExtResult, ExtValue, ExtensionRegistry, SliceExtension,
    SliceIsolate,
};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Maximum allowed MCP JSON-RPC 2.0 request line length (`4 MB`) (`CLI-SEC-04`).
pub(crate) const MAX_MCP_LINE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum byte size for inline MCP `image` content blocks (`1 MiB`).
const MCP_INLINE_IMAGE_MAX_BYTES: usize = 1024 * 1024;
/// Maximum byte size for inline UTF-8 MCP `resource` content blocks (`256 KiB`).
const MCP_INLINE_TEXT_MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum McpLineRead {
    Eof,
    Line,
    TooLong,
}

/// Reads a single `\n`-delimited JSON-RPC line from `reader` into `out` while bounding
/// in-memory growth strictly at `max_bytes` and draining any oversized remainder without OOM.
pub(crate) fn read_bounded_mcp_line<R: BufRead + ?Sized>(
    reader: &mut R,
    out: &mut Vec<u8>,
    max_bytes: usize,
) -> std::io::Result<McpLineRead> {
    out.clear();
    let mut over_limit = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if out.is_empty() && !over_limit {
                return Ok(McpLineRead::Eof);
            }
            return Ok(if over_limit {
                McpLineRead::TooLong
            } else {
                McpLineRead::Line
            });
        }
        if let Some(nl_pos) = memchr::memchr(b'\n', available) {
            if !over_limit {
                if out.len().saturating_add(nl_pos) > max_bytes {
                    over_limit = true;
                    out.clear();
                } else {
                    out.extend_from_slice(&available[..nl_pos]);
                }
            }
            reader.consume(nl_pos + 1);
            return Ok(if over_limit {
                McpLineRead::TooLong
            } else {
                McpLineRead::Line
            });
        }
        let chunk_len = available.len();
        if !over_limit {
            if out.len().saturating_add(chunk_len) > max_bytes {
                over_limit = true;
                out.clear();
            } else {
                out.extend_from_slice(available);
            }
        }
        reader.consume(chunk_len);
    }
}

fn push_string_or_array_arg(args: &serde_json::Value, key: &str, out: &mut Vec<String>) {
    if let Some(val) = args.get(key) {
        if let Some(s) = val.as_str() {
            for item in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                out.push(item.to_string());
            }
        } else if let Some(arr) = val.as_array() {
            for elem in arr {
                if let Some(s) = elem.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                }
            }
        }
    }
}

const MAX_PENDING_INBOUND_MCP_MESSAGES: usize = 256;

/// Shared bidirectional stdio transport for `slice mcp`, allowing `Slice.hostCall(name, payload)`
/// inside `slice_eval_ts` to emit JSON-RPC 2.0 `slice/hostCall` requests and await matching
/// responses while queuing any unrelated inbound MCP messages (#344).
pub(crate) struct McpStdioTransport {
    reader: Box<dyn BufRead + Send>,
    writer: Box<dyn Write + Send>,
    pending_inbound: VecDeque<String>,
    next_call_id: u64,
}

impl McpStdioTransport {
    pub(crate) fn new(reader: Box<dyn BufRead + Send>, writer: Box<dyn Write + Send>) -> Self {
        Self {
            reader,
            writer,
            pending_inbound: VecDeque::new(),
            next_call_id: 0,
        }
    }

    pub(crate) fn read_next_inbound_line(
        &mut self,
        raw_line: &mut Vec<u8>,
    ) -> std::io::Result<McpLineRead> {
        if let Some(queued) = self.pending_inbound.pop_front() {
            raw_line.clear();
            raw_line.extend_from_slice(queued.as_bytes());
            return Ok(McpLineRead::Line);
        }
        read_bounded_mcp_line(&mut *self.reader, raw_line, MAX_MCP_LINE_BYTES)
    }

    pub(crate) fn write_line(&mut self, line: &str) -> std::io::Result<()> {
        writeln!(self.writer, "{}", line)?;
        self.writer.flush()
    }

    fn invoke_host_call(&mut self, name: &str, payload: serde_json::Value) -> ExtResult {
        self.next_call_id = self.next_call_id.saturating_add(1);
        let call_id = format!("hc_{}", self.next_call_id);
        let req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": call_id,
            "method": "slice/hostCall",
            "params": {
                "name": name,
                "payload": payload,
            }
        });
        if let Err(e) = self.write_line(&req.to_string()) {
            return Err(ExtError::Message(format!("hostCall write failed: {}", e)));
        }

        let mut buf = Vec::with_capacity(4096);
        loop {
            match read_bounded_mcp_line(&mut *self.reader, &mut buf, MAX_MCP_LINE_BYTES) {
                Ok(McpLineRead::Eof) => {
                    return Err(ExtError::Message(
                        "hostCall bridge closed (EOF on stdin)".to_string(),
                    ));
                }
                Ok(McpLineRead::TooLong) => {
                    return Err(ExtError::Message(
                        "hostCall response exceeded 4 MB MCP line limit".to_string(),
                    ));
                }
                Ok(McpLineRead::Line) => {
                    let Ok(line_str) = std::str::from_utf8(&buf) else {
                        continue;
                    };
                    let trimmed = line_str.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed) {
                        if parsed.get("method").is_none() {
                            if parsed.get("id").and_then(|v| v.as_str()) == Some(call_id.as_str()) {
                                if let Some(err_obj) = parsed.get("error") {
                                    let msg = err_obj
                                        .get("message")
                                        .and_then(|m| m.as_str())
                                        .map(str::to_string)
                                        .unwrap_or_else(|| err_obj.to_string());
                                    return Err(ExtError::Message(msg));
                                }
                                let result = parsed
                                    .get("result")
                                    .cloned()
                                    .unwrap_or(serde_json::Value::Null);
                                return Ok(ExtValue::Json(result));
                            }
                            // Ignore orphaned JSON-RPC responses for unknown/stale IDs so they are
                            // not re-dispatched as invalid requests by the outer MCP loop.
                            continue;
                        }
                        if self.pending_inbound.len() < MAX_PENDING_INBOUND_MCP_MESSAGES {
                            self.pending_inbound.push_back(trimmed.to_string());
                        }
                    }
                }
                Err(e) => {
                    return Err(ExtError::Message(format!("hostCall read failed: {}", e)));
                }
            }
        }
    }
}

const HOST_RPC_METHODS: &[ExtMethod] = &[ExtMethod::sync("invoke")
    .with_max_arg_bytes(1024 * 1024)
    .with_max_result_bytes(2 * 1024 * 1024)];

struct StdioHostRpcExtension {
    transport: Arc<Mutex<McpStdioTransport>>,
    allowed_names: FxHashSet<String>,
}

impl SliceExtension for StdioHostRpcExtension {
    fn name(&self) -> &'static str {
        "__host_rpc"
    }

    fn methods(&self) -> &'static [ExtMethod] {
        HOST_RPC_METHODS
    }

    fn call(&self, ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtResult {
        if ctx.is_cancelled() {
            return Err(ExtError::Cancelled);
        }
        if method != "invoke" {
            return Err(ExtError::Denied(format!("__host_rpc.{}", method)));
        }
        let ExtValue::Json(obj) = arg else {
            return Err(ExtError::InvalidArgument(
                "hostCall expects JSON { name, payload }".to_string(),
            ));
        };
        let Some(name) = obj.get("name").and_then(|v| v.as_str()) else {
            return Err(ExtError::InvalidArgument(
                "hostCall requires a non-empty string name".to_string(),
            ));
        };
        if !self.allowed_names.contains(name) {
            return Err(ExtError::Denied(format!("hostCall:{}", name)));
        }
        let payload = obj
            .get("payload")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let mut guard = self
            .transport
            .lock()
            .map_err(|_| ExtError::Message("hostCall transport lock poisoned".to_string()))?;
        guard.invoke_host_call(name, payload)
    }
}

fn parse_mcp_sandbox_eval_options(args: &serde_json::Value) -> slice_engine::SandboxEvalOptions {
    let mut opts = slice_engine::SandboxEvalOptions {
        tenant_id: args
            .get("tenantId")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        fuel: args.get("fuel").and_then(|v| v.as_u64()),
        memory_bytes: ["memory", "memoryBytes", "maxMemoryBytes"]
            .iter()
            .find_map(|k| args.get(*k).and_then(|v| v.as_u64()))
            .or_else(|| {
                args.get("memoryKb")
                    .and_then(|v| v.as_u64())
                    .map(|kb| kb.saturating_mul(1024))
            })
            .map(|m| usize::try_from(m).unwrap_or(usize::MAX)),
        deterministic_seed: args.get("deterministicSeed").and_then(|v| v.as_u64()),
        checkpoints: ["checkpoints", "allowCheckpoints"]
            .iter()
            .find_map(|k| args.get(*k).and_then(|v| v.as_bool())),
        max_checkpoints: args
            .get("maxCheckpoints")
            .and_then(|v| v.as_u64())
            .map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
        timeout_ms: ["timeoutMs", "wallClockMs", "maxWallClockMs"]
            .iter()
            .find_map(|k| args.get(*k).and_then(|v| v.as_u64())),
        artifacts: args
            .get("artifacts")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        ..Default::default()
    };
    for (keys, target) in [
        (
            &["allowRead", "readPrefixes", "fsRead"][..],
            &mut opts.allow_read,
        ),
        (
            &["allowWrite", "writePrefixes", "fsWrite"][..],
            &mut opts.allow_write,
        ),
        (
            &["virtualMounts", "virtualMount"][..],
            &mut opts.virtual_mounts,
        ),
        (&["allowNet", "netHosts"][..], &mut opts.allow_net),
        (&["allowExec", "execBinaries"][..], &mut opts.allow_exec),
        (
            &["allowExt", "allowExtensions", "extensions"][..],
            &mut opts.allow_ext,
        ),
        (&["allowEnv", "envKeys"][..], &mut opts.allow_env),
        (
            &["auditSecret", "auditSecrets"][..],
            &mut opts.audit_secrets,
        ),
    ] {
        for key in keys {
            push_string_or_array_arg(args, key, target);
        }
    }
    for key in ["allowPrivateNetworks", "allow_private_networks"] {
        if let Some(b) = args.get(key).and_then(|v| v.as_bool()) {
            opts.allow_private_networks = Some(b);
            break;
        }
    }
    opts
}

pub(crate) fn cmd_mcp(args: &[String]) -> Result<()> {
    let mut smoke_test = false;
    let mut functions_mode = false;
    let mut functions_only = false;
    let mut watch_mode = false;
    let mut server_name: Option<String> = None;
    let mut manifest_path: Option<std::path::PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--" {
            break;
        }
        if crate::config::skip_runtime_flag_with_separate_value(args, &mut i)? {
            continue;
        }
        let arg = &args[i];
        if arg == "--smoke-test" {
            smoke_test = true;
        } else if arg == "--functions" {
            functions_mode = true;
        } else if arg == "--functions-only" {
            functions_only = true;
            functions_mode = true;
        } else if arg == "--watch" {
            watch_mode = true;
        } else if let Some(s) = arg.strip_prefix("--server=") {
            server_name = Some(s.to_string());
        } else if arg == "--server" && i + 1 < args.len() {
            server_name = Some(args[i + 1].clone());
            i += 1;
        } else if let Some(m) = arg.strip_prefix("--manifest=") {
            manifest_path = Some(std::path::PathBuf::from(m));
        } else if arg == "--manifest" && i + 1 < args.len() {
            manifest_path = Some(std::path::PathBuf::from(&args[i + 1]));
            i += 1;
        } else if arg.starts_with('-') && !crate::config::is_known_slice_runtime_flag(arg) {
            anyhow::bail!("Unknown option for 'slice mcp': {}", arg);
        } else if !arg.starts_with('-') {
            anyhow::bail!("Unexpected positional argument {:?} for 'slice mcp'", arg);
        }
        i += 1;
    }
    let exec_cfg = ResolvedExecutionConfig::from_cli_args(args)?;

    #[cfg(not(feature = "cloud"))]
    if functions_mode {
        anyhow::bail!(
            "'slice mcp --functions' requires the 'cloud' feature (rebuild without --no-default-features)"
        );
    }
    #[cfg(not(feature = "cloud"))]
    let _ = (functions_only, watch_mode, &server_name, &manifest_path);

    SliceIsolate::prewarm_boa_pool(2);
    let mut isolate = SliceIsolate::spawn(
        "mcp-agent-host",
        100,
        exec_cfg.caps,
        exec_cfg.fuel_limit,
        exec_cfg.mem_limit,
    );
    isolate.set_deterministic_seed(exec_cfg.deterministic_seed);
    for sec in &exec_cfg.audit_secrets {
        isolate.add_egress_audit_secret(sec.clone());
    }
    for sec in &exec_cfg.scoped_secrets {
        isolate.add_scoped_secret(sec.clone());
    }

    let artifacts_dir = exec_cfg.artifacts_dir;

    #[cfg(feature = "cloud")]
    if smoke_test && functions_mode {
        return run_mcp_functions_smoke_test(
            &mut isolate,
            artifacts_dir.as_deref(),
            manifest_path.as_deref(),
            server_name.as_deref(),
            functions_only,
            watch_mode,
        );
    }

    #[cfg(feature = "cloud")]
    let mut fn_registry = if functions_mode {
        let mpath = manifest_path.unwrap_or_else(|| std::path::PathBuf::from("slice.toml"));
        Some(super::mcp_functions::LocalMcpFunctionsRegistry::load(
            &mpath,
            server_name.as_deref(),
            functions_only,
            watch_mode,
        )?)
    } else {
        None
    };
    if smoke_test {
        let requests = [
            concat!(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","clientInfo":{"name":"slice-smoke","version":""#,
                env!("CARGO_PKG_VERSION"),
                r#""}}}"#
            ),
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"slice_eval_ts","arguments":{"code":"const x: number = 21 * 2; console.log('mcp-eval=' + x); x","fuel":500000}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"slice_kv_set","arguments":{"key":"agent_state","value":"ready"}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"slice_kv_get","arguments":{"key":"agent_state"}}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"slice_checkpoint","arguments":{"action":"checkpoint"}}}"#,
        ];
        println!("=========================================================================");
        println!("  SLICE (NEXUS-JS) MODEL CONTEXT PROTOCOL (MCP) JSON-RPC 2.0 SMOKE TEST");
        println!("=========================================================================");
        let mut saw_eval_42 = false;
        let mut saw_kv_ready = false;
        for (idx, req) in requests.iter().enumerate() {
            let Some(resp) = handle_mcp_jsonrpc_line_with_artifacts_dir(
                req,
                &mut isolate,
                artifacts_dir.as_deref(),
            ) else {
                anyhow::bail!("MCP smoke test request #{} produced no response", idx + 1);
            };
            println!("  -> {}", resp);
            let parsed: serde_json::Value = serde_json::from_str(&resp).map_err(|e| {
                anyhow::anyhow!(
                    "MCP smoke test request #{} returned invalid JSON: {}",
                    idx + 1,
                    e
                )
            })?;
            if let Some(err_obj) = parsed.get("error") {
                anyhow::bail!(
                    "MCP smoke test request #{} returned JSON-RPC error: {}",
                    idx + 1,
                    err_obj
                );
            }
            if parsed.pointer("/result/isError") == Some(&serde_json::Value::Bool(true)) {
                anyhow::bail!(
                    "MCP smoke test request #{} returned tool error: {}",
                    idx + 1,
                    resp
                );
            }
            if resp.contains("mcp-eval=42") {
                saw_eval_42 = true;
            }
            if idx == 4 && resp.contains("ready") {
                saw_kv_ready = true;
            }
        }
        println!("=========================================================================");
        if !saw_eval_42 || !saw_kv_ready {
            anyhow::bail!(
                "MCP smoke test output verification failed (eval_42={}, kv_ready={})",
                saw_eval_42,
                saw_kv_ready
            );
        }
        return Ok(());
    }

    let transport = Arc::new(Mutex::new(McpStdioTransport::new(
        Box::new(BufReader::new(std::io::stdin())),
        Box::new(std::io::stdout()),
    )));
    run_mcp_stdio_session(
        transport,
        &mut isolate,
        artifacts_dir.as_deref(),
        #[cfg(feature = "cloud")]
        fn_registry.as_mut(),
    )
}

pub(crate) fn run_mcp_stdio_session(
    transport: Arc<Mutex<McpStdioTransport>>,
    isolate: &mut SliceIsolate,
    artifacts_dir: Option<&Path>,
    #[cfg(feature = "cloud")] mut fn_registry: Option<
        &mut super::mcp_functions::LocalMcpFunctionsRegistry,
    >,
) -> Result<()> {
    let mut raw_line = Vec::with_capacity(4096);
    loop {
        let read_res = {
            let mut guard = transport
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP stdio transport lock poisoned"))?;
            guard.read_next_inbound_line(&mut raw_line)?
        };
        match read_res {
            McpLineRead::Eof => break,
            McpLineRead::TooLong => {
                let err_resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32600, "message": "Invalid Request: MCP JSON-RPC line exceeds 4 MB limit" }
                });
                let mut guard = transport
                    .lock()
                    .map_err(|_| anyhow::anyhow!("MCP stdio transport lock poisoned"))?;
                guard.write_line(&err_resp.to_string())?;
            }
            McpLineRead::Line => {
                let line_str = match std::str::from_utf8(&raw_line) {
                    Ok(s) => s.trim(),
                    Err(e) => {
                        let err_resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": null,
                            "error": { "code": -32700, "message": format!("Parse error: invalid UTF-8 ({})", e) }
                        });
                        let mut guard = transport
                            .lock()
                            .map_err(|_| anyhow::anyhow!("MCP stdio transport lock poisoned"))?;
                        guard.write_line(&err_resp.to_string())?;
                        continue;
                    }
                };
                #[cfg(feature = "cloud")]
                if let Some(reg) = fn_registry.as_deref_mut()
                    && reg.watch
                    && reg.reload_if_changed().unwrap_or(false)
                {
                    let mut guard = transport
                        .lock()
                        .map_err(|_| anyhow::anyhow!("MCP stdio transport lock poisoned"))?;
                    guard.write_line(
                        r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#,
                    )?;
                }
                if !line_str.is_empty() {
                    #[cfg(feature = "cloud")]
                    let resp_opt = handle_mcp_jsonrpc_line_impl(
                        line_str,
                        isolate,
                        artifacts_dir,
                        Some(&transport),
                        fn_registry.as_deref(),
                    );
                    #[cfg(not(feature = "cloud"))]
                    let resp_opt = handle_mcp_jsonrpc_line_impl(
                        line_str,
                        isolate,
                        artifacts_dir,
                        Some(&transport),
                    );
                    if let Some(resp_json) = resp_opt {
                        let mut guard = transport
                            .lock()
                            .map_err(|_| anyhow::anyhow!("MCP stdio transport lock poisoned"))?;
                        guard.write_line(&resp_json)?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn format_mcp_grant_list(items: &[String]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}

fn build_mcp_instructions(isolate: &SliceIsolate) -> String {
    let caps = &isolate.compartment.capabilities;
    let mut net_hosts: Vec<String> = caps.allowed_net_hosts.iter().cloned().collect();
    net_hosts.sort();
    let mut env_keys: Vec<String> = caps.allowed_env_keys.keys().cloned().collect();
    env_keys.sort();
    let mut read_paths = caps.allowed_read_prefixes.clone();
    read_paths.sort();
    let mut write_paths = caps.allowed_write_prefixes.clone();
    write_paths.sort();
    let mut vmounts = caps.virtual_mounts.clone();
    vmounts.sort();

    let timeout_desc = match isolate.max_wall_clock_ms {
        Some(ms) => format!("{ms}ms"),
        None => "unbounded".to_string(),
    };

    format!(
        "Slice is a deny-by-default TypeScript/JavaScript sandbox.\n\
         - Execution: pass TypeScript or JavaScript in `slice_eval_ts`. Top-level `await` and final-expression return values are supported; stdout from `console.log` is returned alongside the result.\n\
         - Modules: Node built-ins (`node:fs`, `node:path`, `node:crypto`, `node:buffer`, `node:url`, `node:os`, `node:util`, `node:events`, `node:stream`, `node:http`, `node:zlib`, `node:net`, `node:dgram`, `node:tls`, `node:dns`, `node:timers`, `node:async_hooks`, `node:worker_threads`, `node:module`, `node:process`, `node:assert`, `node:querystring`, `node:string_decoder`, `node:test`, `node:perf_hooks`, `node:child_process`) and Web APIs (`fetch`, `Request`, `Response`, `Headers`, `URL`, `WebSocket`, `crypto.subtle`, `TextEncoder`, `ReadableStream`) are built in. Third-party npm packages are not preinstalled.\n\
         - Persistence & rollback: `Slice.kv` (also via `slice_kv_get`/`slice_kv_set`) and `slice_checkpoint` persist across calls in this session. Pass `artifacts: true` on `slice_eval_ts` to mount an empty in-memory `/artifacts` directory whose files are returned as MCP content blocks.\n\
         - Active session ceilings: fuel={}, memory={} bytes, timeout={}.\n\
         - Active session grants (per-call options can only narrow, never expand): read=[{}], write=[{}], virtualMounts=[{}], net=[{}], env=[{}], exec=[{}], ext=[{}], checkpoints={}.\n\
         - Read `slice://types/slice.d.ts` for exact TypeScript globals and `slice://docs/sandbox` for runtime examples.",
        isolate.compartment.fuel_limit,
        isolate.compartment.memory_limit_bytes,
        timeout_desc,
        format_mcp_grant_list(&read_paths),
        format_mcp_grant_list(&write_paths),
        format_mcp_grant_list(&vmounts),
        format_mcp_grant_list(&net_hosts),
        format_mcp_grant_list(&env_keys),
        format_mcp_grant_list(&caps.allowed_exec_binaries),
        format_mcp_grant_list(&caps.allowed_extensions),
        caps.allow_checkpoints,
    )
}

fn build_mcp_sandbox_docs(isolate: &SliceIsolate) -> String {
    format!(
        "# Slice Sandbox Reference\n\n\
         {}\n\n\
         ## Quick Patterns\n\n\
         - Return a value: the last expression (including `try/catch`, `if/else`, loops, and top-level `await`) is returned in `value`.\n\
         - Write downloadable files: call `slice_eval_ts` with `\"artifacts\": true` and write files under `/artifacts/...` with `node:fs` (`fs.writeFileSync(\"/artifacts/report.json\", ...)`).\n\
         - Offline testing: `Slice.mockFetch(url, {{ status, body, headers }})`, `Slice.mockWebSocket(...)`, and `Slice.mockSocket(...)` work without network grants.\n\
         - Nested sandboxes: a `Slice.evalSandbox(code)` child without an explicit `fuel` option shares the parent run's fuel budget (minus a small parent reserve), so pass `fuel` when the parent still has work to do after the child.\n\
         - Checkpoints: call `slice_checkpoint` with `action: \"checkpoint\"` before speculative mutations, and `action: \"restore\"` with `snapshot_id` to roll back `node:fs` VFS and `Slice.kv`.\n",
        build_mcp_instructions(isolate)
    )
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn handle_mcp_jsonrpc_line(line: &str, isolate: &mut SliceIsolate) -> Option<String> {
    handle_mcp_jsonrpc_line_with_artifacts_dir(line, isolate, None)
}

pub(crate) fn handle_mcp_jsonrpc_line_with_artifacts_dir(
    line: &str,
    isolate: &mut SliceIsolate,
    artifacts_dir: Option<&Path>,
) -> Option<String> {
    #[cfg(feature = "cloud")]
    {
        handle_mcp_jsonrpc_line_full(line, isolate, artifacts_dir, None)
    }
    #[cfg(not(feature = "cloud"))]
    {
        handle_mcp_jsonrpc_line_impl(line, isolate, artifacts_dir, None)
    }
}

#[cfg(feature = "cloud")]
pub(crate) fn handle_mcp_jsonrpc_line_full(
    line: &str,
    isolate: &mut SliceIsolate,
    artifacts_dir: Option<&Path>,
    fn_registry: Option<&super::mcp_functions::LocalMcpFunctionsRegistry>,
) -> Option<String> {
    handle_mcp_jsonrpc_line_impl(line, isolate, artifacts_dir, None, fn_registry)
}

fn handle_mcp_jsonrpc_line_impl(
    line: &str,
    isolate: &mut SliceIsolate,
    artifacts_dir: Option<&Path>,
    host_rpc_transport: Option<&Arc<Mutex<McpStdioTransport>>>,
    #[cfg(feature = "cloud")] fn_registry: Option<&super::mcp_functions::LocalMcpFunctionsRegistry>,
) -> Option<String> {
    if line.len() > MAX_MCP_LINE_BYTES {
        return Some(
            serde_json::json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": { "code": -32600, "message": "Invalid Request: MCP JSON-RPC line exceeds 4 MB limit" }
            })
            .to_string(),
        );
    }

    let parsed: serde_json::Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            return Some(
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                })
                .to_string(),
            );
        }
    };

    let id = parsed.get("id").cloned().unwrap_or(serde_json::Value::Null);
    let method = parsed.get("method").and_then(|m| m.as_str()).unwrap_or("");

    // Notifications (such as `notifications/initialized`) do not expect a response
    if method.starts_with("notifications/") {
        return None;
    }

    let result = match method {
        "initialize" => {
            #[cfg(feature = "cloud")]
            let tools_cap = if fn_registry.is_some_and(|r| r.watch) {
                serde_json::json!({ "listChanged": true })
            } else {
                serde_json::json!({})
            };
            #[cfg(not(feature = "cloud"))]
            let tools_cap = serde_json::json!({});
            serde_json::json!({
                "protocolVersion": "2024-11-05",
                "serverInfo": {
                    "name": "slice-nexusjs-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {
                    "tools": tools_cap,
                    "resources": {}
                },
                "instructions": build_mcp_instructions(isolate)
            })
        }
        "ping" => serde_json::json!({}),
        "resources/list" => serde_json::json!({
            "resources": [
                {
                    "uri": "slice://types/slice.d.ts",
                    "name": "Slice Ambient TypeScript Declarations",
                    "description": "TypeScript declarations for global Slice.*, WinterTC, and sandbox APIs",
                    "mimeType": "text/typescript"
                },
                {
                    "uri": "slice://docs/sandbox",
                    "name": "Slice Sandbox Capabilities and Usage Guide",
                    "description": "Active session grants, built-in modules, artifacts, mocking, and checkpoint patterns",
                    "mimeType": "text/markdown"
                }
            ]
        }),
        "resources/read" => {
            let uri = parsed
                .get("params")
                .and_then(|p| p.get("uri"))
                .and_then(|u| u.as_str())
                .unwrap_or("");
            match uri {
                "slice://types/slice.d.ts" => serde_json::json!({
                    "contents": [{
                        "uri": "slice://types/slice.d.ts",
                        "mimeType": "text/typescript",
                        "text": crate::commands::init_templates::DEFAULT_SLICE_D_TS
                    }]
                }),
                "slice://docs/sandbox" => serde_json::json!({
                    "contents": [{
                        "uri": "slice://docs/sandbox",
                        "mimeType": "text/markdown",
                        "text": build_mcp_sandbox_docs(isolate)
                    }]
                }),
                _ => {
                    return Some(
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32602, "message": format!("Unknown MCP resource URI: {}", uri) }
                        })
                        .to_string(),
                    );
                }
            }
        }
        "tools/list" => {
            #[cfg_attr(not(feature = "cloud"), allow(unused_mut))]
            let mut tools_list: Vec<serde_json::Value> = {
                #[cfg(feature = "cloud")]
                let include_builtins = !fn_registry.is_some_and(|r| r.functions_only);
                #[cfg(not(feature = "cloud"))]
                let include_builtins = true;

                if include_builtins {
                    serde_json::json!([
                {
                    "name": "slice_eval_ts",
                    "description": "Run TypeScript or JavaScript in an isolated sandbox with Node built-ins, Web APIs, top-level await, and deny-by-default permissions. Returns the last expression value, captured stdout, and optional /artifacts files.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "code": { "type": "string", "description": "TypeScript or JavaScript code to run (supports top-level await and returns the final expression value)" },
                            "fuel": { "type": "integer", "description": "Optional CPU fuel limit for this call (capped by the server --fuel ceiling)" },
                            "memory": { "type": "integer", "description": "Optional memory limit in bytes for this call (capped by the server --memory ceiling)" },
                            "memoryBytes": { "type": "integer", "description": "Optional memory limit in bytes (alias for memory, capped by the server --memory ceiling)" },
                            "memoryKb": { "type": "integer", "description": "Optional memory limit in kilobytes (capped by the server --memory ceiling)" },
                            "timeoutMs": { "type": "integer", "description": "Optional wall-clock timeout in milliseconds for this call (capped by the server timeout ceiling)" },
                            "allowRead": { "type": ["string", "array"], "description": "Optional readable path prefix(es) for this call (must be a subset of server grants)" },
                            "allowWrite": { "type": ["string", "array"], "description": "Optional writable path prefix(es) for this call (must be a subset of server grants)" },
                            "virtualMounts": { "type": ["string", "array"], "description": "Optional in-memory virtual directory prefix(es) for this call (must be a subset of server grants)" },
                            "artifacts": { "type": "boolean", "description": "When true, mounts an empty in-memory /artifacts directory and returns files written there as MCP image/resource content blocks" },
                            "allowNet": { "type": ["string", "array"], "description": "Optional allowed outbound host(s) for this call (must be a subset of server grants; Slice.mockFetch works without network grants)" },
                            "allowPrivateNetworks": { "type": "boolean", "description": "Optional opt-in for DNS hostnames resolving to private/loopback IPs (must also be enabled on the server; cloud metadata IPs are always blocked)" },
                            "allowExec": { "type": ["string", "array"], "description": "Optional allowed subprocess binary name(s) (must be a subset of server grants)" },
                            "allowExt": { "type": ["string", "array"], "description": "Optional allowed host extension(s) or method(s) such as 'store' or 'store.get' (must be a subset of server grants)" },
                            "hostCalls": { "type": ["string", "array"], "description": "Optional allowlist of host function names reachable from guest code via await Slice.hostCall(name, payload) over the MCP stdio JSON-RPC bridge (zero network permissions required)" },
                            "allowEnv": { "type": ["string", "array"], "description": "Optional allowed environment variable key(s) (must be a subset of server grants)" },
                            "auditSecret": { "type": ["string", "array"], "description": "Optional secret value(s) to block from appearing in outputs or outbound requests" },
                            "auditSecrets": { "type": ["string", "array"], "description": "Optional list of secret values to block from appearing in outputs or outbound requests" },
                            "deterministicSeed": { "type": "integer", "description": "Optional integer seed for deterministic Math.random(), Date.now(), and virtual timer execution" },
                            "checkpoints": { "type": "boolean", "description": "Whether code may call Slice.checkpoint() / Slice.restore() (must also be enabled on the server)" },
                            "maxCheckpoints": { "type": "integer", "description": "Maximum number of guest checkpoints allowed during this call (capped by remaining server quota)" }
                        },
                        "required": ["code"]
                    }
                },
                {
                    "name": "slice_kv_get",
                    "description": "Read a string value by key from the session's persistent in-memory key-value store (shared with Slice.kv in slice_eval_ts).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "key": { "type": "string", "description": "Key to read from Slice.kv" }
                        },
                        "required": ["key"]
                    }
                },
                {
                    "name": "slice_kv_set",
                    "description": "Store a string value by key in the session's persistent in-memory key-value store (shared with Slice.kv in slice_eval_ts).",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "key": { "type": "string", "description": "Key to write in Slice.kv" },
                            "value": { "type": "string", "description": "String value to store" }
                        },
                        "required": ["key", "value"]
                    }
                },
                {
                    "name": "slice_checkpoint",
                    "description": "Save or restore an instant in-memory snapshot of the session's virtual filesystem and Slice.kv state so speculative changes can be rolled back.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "action": { "type": "string", "enum": ["checkpoint", "restore"], "description": "Use 'checkpoint' to capture a snapshot ID or 'restore' to roll back to snapshot_id" },
                            "snapshot_id": { "type": "integer", "description": "Snapshot ID returned by a prior 'checkpoint' call (required when action is 'restore')" }
                        },
                        "required": ["action"]
                    }
                }
            ])
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                } else {
                    Vec::new()
                }
            };
            #[cfg(feature = "cloud")]
            if let Some(reg) = fn_registry {
                tools_list.extend(reg.mcp_tool_descriptors());
            }
            serde_json::json!({ "tools": tools_list })
        }
        "tools/call" => {
            let params = parsed
                .get("params")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let tool_name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or(serde_json::Value::Null);

            #[cfg(feature = "cloud")]
            if let Some(reg) = fn_registry {
                if let Some(fn_result) = reg.call_tool(tool_name, &args, isolate) {
                    return Some(
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": fn_result
                        })
                        .to_string(),
                    );
                }
                if reg.functions_only {
                    return Some(
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": format!("Unknown MCP tool: {}", tool_name) }
                        })
                        .to_string(),
                    );
                }
            }

            match tool_name {
                "slice_eval_ts" => {
                    let code = args.get("code").and_then(|c| c.as_str()).unwrap_or("");
                    let mut opts = parse_mcp_sandbox_eval_options(&args);
                    let mut host_call_names = Vec::new();
                    push_string_or_array_arg(&args, "hostCalls", &mut host_call_names);
                    let attached_host_rpc = if !host_call_names.is_empty()
                        && let Some(tx) = host_rpc_transport
                    {
                        let mut allowed_names = FxHashSet::default();
                        for n in host_call_names {
                            allowed_names.insert(n);
                        }
                        let mut reg = ExtensionRegistry::default();
                        reg.register(Arc::new(StdioHostRpcExtension {
                            transport: Arc::clone(tx),
                            allowed_names,
                        }));
                        isolate.set_extensions(Some(reg));
                        isolate
                            .compartment
                            .capabilities
                            .push_extension("__host_rpc.invoke");
                        opts.allow_ext.push("__host_rpc.invoke".to_string());
                        true
                    } else {
                        false
                    };
                    // Strictly attenuate per-call fuel, memory, and checkpoint limits against
                    // the host MCP isolate's configured ceilings (never raise fuel_limit,
                    // memory_limit_bytes, or reset session checkpoints_taken).
                    isolate.compartment.fuel_consumed = 0;
                    isolate.child_fuel_consumed = 0;
                    isolate.sync_live_kv_memory();
                    let outcome = isolate.eval_sandbox(code, opts);
                    if attached_host_rpc {
                        isolate.set_extensions(None);
                        isolate
                            .compartment
                            .capabilities
                            .allowed_extensions
                            .retain(|e| e != "__host_rpc.invoke");
                    }
                    isolate.compartment.fuel_consumed = 0;
                    isolate.child_fuel_consumed = 0;
                    isolate.sync_live_kv_memory();
                    let mut payload = serde_json::to_value(&outcome)
                        .unwrap_or_else(|_| serde_json::json!({ "ok": outcome.ok }));
                    let mut extra_blocks: Vec<serde_json::Value> = Vec::new();
                    if let Some(ref report) = outcome.drained_artifacts {
                        let mut meta_list: Vec<ArtifactMetadata> =
                            Vec::with_capacity(report.files.len());
                        for file in &report.files {
                            let mime = detect_artifact_mime(&file.path, &file.bytes);
                            let sha256 = slice_engine::intrinsics::sha256_hex(&file.bytes);
                            let mut host_path_str = None;
                            if let Some(img_mime) = detect_raster_image_magic(&file.bytes)
                                && file.bytes.len() <= MCP_INLINE_IMAGE_MAX_BYTES
                            {
                                let b64 = slice_engine::base64_encode(&file.bytes, false);
                                extra_blocks.push(serde_json::json!({
                                    "type": "image",
                                    "data": b64,
                                    "mimeType": img_mime
                                }));
                            } else if is_inline_text_mime(mime)
                                && file.bytes.len() <= MCP_INLINE_TEXT_MAX_BYTES
                                && let Ok(text) = std::str::from_utf8(&file.bytes)
                            {
                                extra_blocks.push(serde_json::json!({
                                    "type": "resource",
                                    "resource": {
                                        "uri": format!("slice://artifacts/{}", file.path),
                                        "mimeType": mime,
                                        "text": text
                                    }
                                }));
                            } else if let Some(dir) = artifacts_dir
                                && let Ok(written_path) =
                                    write_single_artifact_safely(dir, &file.path, &file.bytes)
                            {
                                extra_blocks.push(serde_json::json!({
                                    "type": "resource_link",
                                    "uri": path_to_file_uri(&written_path),
                                    "name": file.path,
                                    "mimeType": mime
                                }));
                                host_path_str = Some(written_path.to_string_lossy().into_owned());
                            }
                            meta_list.push(ArtifactMetadata {
                                name: file.path.clone(),
                                size: file.bytes.len(),
                                content_type: mime.to_string(),
                                sha256,
                                host_path: host_path_str,
                            });
                        }
                        if let Some(obj) = payload.as_object_mut() {
                            obj.insert("artifacts".to_string(), serde_json::json!(meta_list));
                            obj.insert(
                                "skippedArtifacts".to_string(),
                                serde_json::json!(report.skipped),
                            );
                        }
                    }
                    if let Some(obj) = payload.as_object_mut() {
                        // Preserve legacy MCP field aliases alongside canonical `SandboxEvalOutcome` keys.
                        obj.insert(
                            "value".to_string(),
                            serde_json::Value::String(outcome.return_value.clone()),
                        );
                        obj.insert(
                            "timeUs".to_string(),
                            serde_json::json!(outcome.total_time_us),
                        );
                    }
                    let mut content = Vec::with_capacity(1 + extra_blocks.len());
                    content
                        .push(serde_json::json!({ "type": "text", "text": payload.to_string() }));
                    content.extend(extra_blocks);
                    serde_json::json!({
                        "content": content,
                        "isError": !outcome.ok
                    })
                }
                "slice_kv_set" => {
                    let key = args.get("key").and_then(|k| k.as_str()).unwrap_or("");
                    let val = args.get("value").and_then(|v| v.as_str()).unwrap_or("");
                    isolate.sync_live_kv_memory();
                    let res = isolate.kv_set(key, val, 0);
                    isolate.sync_live_kv_memory();
                    let ok = res.is_ok();
                    let body = match res {
                        Ok(()) => serde_json::json!({"ok": true, "key": key}),
                        Err(violation) => serde_json::json!({
                            "ok": false,
                            "key": key,
                            "violation": violation.to_string()
                        }),
                    };
                    serde_json::json!({
                        "content": [{ "type": "text", "text": body.to_string() }],
                        "isError": !ok
                    })
                }
                "slice_kv_get" => {
                    let key = args.get("key").and_then(|k| k.as_str()).unwrap_or("");
                    let val = isolate.kv_get(key);
                    serde_json::json!({
                        "content": [{ "type": "text", "text": serde_json::json!({"key": key, "value": val}).to_string() }],
                        "isError": false
                    })
                }
                "slice_checkpoint" => {
                    let action = args
                        .get("action")
                        .and_then(|a| a.as_str())
                        .unwrap_or("checkpoint");
                    if action == "restore" {
                        if !isolate.compartment.capabilities.allow_checkpoints {
                            let violation = slice_sandbox::SandboxViolation::CheckpointDenied {
                                tenant_id: isolate.compartment.tenant_id.clone(),
                                reason:
                                    "guest checkpoints/restores are disabled for this compartment"
                                        .to_string(),
                            };
                            serde_json::json!({
                                "content": [{ "type": "text", "text": serde_json::json!({"action": "restore", "restored": false, "violation": violation.to_string()}).to_string() }],
                                "isError": true
                            })
                        } else {
                            let snap_id = args
                                .get("snapshot_id")
                                .and_then(|s| s.as_u64())
                                .unwrap_or(0);
                            let restored = isolate.restore(snap_id);
                            if restored {
                                isolate.restores_performed =
                                    isolate.restores_performed.saturating_add(1);
                                isolate.sync_live_kv_memory();
                            }
                            serde_json::json!({
                                "content": [{ "type": "text", "text": serde_json::json!({"action": "restore", "snapshot_id": snap_id, "restored": restored}).to_string() }],
                                "isError": !restored
                            })
                        }
                    } else {
                        match isolate
                            .compartment
                            .verify_checkpoint(isolate.checkpoints_taken)
                        {
                            Ok(()) => {
                                let snap_id = isolate.checkpoint();
                                isolate.checkpoints_taken =
                                    isolate.checkpoints_taken.saturating_add(1);
                                serde_json::json!({
                                    "content": [{ "type": "text", "text": serde_json::json!({"action": "checkpoint", "snapshot_id": snap_id}).to_string() }],
                                    "isError": false
                                })
                            }
                            Err(violation) => serde_json::json!({
                                "content": [{ "type": "text", "text": serde_json::json!({"action": "checkpoint", "ok": false, "violation": violation.to_string()}).to_string() }],
                                "isError": true
                            }),
                        }
                    }
                }
                _ => {
                    return Some(
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": format!("Unknown MCP tool: {}", tool_name) }
                        })
                        .to_string(),
                    );
                }
            }
        }
        _ => {
            return Some(
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("Method not found: {}", method) }
                })
                .to_string(),
            );
        }
    };

    Some(
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result
        })
        .to_string(),
    )
}

#[cfg(feature = "cloud")]
fn run_mcp_functions_smoke_test(
    isolate: &mut SliceIsolate,
    artifacts_dir: Option<&Path>,
    manifest_opt: Option<&Path>,
    server_name: Option<&str>,
    functions_only: bool,
    watch: bool,
) -> Result<()> {
    let mut temp_dir: Option<std::path::PathBuf> = None;
    let effective_manifest = match manifest_opt {
        Some(p) => p.to_path_buf(),
        None if Path::new("slice.toml").exists() => std::path::PathBuf::from("slice.toml"),
        None => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "slice_mcp_fn_smoke_{}_{}",
                std::process::id(),
                nanos
            ));
            std::fs::create_dir_all(dir.join("src"))?;
            std::fs::write(
                dir.join("src").join("add.ts"),
                "export default function add(input: { a: number; b: number }) { return { sum: input.a + input.b }; }\n",
            )?;
            std::fs::write(
                dir.join("slice.toml"),
                "[cloud.functions.add]\nentry = \"./src/add.ts\"\ndescription = \"Add two numbers\"\n",
            )?;
            let m = dir.join("slice.toml");
            temp_dir = Some(dir);
            m
        }
    };

    let reg = super::mcp_functions::LocalMcpFunctionsRegistry::load(
        &effective_manifest,
        server_name,
        functions_only,
        watch,
    )?;

    let first_tool = reg
        .tools
        .keys()
        .next()
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("MCP --functions smoke test found no tools"))?;

    let init_req = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","clientInfo":{"name":"slice-smoke-fn","version":""#,
        env!("CARGO_PKG_VERSION"),
        r#""}}}"#
    );
    let list_req = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#;
    let call_ok_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": { "name": first_tool, "arguments": { "a": 19, "b": 23 } }
    })
    .to_string();
    let call_bad_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "tools/call",
        "params": { "name": first_tool, "arguments": { "a": "not-a-number" } }
    })
    .to_string();

    println!("=========================================================================");
    println!("  SLICE MCP --functions LOCAL PARITY SMOKE TEST");
    println!("=========================================================================");

    for (idx, req) in [init_req, list_req].iter().enumerate() {
        let Some(resp) = handle_mcp_jsonrpc_line_full(req, isolate, artifacts_dir, Some(&reg))
        else {
            anyhow::bail!(
                "MCP --functions smoke request #{} produced no response",
                idx + 1
            );
        };
        println!("  -> {}", resp);
        if idx == 1 && !resp.contains(&first_tool) {
            anyhow::bail!("tools/list did not include '{}'", first_tool);
        }
    }

    if temp_dir.is_some() {
        let resp_ok =
            handle_mcp_jsonrpc_line_full(&call_ok_req, isolate, artifacts_dir, Some(&reg))
                .ok_or_else(|| anyhow::anyhow!("call_ok produced no response"))?;
        println!("  -> {}", resp_ok);
        if !resp_ok.contains("42") || resp_ok.contains("\"isError\":true") {
            anyhow::bail!("MCP --functions smoke call_ok failed: {}", resp_ok);
        }

        let resp_bad =
            handle_mcp_jsonrpc_line_full(&call_bad_req, isolate, artifacts_dir, Some(&reg))
                .ok_or_else(|| anyhow::anyhow!("call_bad produced no response"))?;
        println!("  -> {}", resp_bad);
        if !resp_bad.contains("\"isError\":true") {
            anyhow::bail!("MCP --functions smoke schema check failed: {}", resp_bad);
        }
    }

    println!("=========================================================================");
    if let Some(d) = temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    Ok(())
}
