use serde_json::{Value, json};
use slice_cloud::cli::{ExitCode, GlobalCloudFlags, OutputMode};
use slice_cloud::credentials::{
    CredentialStore, CredentialsFile, ProfileCredentials, ResolvedAuth,
};
use slice_cloud::deploy::{cmd_deploy, cmd_fn};
use slice_cloud::http::{CloudHttpClient, HttpClientConfig};
use slice_cloud::keys::cmd_keys;
use slice_cloud::mcp::{cmd_mcp, render_plan_ascii, run_mcp_stdio_proxy};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type RecordedReq = (String, String, String, BTreeMap<String, String>);

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedReq>>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str, &str, &BTreeMap<String, String>) -> (u16, Vec<(String, String)>, String)
            + Send
            + Sync
            + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_clone = Arc::clone(&requests);
        let handler = Arc::new(handler);

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;

                while let Ok(n) = stream.read(&mut tmp) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let hdr_str = String::from_utf8_lossy(&buf[..pos]);
                        for line in hdr_str.lines().skip(1) {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && buf.len() >= end + content_len
                    {
                        break;
                    }
                }

                let Some(end) = header_end else {
                    continue;
                };
                let hdr_text = String::from_utf8_lossy(&buf[..end - 4]).to_string();
                let mut lines = hdr_text.lines();
                let req_line = lines.next().unwrap_or("");
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("GET").to_string();
                let path = parts.next().unwrap_or("/").to_string();
                let mut headers = BTreeMap::new();
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let body = String::from_utf8_lossy(&buf[end..]).to_string();
                reqs_clone.lock().unwrap().push((
                    method.clone(),
                    path.clone(),
                    body.clone(),
                    headers.clone(),
                ));

                let (status, extra_headers, resp_body) = handler(&method, &path, &body, &headers);
                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    204 => "No Content",
                    401 => "Unauthorized",
                    409 => "Conflict",
                    _ => "Error",
                };
                let mut raw = format!("HTTP/1.1 {} {}\r\n", status, reason);
                let mut has_ct = false;
                for (hk, hv) in &extra_headers {
                    if hk.eq_ignore_ascii_case("content-type") {
                        has_ct = true;
                    }
                    raw.push_str(&format!("{}: {}\r\n", hk, hv));
                }
                if !has_ct {
                    raw.push_str("Content-Type: application/json\r\n");
                }
                raw.push_str(&format!(
                    "Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                ));
                let _ = stream.write_all(raw.as_bytes());
                let _ = stream.flush();
            }
        });

        Self {
            base_url: format!("http://127.0.0.1:{}", port),
            requests,
        }
    }
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "slice_cloud_w3_{}_{}_{}",
        prefix,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn setup_profile(cfg_dir: &Path, api_url: &str) -> CredentialStore {
    let store = CredentialStore::from_dir(cfg_dir.to_path_buf());
    let mut cf = CredentialsFile {
        default: "default".to_string(),
        ..Default::default()
    };
    cf.profiles.insert(
        "default".to_string(),
        ProfileCredentials {
            api_url: api_url.to_string(),
            account_id: "acc_w3".to_string(),
            email: "dev@slicevm.com".to_string(),
            access_token: "slice_live_w3_tok".to_string(),
            access_expires_at: 9_999_999_999,
            refresh_token: "slice_ref_w3_tok".to_string(),
            refresh_expires_at: 9_999_999_999,
            scopes: vec!["cli".to_string()],
            created_at: 1,
            device_name: None,
        },
    );
    store.save_credentials(&cf).expect("save creds");
    store
}

// Serialize env-mutating tests within this binary.
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn plan_ascii_renderer_snapshot_is_deterministic_and_ascii_only() {
    let plan = json!({
        "planHash": "plan_abc123",
        "changes": [
            { "kind": "function", "target": "sales_chart", "action": "create", "destructive": false, "detail": "v1" },
            { "kind": "mcp_server", "target": "reports", "action": "update", "destructive": false, "detail": "code_mode=true" },
            { "kind": "mcp_tool", "target": "reports.old_tool", "action": "delete", "destructive": true, "detail": "removed from manifest" }
        ]
    });
    let rendered = render_plan_ascii(&plan);
    assert!(rendered.is_ascii(), "rendered plan must be strict ASCII");
    let expected = "\
Slice Cloud Deploy Plan (plan_abc123)

Functions:
  + sales_chart - v1

MCP Servers:
  ~ reports - code_mode=true

MCP Tools:
  - reports.old_tool [DESTRUCTIVE] - removed from manifest

Summary: 1 to create, 1 to update, 1 to delete (1 destructive)
";
    assert_eq!(rendered, expected);
}

