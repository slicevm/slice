//! `slice cloud mcp list|show|create|update|delete|proxy` (#276, #280)
//! and ASCII plan rendering for declarative `slice cloud deploy` plan/apply.

use crate::auth::{resolve_authenticated_client, send_authenticated};
use crate::cli::{CloudError, ExitCode, GlobalCloudFlags, OutputMode, parse_flag_value};
use crate::http::{CloudHttpClient, HttpRequest};
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};

const DEFAULT_MCP_PUBLIC_BASE: &str = "https://api.slicevm.com/mcp";

/// Entrypoint for `slice cloud mcp <list|show|create|update|delete|proxy>`.
pub fn cmd_mcp(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.is_empty() {
        return Err(CloudError::usage(
            "usage: slice cloud mcp <list|show|create|update|delete|proxy> [options]",
        ));
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    match sub {
        "list" => cmd_mcp_list(rest, global, mode),
        "show" => cmd_mcp_show(rest, global, mode),
        "create" => cmd_mcp_create(rest, global, mode),
        "update" => cmd_mcp_update(rest, global, mode),
        "delete" => cmd_mcp_delete(rest, global, mode),
        "proxy" => cmd_mcp_proxy(rest, global),
        other => Err(CloudError::usage(format!(
            "unknown 'slice cloud mcp' subcommand '{}'",
            other
        ))),
    }
}

fn cmd_mcp_list(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if let Some(bad) = args.first() {
        return Err(CloudError::usage(format!(
            "unexpected argument '{}' for 'slice cloud mcp list'",
            bad
        )));
    }
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get("/v1/manage/mcp/servers"),
    )?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }
    let servers = val["servers"]
        .as_array()
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();
    if servers.is_empty() {
        println!("No MCP servers found.");
        return Ok(());
    }
    for s in &servers {
        let name = s["name"].as_str().unwrap_or("-");
        let id = s["id"].as_str().unwrap_or("-");
        let code_mode = s["codeMode"].as_bool().unwrap_or(false);
        let tools_len = s["toolCount"]
            .as_u64()
            .or_else(|| s["tools"].as_array().map(|a| a.len() as u64))
            .unwrap_or(0);
        let url = s["url"].as_str().map(str::to_string).unwrap_or_else(|| {
            if id == "default" || name.eq_ignore_ascii_case("default") {
                DEFAULT_MCP_PUBLIC_BASE.to_string()
            } else {
                format!("{}/{}", DEFAULT_MCP_PUBLIC_BASE, id)
            }
        });
        println!(
            "{} ({})  tools={}  code_mode={}  url={}",
            name, id, tools_len, code_mode, url
        );
    }
    Ok(())
}

fn cmd_mcp_show(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.len() != 1 || args[0].starts_with('-') {
        return Err(CloudError::usage(
            "usage: slice cloud mcp show <name-or-id>",
        ));
    }
    let target = &args[0];
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get(format!("/v1/manage/mcp/servers/{}", encode_segment(target))),
    )?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }
    let srv = val.get("server").filter(|v| v.is_object()).unwrap_or(&val);
    let name = srv["name"].as_str().unwrap_or(target);
    let id = srv["id"].as_str().unwrap_or("-");
    let url = srv["url"].as_str().map(str::to_string).unwrap_or_else(|| {
        if id == "default" || name.eq_ignore_ascii_case("default") {
            DEFAULT_MCP_PUBLIC_BASE.to_string()
        } else {
            format!("{}/{}", DEFAULT_MCP_PUBLIC_BASE, id)
        }
    });
    println!("Name:      {}", name);
    println!("ID:        {}", id);
    println!("URL:       {}", url);
    if let Some(desc) = srv["description"].as_str() {
        println!("Desc:      {}", desc);
    }
    println!("Code Mode: {}", srv["codeMode"].as_bool().unwrap_or(false));
    if let Some(cap) = srv["dailyRunCap"].as_u64() {
        println!("Daily Cap: {}", cap);
    }
    let tools_opt = val["tools"].as_array().or_else(|| srv["tools"].as_array());
    if let Some(tools) = tools_opt {
        println!("Tools ({}):", tools.len());
        for t in tools {
            let tname = t["toolName"]
                .as_str()
                .or_else(|| t["name"].as_str())
                .unwrap_or("-");
            println!("  - {} -> {}", tname, t["function"].as_str().unwrap_or("-"));
        }
    }
    Ok(())
}