#[test]
fn wave3_mcp_management_plan_apply_keys_and_remote_fn_invoke_runs() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = unique_temp_dir("all");
    let cfg_dir = dir.join("cfg");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();

    let fn_path = dir.join("src").join("echo.ts");
    fs::write(
        &fn_path,
        "export default function echo(input: { msg: string }) { return { echoed: input.msg }; }\n",
    )
    .unwrap();
    let manifest_path = dir.join("slice.toml");
    fs::write(
        &manifest_path,
        format!(
            "[cloud.functions.echo]\nentry = \"{}\"\n\n[cloud.mcp.reports]\ndescription = \"Reports\"\ncode_mode = true\n\n[cloud.mcp.reports.tools.echo]\nfunction = \"echo\"\n",
            fn_path.display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();

    // (plan_destructive, plan_stale, fn_invoke_ok)
    let flags = Arc::new(Mutex::new((false, false, true)));
    let flags_srv = Arc::clone(&flags);

    let srv = MockServer::start(move |method, path, body, _headers| {
        let fl = *flags_srv.lock().unwrap();
        match (method, path) {
            ("GET", "/v1/manage/mcp/servers") => (
                200,
                vec![],
                json!({ "servers": [{ "id": "mcp_1", "name": "reports", "codeMode": true, "tools": [] }] }).to_string(),
            ),
            ("GET", "/v1/manage/mcp/servers/reports") | ("GET", "/v1/manage/mcp/servers/mcp_1") => (
                200,
                vec![],
                json!({ "id": "mcp_1", "name": "reports", "codeMode": true, "tools": [] }).to_string(),
            ),
            ("POST", "/v1/manage/mcp/servers") => (
                201,
                vec![],
                json!({ "id": "mcp_new", "name": "reports", "url": "https://api.slicevm.com/mcp/mcp_new" }).to_string(),
            ),
            ("POST", "/v1/manage/mcp/servers/reports") => (
                200,
                vec![],
                json!({ "id": "mcp_1", "name": "reports", "updated": true, "echo": serde_json::from_str::<Value>(body).unwrap_or(Value::Null) }).to_string(),
            ),
            ("DELETE", "/v1/manage/mcp/servers/reports") => (204, vec![], String::new()),
            ("POST", "/v1/manage/bundles") => (
                201,
                vec![],
                json!({ "digest": "sha256:abc", "bytes": body.len() }).to_string(),
            ),
            ("POST", "/v1/manage/plan") => {
                let change = if fl.0 {
                    json!({ "kind": "mcp_tool", "target": "reports.old", "action": "delete", "destructive": true, "detail": "removed" })
                } else {
                    json!({ "kind": "mcp_server", "target": "reports", "action": "create", "destructive": false, "detail": "new server" })
                };
                (
                    200,
                    vec![],
                    json!({ "planHash": "plan_h1", "changes": [change] }).to_string(),
                )
            }
            ("POST", "/v1/manage/apply") => {
                if fl.1 {
                    (
                        409,
                        vec![],
                        json!({ "error": { "code": "plan_stale", "message": "plan is stale" } })
                            .to_string(),
                    )
                } else {
                    (200, vec![], json!({ "applied": true }).to_string())
                }
            }
            ("GET", "/v1/manage/keys") => (
                200,
                vec![],
                json!({ "keys": [{ "name": "ci", "start": "slice_live_abc", "scopes": ["functions:write"] }] }).to_string(),
            ),
            ("POST", "/v1/manage/keys") => (
                201,
                vec![],
                json!({ "id": "key_1", "name": "ci", "secret": "slice_live_secret_once" }).to_string(),
            ),
            ("POST", "/v1/manage/keys/key_1/revoke") => {
                (200, vec![], json!({ "revoked": true }).to_string())
            }
            ("POST", "/v1/functions/echo/invoke") => {
                if fl.2 {
                    (
                        200,
                        vec![],
                        json!({ "ok": true, "result": { "echoed": "hi" }, "logs": [], "runId": "run_1", "durationMs": 1.2 }).to_string(),
                    )
                } else {
                    (
                        200,
                        vec![],
                        json!({ "ok": false, "error": "boom", "logs": [], "runId": "run_2", "durationMs": 0.5 }).to_string(),
                    )
                }
            }
            ("GET", "/v1/functions/echo/runs?limit=5") => (
                200,
                vec![],
                json!({ "runs": [{ "runId": "run_1", "version": 1, "status": "ok", "durationMs": 1.2, "createdAt": "2026-12-06T00:00:00Z" }] }).to_string(),
            ),
            _ => (
                404,
                vec![],
                json!({ "error": { "code": "not_found", "message": path } }).to_string(),
            ),
        }
    });

    let _store = setup_profile(&cfg_dir, &srv.base_url);
    unsafe {
        std::env::set_var("SLICE_CONFIG_DIR", &cfg_dir);
        std::env::set_var("SLICE_API_URL", &srv.base_url);
    }

    let global = GlobalCloudFlags::default();
    let mode_json_yes = OutputMode::from_parts(true, true, false, false, false, false, true);
    let mode_noninteractive = OutputMode::from_parts(true, false, true, false, false, false, true);

    // #276: MCP list / show (by name and by id) / create / update / delete.
    cmd_mcp(&["list".into()], &global, &mode_json_yes).expect("mcp list");
    cmd_mcp(&["show".into(), "reports".into()], &global, &mode_json_yes).expect("mcp show name");
    cmd_mcp(&["show".into(), "mcp_1".into()], &global, &mode_json_yes).expect("mcp show id");
    cmd_mcp(
        &[
            "create".into(),
            "reports".into(),
            "--description".into(),
            "Desc".into(),
            "--code-mode".into(),
        ],
        &global,
        &mode_json_yes,
    )
    .expect("mcp create");
    cmd_mcp(
        &[
            "update".into(),
            "reports".into(),
            "--code-mode".into(),
            "off".into(),
            "--add-tool".into(),
            "echo:echo_tool".into(),
        ],
        &global,
        &mode_json_yes,
    )
    .expect("mcp update");

    // Delete without --yes in non-interactive -> exit 2; with --yes succeeds.
    let err = cmd_mcp(
        &["delete".into(), "reports".into()],
        &global,
        &mode_noninteractive,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::UsageOrConfirm);
    cmd_mcp(
        &["delete".into(), "reports".into()],
        &global,
        &mode_json_yes,
    )
    .expect("mcp delete");

    // #276: Declarative plan/apply.
    cmd_deploy(
        &["--manifest".into(), manifest_path.display().to_string()],
        &global,
        &mode_json_yes,
    )
    .expect("declarative apply");

    // Destructive plan requires --yes in non-interactive mode.
    flags.lock().unwrap().0 = true;
    let err = cmd_deploy(
        &["--manifest".into(), manifest_path.display().to_string()],
        &global,
        &mode_noninteractive,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::UsageOrConfirm);

    // Stale plan (409) -> ExitCode::Conflict.
    flags.lock().unwrap().1 = true;
    let err = cmd_deploy(
        &[
            "--manifest".into(),
            manifest_path.display().to_string(),
            "--prune".into(),
        ],
        &global,
        &mode_json_yes,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Conflict);

    // #278: keys list, create (presets + wildcard guard), revoke.
    cmd_keys(&["list".into()], &global, &mode_json_yes).expect("keys list");
    let err = cmd_keys(
        &[
            "create".into(),
            "admin".into(),
            "--scopes".into(),
            "*".into(),
        ],
        &global,
        &mode_json_yes,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::UsageOrConfirm);
    unsafe {
        std::env::set_var("SLICE_API_KEY", "slice_live_full_access_key");
    }
    cmd_keys(
        &[
            "create".into(),
            "admin".into(),
            "--scopes".into(),
            "*".into(),
            "--allow-full-access".into(),
        ],
        &global,
        &mode_json_yes,
    )
    .expect("wildcard with --allow-full-access under SLICE_API_KEY");
    unsafe {
        std::env::remove_var("SLICE_API_KEY");
    }
    cmd_keys(
        &[
            "create".into(),
            "ci".into(),
            "--deploy".into(),
            "--expires-days".into(),
            "30".into(),
        ],
        &global,
        &mode_json_yes,
    )
    .expect("keys create --deploy");

    let err = cmd_keys(
        &["revoke".into(), "key_1".into()],
        &global,
        &mode_noninteractive,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::UsageOrConfirm);
    cmd_keys(&["revoke".into(), "key_1".into()], &global, &mode_json_yes).expect("keys revoke");

    // #278: remote fn invoke & fn runs.
    cmd_fn(
        &[
            "invoke".into(),
            "echo".into(),
            "--input".into(),
            r#"{"msg":"hi"}"#.into(),
        ],
        &global,
        &mode_json_yes,
    )
    .expect("remote fn invoke ok");
    flags.lock().unwrap().2 = false;
    let err = cmd_fn(
        &[
            "invoke".into(),
            "echo".into(),
            "--input".into(),
            r#"{"msg":"hi"}"#.into(),
        ],
        &global,
        &mode_json_yes,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Unexpected);
    cmd_fn(
        &["runs".into(), "echo".into(), "--limit".into(), "5".into()],
        &global,
        &mode_json_yes,
    )
    .expect("fn runs");

    assert!(!srv.requests.lock().unwrap().is_empty());

    unsafe {
        std::env::remove_var("SLICE_CONFIG_DIR");
        std::env::remove_var("SLICE_API_URL");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wave3_mcp_proxy_handles_json_sse_session_batch_init_queue_and_401_refresh() {
    let dir = unique_temp_dir("proxy");
    let failed_once = Arc::new(Mutex::new(false));
    let failed_srv = Arc::clone(&failed_once);

    let srv = MockServer::start(move |method, path, body, headers| match (method, path) {
        ("GET", "/.well-known/oauth-authorization-server") => (
            200,
            vec![],
            json!({
                "authorization_endpoint": "/oauth/authorize",
                "token_endpoint": "/oauth/token"
            })
            .to_string(),
        ),
        ("POST", "/oauth/token") => (
            200,
            vec![],
            json!({
                "token_type": "Bearer",
                "access_token": "slice_live_refreshed_tok",
                "expires_in": 3600,
                "refresh_token": "slice_ref_new"
            })
            .to_string(),
        ),
        ("POST", "/mcp/reports") => {
            let auth_hdr = headers.get("authorization").cloned().unwrap_or_default();
            let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let m = parsed["method"].as_str().unwrap_or("");
            let id = parsed["id"].clone();

            if m == "initialize" {
                return (
                    200,
                    vec![("Mcp-Session-Id".to_string(), "sess_42".to_string())],
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "protocolVersion": "2024-11-05" } }).to_string(),
                );
            }
            if m == "tools/list" {
                // Force a single 401 on the old token to test transparent refresh + retry.
                let mut f = failed_srv.lock().unwrap();
                if !*f && auth_hdr.contains("slice_live_w3_tok") {
                    *f = true;
                    return (
                        401,
                        vec![],
                        json!({ "error": { "code": "unauthorized", "message": "expired" } })
                            .to_string(),
                    );
                }
                // Return SSE reply.
                let sse = format!(
                    "event: message\ndata: {}\n\n",
                    json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": [{ "name": "sales_chart" }], "session": headers.get("mcp-session-id") } })
                );
                return (
                    200,
                    vec![("Content-Type".to_string(), "text/event-stream".to_string())],
                    sse,
                );
            }
            (
                200,
                vec![],
                json!({ "jsonrpc": "2.0", "id": id, "result": { "ok": true, "session": headers.get("mcp-session-id") } }).to_string(),
            )
        }
        _ => (404, vec![], "{}".to_string()),
    });

    let store = setup_profile(&dir, &srv.base_url);
    let cfg = HttpClientConfig {
        base_url: srv.base_url.clone(),
        connect_timeout: Duration::from_secs(5),
        request_timeout: Duration::from_secs(10),
        max_attempts: 1,
        retry_base_delay: Duration::from_millis(10),
        ssl_cert_file: None,
        https_proxy: None,
        no_proxy: None,
        trace_enabled: false,
        cli_version: "0.15.5".to_string(),
    };
    let client = CloudHttpClient::new(cfg).unwrap().with_store(store.clone());
    let mut auth = ResolvedAuth::Profile {
        profile_name: "default".to_string(),
        creds: store
            .load_credentials()
            .unwrap()
            .unwrap()
            .profiles
            .remove("default")
            .unwrap(),
    };

    // Send a queued message BEFORE initialize, then initialize, then a JSON-RPC batch!
    let stdin_data = concat!(
        r#"{"jsonrpc":"2.0","id":99,"method":"ping"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
        "\n",
        r#"[{"jsonrpc":"2.0","id":2,"method":"tools/list"},{"jsonrpc":"2.0","id":3,"method":"ping"}]"#,
        "\n"
    );
    let mut out = Vec::new();
    run_mcp_stdio_proxy(
        &client,
        &store,
        &mut auth,
        "reports",
        Cursor::new(stdin_data.as_bytes()),
        &mut out,
    )
    .expect("proxy run");

    let out_str = String::from_utf8(out).unwrap();
    let lines: Vec<Value> = out_str
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4, "expected 4 JSON-RPC responses: {:?}", lines);
    // Order: initialize (1), queued ping (99), batch tools/list (2, via SSE + 401 refresh), batch ping (3).
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[1]["id"], 99);
    assert_eq!(lines[1]["result"]["session"], "sess_42");
    assert_eq!(lines[2]["id"], 2);
    assert_eq!(lines[2]["result"]["tools"][0]["name"], "sales_chart");
    assert_eq!(lines[2]["result"]["session"], "sess_42");
    assert_eq!(lines[3]["id"], 3);
    assert_eq!(lines[3]["result"]["session"], "sess_42");

    let _ = fs::remove_dir_all(&dir);
}