fn cmd_mcp_create(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut code_mode = false;
    let mut daily_run_cap: Option<u64> = None;
    let mut log_inputs = false;

    let mut i = 0;
    while i < args.len() {
        if let Some(d) = parse_flag_value(args, &mut i, "--description")? {
            description = Some(d);
        } else if args[i] == "--code-mode" {
            code_mode = true;
        } else if args[i] == "--log-inputs" {
            log_inputs = true;
        } else if let Some(cap) = parse_flag_value(args, &mut i, "--daily-run-cap")? {
            let parsed = cap
                .parse::<u64>()
                .map_err(|_| CloudError::usage(format!("invalid --daily-run-cap '{}'", cap)))?;
            daily_run_cap = Some(parsed);
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud mcp create'",
                args[i]
            )));
        } else if name.is_none() {
            name = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud mcp create'",
                args[i]
            )));
        }
        i += 1;
    }

    let name = name.ok_or_else(|| {
        CloudError::usage("usage: slice cloud mcp create <name> [--description ...] [--code-mode]")
    })?;

    let mut body = Map::new();
    body.insert("name".to_string(), json!(name));
    if let Some(desc) = description {
        body.insert("description".to_string(), json!(desc));
    }
    if code_mode {
        body.insert("codeMode".to_string(), json!(true));
    }
    if let Some(cap) = daily_run_cap {
        body.insert("dailyRunCap".to_string(), json!(cap));
    }
    if log_inputs {
        body.insert("logInputs".to_string(), json!(true));
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let req = HttpRequest::post_json("/v1/manage/mcp/servers", &Value::Object(body))?
        .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
    let resp = send_authenticated(&client, &store, &mut auth, &req)?;
    let val: Value = resp.json()?;

    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }

    let srv = val.get("server").filter(|v| v.is_object()).unwrap_or(&val);
    let id = srv["id"].as_str().unwrap_or("mcp_unknown");
    let url = srv["url"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}/{}", DEFAULT_MCP_PUBLIC_BASE, id));
    let cli_name = if name.contains(' ') {
        format!("\"{}\"", name)
    } else {
        name.clone()
    };
    println!("Created MCP server '{}' ({})", name, id);
    println!("URL: {}", url);
    println!();
    println!("Claude Code:");
    println!("  claude mcp add --transport http {} {}", cli_name, url);
    println!();
    println!("JSON client config:");
    println!(
        "  {}",
        json!({
            "mcpServers": {
                name: {
                    "url": url
                }
            }
        })
    );
    Ok(())
}

fn cmd_mcp_update(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut target: Option<String> = None;
    let mut patch = Map::new();
    let mut add_tools: Vec<Value> = Vec::new();
    let mut remove_tools: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        if let Some(d) = parse_flag_value(args, &mut i, "--description")? {
            patch.insert("description".to_string(), json!(d));
        } else if let Some(cm) = parse_flag_value(args, &mut i, "--code-mode")? {
            let b = match cm.as_str() {
                "on" | "true" => true,
                "off" | "false" => false,
                _ => {
                    return Err(CloudError::usage(format!(
                        "--code-mode expects 'on' or 'off', got '{}'",
                        cm
                    )));
                }
            };
            patch.insert("codeMode".to_string(), json!(b));
        } else if let Some(cap) = parse_flag_value(args, &mut i, "--daily-run-cap")? {
            let parsed = cap
                .parse::<u64>()
                .map_err(|_| CloudError::usage(format!("invalid --daily-run-cap '{}'", cap)))?;
            patch.insert("dailyRunCap".to_string(), json!(parsed));
        } else if let Some(spec) = parse_flag_value(args, &mut i, "--add-tool")? {
            let (fn_name, tool_name) = match spec.split_once(':') {
                Some((f, t)) if !f.is_empty() && !t.is_empty() => (f, t),
                None if !spec.is_empty() => (spec.as_str(), spec.as_str()),
                _ => {
                    return Err(CloudError::usage(format!(
                        "invalid --add-tool '{}'; expected fn or fn:tool",
                        spec
                    )));
                }
            };
            add_tools.push(json!({ "function": fn_name, "name": tool_name }));
        } else if let Some(tool) = parse_flag_value(args, &mut i, "--remove-tool")? {
            if tool.is_empty() {
                return Err(CloudError::usage("--remove-tool requires a tool name"));
            }
            remove_tools.push(tool);
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud mcp update'",
                args[i]
            )));
        } else if target.is_none() {
            target = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud mcp update'",
                args[i]
            )));
        }
        i += 1;
    }

    let target = target.ok_or_else(|| {
        CloudError::usage(
            "usage: slice cloud mcp update <name-or-id> [--code-mode on|off] [--daily-run-cap N] [--add-tool fn[:tool]] [--remove-tool tool]",
        )
    })?;

    if !add_tools.is_empty() {
        patch.insert("addTools".to_string(), Value::Array(add_tools));
    }
    if !remove_tools.is_empty() {
        patch.insert("removeTools".to_string(), json!(remove_tools));
    }
    if patch.is_empty() {
        return Err(CloudError::usage(
            "no fields specified to update; pass at least one flag (e.g. --code-mode, --daily-run-cap, --add-tool, --remove-tool)",
        ));
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let req = HttpRequest::post_json(
        format!("/v1/manage/mcp/servers/{}", encode_segment(&target)),
        &Value::Object(patch),
    )?
    .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
    let resp = send_authenticated(&client, &store, &mut auth, &req)?;
    let val: Value = resp.json()?;

    if mode.json {
        mode.write_json(&val)?;
    } else {
        println!("Updated MCP server '{}'.", target);
    }
    Ok(())
}

fn cmd_mcp_delete(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.len() != 1 || args[0].starts_with('-') {
        return Err(CloudError::usage(
            "usage: slice cloud mcp delete <name-or-id>",
        ));
    }
    let target = &args[0];

    // Warn before confirmation: the service revokes API keys bound only to this server.
    if !mode.json {
        eprintln!(
            "Warning: deleting MCP server '{}' will also revoke any API keys bound exclusively to it.",
            target
        );
    }

    if !mode.check_destructive_confirmation(&format!("delete MCP server '{}'", target))? {
        eprint!("Delete MCP server '{}'? [y/N]: ", target);
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(CloudError::usage("delete cancelled"));
        }
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let req = HttpRequest::delete(format!("/v1/manage/mcp/servers/{}", encode_segment(target)));
    let resp = send_authenticated(&client, &store, &mut auth, &req)?;
    let val: Value = if resp.body.is_empty() {
        json!({ "deleted": true, "server": target })
    } else {
        resp.json()
            .unwrap_or_else(|_| json!({ "deleted": true, "server": target }))
    };

    if mode.json {
        mode.write_json(&val)?;
    } else {
        println!("Deleted MCP server '{}'.", target);
    }
    Ok(())
}

/// Renders a `/v1/manage/plan` response into a grouped, deterministic ASCII summary.
pub fn render_plan_ascii(plan: &Value) -> String {
    let mut out = String::new();
    let plan_hash = plan["planHash"].as_str().unwrap_or("-");
    let empty_vec = Vec::new();
    let changes = plan["changes"].as_array().unwrap_or(&empty_vec);

    let mut groups: [(&str, &str, Vec<&Value>); 3] = [
        ("function", "Functions", Vec::new()),
        ("mcp_server", "MCP Servers", Vec::new()),
        ("mcp_tool", "MCP Tools", Vec::new()),
    ];
    let mut other: Vec<&Value> = Vec::new();

    let mut creates = 0usize;
    let mut updates = 0usize;
    let mut deletes = 0usize;
    let mut destructive_count = 0usize;

    for ch in changes {
        let action = ch["action"].as_str().unwrap_or("noop");
        let destructive = ch["destructive"].as_bool().unwrap_or(false);
        match action {
            "create" => creates += 1,
            "update" => updates += 1,
            "delete" => deletes += 1,
            _ => {}
        }
        if destructive {
            destructive_count += 1;
        }
        let kind = ch["kind"].as_str().unwrap_or("");
        if let Some(g) = groups.iter_mut().find(|(k, _, _)| *k == kind) {
            g.2.push(ch);
        } else {
            other.push(ch);
        }
    }

    out.push_str(&format!("Slice Cloud Deploy Plan ({})\n", plan_hash));
    if creates == 0 && updates == 0 && deletes == 0 {
        out.push_str("  No changes. Everything is up to date.\n");
        return out;
    }

    for (_, title, items) in &groups {
        if items.is_empty() {
            continue;
        }
        out.push_str(&format!("\n{}:\n", title));
        for item in items {
            format_plan_item(&mut out, item);
        }
    }
    if !other.is_empty() {
        out.push_str("\nOther:\n");
        for item in &other {
            format_plan_item(&mut out, item);
        }
    }

    out.push_str(&format!(
        "\nSummary: {} to create, {} to update, {} to delete",
        creates, updates, deletes
    ));
    if destructive_count > 0 {
        out.push_str(&format!(" ({} destructive)", destructive_count));
    }
    out.push('\n');
    out
}

fn format_plan_item(out: &mut String, item: &Value) {
    let action = item["action"].as_str().unwrap_or("noop");
    let symbol = match action {
        "create" => "+",
        "update" => "~",
        "delete" => "-",
        _ => "=",
    };
    let target = item["target"].as_str().unwrap_or("-");
    let detail = item["detail"].as_str().unwrap_or("");
    let destructive = item["destructive"].as_bool().unwrap_or(false);
    out.push_str(&format!("  {} {}", symbol, target));
    if destructive {
        out.push_str(" [DESTRUCTIVE]");
    }
    if !detail.is_empty() {
        out.push_str(&format!(" - {}", detail));
    }
    out.push('\n');
}

/// Entrypoint for `slice cloud mcp proxy <server-name-or-id>` (#280).
///
/// Bridges newline-delimited JSON-RPC on stdin/stdout to a hosted Slice Cloud streamable-HTTP
/// MCP server (`/mcp/<id>`), transparently handling JSON and SSE replies, `Mcp-Session-Id`,
/// `MCP-Protocol-Version`, JSON-RPC batch splitting, pre-initialize queueing, and 401 token refresh.
pub fn cmd_mcp_proxy(args: &[String], global: &GlobalCloudFlags) -> Result<(), CloudError> {
    if args.len() != 1 || args[0].starts_with('-') {
        return Err(CloudError::usage(
            "usage: slice cloud mcp proxy <server-name-or-id>",
        ));
    }
    let server = &args[0];
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    run_mcp_stdio_proxy(
        &client,
        &store,
        &mut auth,
        server,
        stdin.lock(),
        stdout.lock(),
    )
}

/// Resolves `<server-name-or-id>` to its `/mcp` or `/mcp/<id>` endpoint path (#294).
pub fn resolve_mcp_proxy_path(
    client: &CloudHttpClient,
    store: &crate::credentials::CredentialStore,
    auth: &mut crate::credentials::ResolvedAuth,
    server: &str,
) -> String {
    if server.eq_ignore_ascii_case("default") {
        return "/mcp".to_string();
    }
    if let Ok(resp) = send_authenticated(
        client,
        store,
        auth,
        &HttpRequest::get(format!("/v1/manage/mcp/servers/{}", encode_segment(server))),
    ) && let Ok(val) = resp.json::<Value>()
    {
        let srv = val.get("server").filter(|v| v.is_object()).unwrap_or(&val);
        if let Some(id) = srv["id"].as_str()
            && !id.is_empty()
        {
            if id == "default" {
                return "/mcp".to_string();
            }
            return format!("/mcp/{}", encode_segment(id));
        }
    }
    format!("/mcp/{}", encode_segment(server))
}

/// Testable core of `slice cloud mcp proxy` operating over arbitrary `BufRead` + `Write`.
pub fn run_mcp_stdio_proxy<R: BufRead, W: Write>(
    client: &CloudHttpClient,
    store: &crate::credentials::CredentialStore,
    auth: &mut crate::credentials::ResolvedAuth,
    server: &str,
    mut reader: R,
    mut writer: W,
) -> Result<(), CloudError> {
    let path = resolve_mcp_proxy_path(client, store, auth, server);
    let mut session_id: Option<String> = None;
    let mut protocol_version: Option<String> = None;
    let mut initialized = false;
    let mut pending_before_init: Vec<Value> = Vec::new();

    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| {
            CloudError::new("stdio_read_error", e.to_string(), ExitCode::Unexpected)
        })?;
        if n == 0 {
            break; // Clean exit on stdin EOF.
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {}", e) }
                });
                writeln!(writer, "{}", err_resp).map_err(|ioe| {
                    CloudError::new("stdio_write_error", ioe.to_string(), ExitCode::Unexpected)
                })?;
                let _ = writer.flush();
                continue;
            }
        };

        // Split JSON-RPC batches into individual upstream messages.
        let messages: Vec<Value> = match parsed {
            Value::Array(arr) => arr,
            single => vec![single],
        };

        for msg in messages {
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            if method == "initialize" {
                if let Some(pv) = msg["params"]["protocolVersion"].as_str() {
                    protocol_version = Some(pv.to_string());
                }
                forward_mcp_message(
                    client,
                    store,
                    auth,
                    &path,
                    &msg,
                    &mut session_id,
                    &mut protocol_version,
                    &mut writer,
                )?;
                initialized = true;
                // Drain any messages that arrived before initialize completed.
                for queued in pending_before_init.drain(..) {
                    forward_mcp_message(
                        client,
                        store,
                        auth,
                        &path,
                        &queued,
                        &mut session_id,
                        &mut protocol_version,
                        &mut writer,
                    )?;
                }
            } else if !initialized {
                pending_before_init.push(msg);
            } else {
                forward_mcp_message(
                    client,
                    store,
                    auth,
                    &path,
                    &msg,
                    &mut session_id,
                    &mut protocol_version,
                    &mut writer,
                )?;
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn forward_mcp_message<W: Write>(
    client: &CloudHttpClient,
    store: &crate::credentials::CredentialStore,
    auth: &mut crate::credentials::ResolvedAuth,
    path: &str,
    msg: &Value,
    session_id: &mut Option<String>,
    protocol_version: &mut Option<String>,
    writer: &mut W,
) -> Result<(), CloudError> {
    let mut req = HttpRequest::post_json(path, msg)?
        .with_header("Accept", "application/json, text/event-stream");
    if let Some(sid) = session_id.as_deref() {
        req = req.with_header("Mcp-Session-Id", sid);
    }
    if let Some(pv) = protocol_version.as_deref() {
        req = req.with_header("MCP-Protocol-Version", pv);
    }

    let resp = send_authenticated(client, store, auth, &req)?;
    if let Some(sid) = resp.header("mcp-session-id")
        && !sid.is_empty()
    {
        *session_id = Some(sid.to_string());
    }
    if let Some(pv) = resp.header("mcp-protocol-version")
        && !pv.is_empty()
    {
        *protocol_version = Some(pv.to_string());
    }

    if resp.body.is_empty() || resp.status == 202 || resp.status == 204 {
        return Ok(());
    }

    let ct = resp
        .header("content-type")
        .unwrap_or("application/json")
        .to_ascii_lowercase();

    if ct.contains("text/event-stream") {
        // Parse SSE frames and emit each JSON-RPC payload line to stdout.
        let body_str = String::from_utf8_lossy(&resp.body);
        let mut data_lines: Vec<&str> = Vec::new();
        for raw_line in body_str.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                if !data_lines.is_empty() {
                    let payload = data_lines.join("\n");
                    data_lines.clear();
                    emit_jsonrpc_payload(writer, &payload)?;
                }
            } else if let Some(d) = line.strip_prefix("data:") {
                data_lines.push(d.trim_start());
            }
        }
        if !data_lines.is_empty() {
            let payload = data_lines.join("\n");
            emit_jsonrpc_payload(writer, &payload)?;
        }
    } else {
        let body_str = String::from_utf8_lossy(&resp.body);
        emit_jsonrpc_payload(writer, body_str.trim())?;
    }

    Ok(())
}

fn emit_jsonrpc_payload<W: Write>(writer: &mut W, payload: &str) -> Result<(), CloudError> {
    if payload.is_empty() {
        return Ok(());
    }
    if let Ok(val) = serde_json::from_str::<Value>(payload) {
        if let Value::Array(items) = val {
            for item in items {
                writeln!(writer, "{}", item).map_err(|e| {
                    CloudError::new("stdio_write_error", e.to_string(), ExitCode::Unexpected)
                })?;
            }
        } else {
            writeln!(writer, "{}", val).map_err(|e| {
                CloudError::new("stdio_write_error", e.to_string(), ExitCode::Unexpected)
            })?;
        }
        let _ = writer.flush();
    }
    Ok(())
}

pub(crate) fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}
