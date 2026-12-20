use serde_json::{Value, json};
use slice_cas::bundle_function_entry_to_source;
use slice_cloud::auth::{
    discover_oauth_metadata, pkce_s256_challenge, run_device_flow, run_loopback_pkce_flow,
};
use slice_cloud::cli::{ExitCode, GlobalCloudFlags, OutputMode};
use slice_cloud::credentials::{CredentialStore, CredentialsFile, ProfileCredentials};
use slice_cloud::deploy::{cmd_deploy, cmd_fn, sha256_bundle_digest};
use slice_cloud::function::{
    infer_input_schema_from_source, invoke_function_local, rewrite_cloud_function_export,
};
use slice_cloud::http::{CloudHttpClient, HttpClientConfig};
use slice_cloud::manifest::{CloudFunctionConfig, CloudManifest};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "slice_cloud_w2_{}_{}_{}",
        prefix,
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

type RecordedRequest = (String, String, String, BTreeMap<String, String>);

/// Minimal HTTP/1.1 mock server for testing OAuth and deploy flows over `http://127.0.0.1`.
struct MockHttpServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl MockHttpServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str, &str, &BTreeMap<String, String>) -> (u16, String) + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let port = listener.local_addr().expect("local addr").port();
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

                let (status, resp_body) = handler(&method, &path, &body, &headers);
                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    204 => "No Content",
                    400 => "Bad Request",
                    401 => "Unauthorized",
                    409 => "Conflict",
                    413 => "Payload Too Large",
                    _ => "Error",
                };
                let resp = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    reason,
                    resp_body.len(),
                    resp_body
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        });

        Self {
            base_url: format!("http://127.0.0.1:{}", port),
            requests,
        }
    }
}

fn mock_client(base_url: &str) -> CloudHttpClient {
    let cfg = HttpClientConfig {
        base_url: base_url.to_string(),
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
    CloudHttpClient::new(cfg).expect("client")
}

// =========================================================================
// #273: Manifest parsing & runtime compatibility
// =========================================================================

#[test]
fn manifest_parses_cloud_sections_quoted_segments_and_runtime_ignores_them() {
    let toml_src = r#"
[package]
name = "demo-cloud"
version = "0.1.0"
entrypoint = "./src/sales_chart.ts"

[limits]
fuel = 50_000_000
memory_mb = 64

[cloud]
account = "acc_12345"

[cloud.functions.sales_chart]
entry = "./src/sales_chart.ts"
description = "Sales summary"
memory_kb = 65536
fuel = 25_000_000
timeout_ms = 3000
allow_net = ["api.stripe.com"]
smoke_input = '{"region":"emea","amounts":[10,20]}'

[cloud.mcp."Support desk"]
description = "Support tools"
code_mode = true
daily_run_cap = 5000

[cloud.mcp."Support desk".tools.sales_chart]
function = "sales_chart"
description = "Run sales chart"
"#;

    // Runtime manifest parser must ignore all [cloud*] sections.
    let runtime_manifest = slice_sandbox::SliceManifest::parse_toml(toml_src);
    assert_eq!(runtime_manifest.name, "demo-cloud");

    // Cloud manifest parser must extract all sections accurately.
    let cloud = CloudManifest::parse_str(toml_src, "slice.toml").expect("cloud manifest parse");
    assert_eq!(cloud.account.as_deref(), Some("acc_12345"));
    let f = cloud.functions.get("sales_chart").expect("sales_chart fn");
    assert_eq!(f.entry, "./src/sales_chart.ts");
    assert_eq!(f.memory_kb, Some(65536));
    assert_eq!(f.fuel, Some(25_000_000));
    assert_eq!(f.timeout_ms, Some(3000));
    assert_eq!(f.allow_net, Some(vec!["api.stripe.com".to_string()]));
    assert!(f.smoke_input.is_some());

    let mcp = cloud
        .mcp_servers
        .get("Support desk")
        .expect("quoted MCP server key");
    assert_eq!(mcp.description.as_deref(), Some("Support tools"));
    assert_eq!(mcp.code_mode, Some(true));
    assert_eq!(mcp.daily_run_cap, Some(5000));
    assert!(mcp.tools.contains_key("sales_chart"));

    let mut digests = BTreeMap::new();
    digests.insert("sales_chart".to_string(), "sha256:deadbeef".to_string());
    let spec = cloud.to_spec(&digests);
    assert_eq!(
        spec["functions"]["sales_chart"]["bundleDigest"],
        "sha256:deadbeef"
    );
    assert!(spec["mcpServers"]["Support desk"].get("codeMode") == Some(&json!(true)));
    assert!(spec["mcpServers"]["Support desk"].get("runCode").is_none());
    assert!(spec["mcpServers"]["Support desk"].get("dailyRunCap") == Some(&json!(5000)));
    assert!(
        spec["mcpServers"]["Support desk"]
            .get("logInputs")
            .is_none()
    );
    assert_eq!(spec["mcpServers"]["Support desk"]["codeMode"], true);
}

#[test]
fn manifest_rejects_unknown_keys_duplicates_and_out_of_range_with_exit_7() {
    let unknown_key = "[cloud.functions.a]\nentry = \"./a.ts\"\nbogus = true\n";
    let err = CloudManifest::parse_str(unknown_key, "slice.toml").unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Validation);
    assert!(
        err.message.contains("slice.toml:3"),
        "expected file:line in '{}'",
        err.message
    );

    let dup_section =
        "[cloud.functions.a]\nentry = \"./a.ts\"\n[cloud.functions.a]\nentry = \"./b.ts\"\n";
    let err = CloudManifest::parse_str(dup_section, "slice.toml").unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Validation);

    let bad_timeout = "[cloud.functions.a]\nentry = \"./a.ts\"\ntimeout_ms = 999999\n";
    let err = CloudManifest::parse_str(bad_timeout, "slice.toml").unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Validation);

    let bad_mcp_key = "[cloud.mcp.s]\nunknown_flag = true\n";
    let err = CloudManifest::parse_str(bad_mcp_key, "slice.toml").unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Validation);
}

// =========================================================================
// #274: Function contract, local invoke & TypeScript JSON Schema parity
// =========================================================================

#[test]
fn schema_parity_fixtures_match_expected_json_schema() {
    let fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("schema");
    let mut files: Vec<PathBuf> = fs::read_dir(&fixture_dir)
        .expect("read schema fixture dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    files.sort();
    assert!(
        files.len() >= 52,
        "expected at least 52 canonical schema fixtures, found {}",
        files.len()
    );

    let mut failures = Vec::new();
    for path in files {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string();
        let raw =
            fs::read_to_string(&path).unwrap_or_else(|e| panic!("read fixture '{}': {}", name, e));
        let case: Value = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("parse fixture '{}': {}", name, e));
        let source = case["source"].as_str().expect("fixture source");
        let expected = &case["schema"];
        let actual = match infer_input_schema_from_source(source) {
            Ok(v) => v,
            Err(e) => {
                failures.push(format!("{} (err): {}", name, e));
                continue;
            }
        };
        if expected.is_null() {
            if actual.is_some() {
                failures.push(format!(
                    "{}: expected null, got {}",
                    name,
                    serde_json::to_string(&actual).unwrap()
                ));
            }
        } else if actual.as_ref() != Some(expected) {
            failures.push(format!(
                "{}:\n  expected: {}\n  actual  : {}",
                name,
                serde_json::to_string(expected).unwrap(),
                serde_json::to_string(&actual).unwrap()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} schema fixture(s) failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn function_contract_rewrite_and_local_execution() {
    // Reject two `export default` lines.
    let two_defaults = "export default () => 1;\nexport default () => 2;\n";
    let err = rewrite_cloud_function_export(two_defaults).unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Validation);

    // Do not falsely rewrite `export defaultValue`.
    let non_matching = "export const defaultValue = 42;\nexport default (x: { n: number }) => x.n + defaultValue;\n";
    let rewritten = rewrite_cloud_function_export(non_matching).expect("rewrite");
    assert!(rewritten.contains("export const defaultValue = 42;"));
    assert!(rewritten.contains("const __slice_default = "));

    let cfg = CloudFunctionConfig {
        entry: "./fn.ts".to_string(),
        description: None,
        memory_kb: Some(65536),
        fuel: Some(50_000_000),
        timeout_ms: Some(5000),
        allow_net: Some(vec![]),
        secrets: None,
        schedules: None,
        log_inputs: Some(false),
        max_in_flight: Some(10),
        smoke_input: None,
    };

    // Sync function + ctx fields.
    let sync_src = r#"
export default function(input: { a: number; b: number }, ctx: any) {
    return { sum: input.a + input.b, fnName: ctx.function, ver: ctx.version, hasReqId: typeof ctx.requestId === "string" };
}
"#;
    let res =
        invoke_function_local(sync_src, "adder", 3, r#"{"a":7,"b":5}"#, &cfg).expect("invoke sync");
    assert!(res.ok, "expected ok, err={:?}", res.error);
    let val = res.result.unwrap();
    assert_eq!(val["sum"], 12);
    assert_eq!(val["fnName"], "adder");
    assert_eq!(val["ver"], 3);
    assert_eq!(val["hasReqId"], true);

    // Async function returning undefined -> null.
    let async_undef = r#"
export default async function(_input: any) {
    await Promise.resolve();
    return undefined;
}
"#;
    let res =
        invoke_function_local(async_undef, "noop", 1, "{}", &cfg).expect("invoke async undef");
    assert!(res.ok, "expected ok, err={:?}", res.error);
    assert_eq!(res.result, Some(Value::Null));

    // Thrown error -> ok: false.
    let throwing = "export default function() { throw new Error('boom'); }\n";
    let res = invoke_function_local(throwing, "fail", 1, "{}", &cfg).expect("invoke throw");
    assert!(!res.ok);
    assert!(res.error.unwrap_or_default().contains("boom"));
}

// =========================================================================
// #275: Function-mode bundler & mock-service deploy / rollback
// =========================================================================

#[test]
fn function_bundler_inlines_local_and_npm_deps_and_rejects_conflicting_default() {
    let dir = unique_temp_dir("bundler");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("node_modules").join("tiny-math")).unwrap();

    fs::write(
        dir.join("node_modules")
            .join("tiny-math")
            .join("package.json"),
        r#"{"name":"tiny-math","main":"index.js"}"#,
    )
    .unwrap();
    fs::write(
        dir.join("node_modules").join("tiny-math").join("index.js"),
        "export function doubleIt(x) { return x * 2; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src").join("helper.ts"),
        "export function addOne(n: number): number { return n + 1; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src").join("entry.ts"),
        "import { addOne } from './helper.ts';\nimport { doubleIt } from 'tiny-math';\nexport default function(input: { n: number }) { return doubleIt(addOne(input.n)); }\n",
    )
    .unwrap();

    let bundled = bundle_function_entry_to_source(&dir.join("src").join("entry.ts"))
        .expect("bundle function");
    assert!(
        !bundled.contains("import {"),
        "bundled output must not contain import statements"
    );
    assert!(
        bundled
            .trim_end()
            .ends_with("export default __slice_entry;"),
        "bundled output must end with single trailing export default"
    );

    // Execute bundled output locally to prove end-to-end correctness.
    let cfg = CloudFunctionConfig {
        entry: "./src/entry.ts".to_string(),
        description: None,
        memory_kb: Some(65536),
        fuel: Some(50_000_000),
        timeout_ms: Some(5000),
        allow_net: Some(vec![]),
        secrets: None,
        schedules: None,
        log_inputs: Some(false),
        max_in_flight: Some(10),
        smoke_input: None,
    };
    let res =
        invoke_function_local(&bundled, "calc", 1, r#"{"n":5}"#, &cfg).expect("invoke bundled");
    assert!(res.ok, "err={:?}", res.error);
    assert_eq!(res.result, Some(json!(12)));

    // Conflicting `export default` line inside a dependency's template literal must be rejected.
    fs::write(
        dir.join("src").join("bad_dep.ts"),
        "export const sample = `\nexport default function clash() {}\n`;\n",
    )
    .unwrap();
    fs::write(
        dir.join("src").join("bad_entry.ts"),
        "import { sample } from './bad_dep.ts';\nexport default function() { return sample; }\n",
    )
    .unwrap();
    let err = bundle_function_entry_to_source(&dir.join("src").join("bad_entry.ts"));
    assert!(
        err.is_err(),
        "conflicting export default line in dep must fail"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn device_flow_handles_pending_slow_down_success_and_access_denied() {
    let polls = Arc::new(Mutex::new(0u32));
    let polls_srv = Arc::clone(&polls);

    let srv = MockHttpServer::start(move |_method, path, _body, _headers| match path {
        "/.well-known/oauth-authorization-server" => (
            200,
            json!({
                "authorization_endpoint": "/oauth/authorize",
                "token_endpoint": "/oauth/token",
                "device_authorization_endpoint": "/oauth/device",
                "revocation_endpoint": "/oauth/revoke"
            })
            .to_string(),
        ),
        "/oauth/device" => (
            200,
            json!({
                "device_code": "dev_code_1",
                "user_code": "ABCD-1234",
                "verification_uri": "https://slicevm.com/device",
                "expires_in": 60,
                "interval": 1
            })
            .to_string(),
        ),
        "/oauth/token" => {
            let mut n = polls_srv.lock().unwrap();
            *n += 1;
            if *n == 1 {
                (
                    400,
                    json!({"error": {"code": "authorization_pending", "message": "waiting"}})
                        .to_string(),
                )
            } else {
                (
                    200,
                    json!({
                        "token_type": "Bearer",
                        "access_token": "slice_live_device_tok_123",
                        "expires_in": 3600,
                        "refresh_token": "slice_ref_device_123",
                        "scope": "cli"
                    })
                    .to_string(),
                )
            }
        }
        _ => (
            404,
            json!({"error": {"code": "not_found", "message": "not found"}}).to_string(),
        ),
    });

    let client = mock_client(&srv.base_url);
    let meta = discover_oauth_metadata(&client).expect("discover meta");
    let tok = run_device_flow(&client, &meta, Duration::from_secs(15)).expect("device flow");
    assert_eq!(tok.access_token, "slice_live_device_tok_123");
    assert_eq!(*polls.lock().unwrap(), 2);

    // Also test access_denied -> ExitCode::Auth.
    let denied_srv = MockHttpServer::start(move |_m, path, _b, _h| match path {
        "/.well-known/oauth-authorization-server" => (
            200,
            json!({
                "authorization_endpoint": "/oauth/authorize",
                "token_endpoint": "/oauth/token",
                "device_authorization_endpoint": "/oauth/device"
            })
            .to_string(),
        ),
        "/oauth/device" => (
            200,
            json!({
                "device_code": "dev_denied",
                "user_code": "DENY-0000",
                "verification_uri": "https://slicevm.com/device",
                "expires_in": 60,
                "interval": 1
            })
            .to_string(),
        ),
        "/oauth/token" => (
            400,
            json!({"error": {"code": "access_denied", "message": "user denied"}}).to_string(),
        ),
        _ => (404, "{}".to_string()),
    });
    let client2 = mock_client(&denied_srv.base_url);
    let meta2 = discover_oauth_metadata(&client2).expect("meta2");
    let err = run_device_flow(&client2, &meta2, Duration::from_secs(15)).unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Auth);
    assert_eq!(err.code, "access_denied");
}

#[test]
fn loopback_pkce_flow_times_out_cleanly_when_no_callback_arrives() {
    let srv = MockHttpServer::start(|_m, path, _b, _h| match path {
        "/.well-known/oauth-authorization-server" => (
            200,
            json!({
                "authorization_endpoint": "/oauth/authorize",
                "token_endpoint": "/oauth/token"
            })
            .to_string(),
        ),
        _ => (404, "{}".to_string()),
    });
    let client = mock_client(&srv.base_url);
    let meta = discover_oauth_metadata(&client).expect("meta");
    let err = run_loopback_pkce_flow(&client, &meta, false, true, Duration::from_millis(120))
        .unwrap_err();
    assert_eq!(err.code, "oauth_timeout");
    assert_eq!(err.exit_code, ExitCode::Auth);

    // Sanity-check PKCE S256 deterministic challenge helper (RFC 7636 Appendix B test vector).
    let challenge = pkce_s256_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
    assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
}

// Serialize env-mutating tests within this binary.
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn deploy_lifecycle_unchanged_skip_conflict_quota_dry_run_and_rollback() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = unique_temp_dir("deploy");
    let cfg_dir = dir.join("config");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();

    fs::write(
        dir.join("src").join("hello.ts"),
        "export default function(input: { name: string }) { return { hi: input.name }; }\n",
    )
    .unwrap();
    let manifest_path = dir.join("slice.toml");
    fs::write(
        &manifest_path,
        format!(
            "[cloud]\naccount = \"acc_demo\"\n\n[cloud.functions.hello]\nentry = \"{}\"\nsmoke_input = '{{\"name\":\"world\"}}'\n",
            dir.join("src").join("hello.ts").display().to_string().replace('\\', "/")
        ),
    )
    .unwrap();

    let state = Arc::new(Mutex::new((0u64, String::new(), Value::Null, false, false)));
    let state_srv = Arc::clone(&state);

    let srv =
        MockHttpServer::start(move |method, path, body, _headers| {
            let mut st = state_srv.lock().unwrap();
            match (method, path) {
            ("GET", "/v1/manage/me") => (
                200,
                json!({"account": {"id": "acc_demo", "email": "dev@slicevm.com", "plan": "pro"}})
                    .to_string(),
            ),
            ("GET", "/v1/manage/functions/hello") => {
                if st.0 == 0 {
                    (
                        404,
                        json!({"error": {"code": "not_found", "message": "not found"}}).to_string(),
                    )
                } else {
                    (
                        200,
                        json!({
                            "name": "hello",
                            "activeVersion": st.0,
                            "bundleDigest": st.1,
                            "settings": st.2,
                        })
                        .to_string(),
                    )
                }
            }
            ("POST", "/v1/manage/bundles") => {
                if st.4 {
                    return (
                        413,
                        json!({"error": {"code": "bundle_too_large", "message": "quota exceeded"}})
                            .to_string(),
                    );
                }
                let digest = sha256_bundle_digest(body.as_bytes());
                (201, json!({"digest": digest, "bytes": body.len()}).to_string())
            }
            ("POST", "/v1/manage/functions/hello/versions") => {
                if st.3 {
                    return (
                        409,
                        json!({"error": {"code": "version_conflict", "message": "stale version"}})
                            .to_string(),
                    );
                }
                if let Ok(req_json) = serde_json::from_str::<Value>(body) {
                    if let Some(d) = req_json["bundleDigest"].as_str() {
                        st.1 = d.to_string();
                    }
                    st.2 = req_json["settings"].clone();
                }
                st.0 += 1;
                (
                    201,
                    json!({
                        "name": "hello",
                        "version": st.0,
                        "digest": st.1,
                    })
                    .to_string(),
                )
            }
            ("POST", "/v1/manage/functions/hello/activate") => {
                (200, json!({"name": "hello", "activeVersion": 1}).to_string())
            }
            _ => (404, json!({"error": {"code": "not_found", "message": "unknown"}}).to_string()),
        }
        });

    // Save a test profile into an isolated CredentialStore.
    let store = CredentialStore::from_dir(cfg_dir.clone());
    let mut cf = CredentialsFile {
        default: "default".to_string(),
        ..Default::default()
    };
    cf.profiles.insert(
        "default".to_string(),
        ProfileCredentials {
            api_url: srv.base_url.clone(),
            account_id: "acc_demo".to_string(),
            email: "dev@slicevm.com".to_string(),
            access_token: "slice_live_deploy_test".to_string(),
            access_expires_at: 9_999_999_999,
            refresh_token: "slice_ref_deploy_test".to_string(),
            refresh_expires_at: 9_999_999_999,
            scopes: vec!["cli".to_string()],
            created_at: 1,
            device_name: None,
        },
    );
    store.save_credentials(&cf).expect("save creds");

    // Point env at our isolated config dir + mock server.
    // SAFETY: single-threaded test mutation scoped to this test process.
    unsafe {
        std::env::set_var("SLICE_CONFIG_DIR", &cfg_dir);
        std::env::set_var("SLICE_API_URL", &srv.base_url);
        std::env::set_var("SLICE_CLOUD_ALLOW_INSECURE_HTTP", "1");
    }

    let global = GlobalCloudFlags::default();
    let mode_non_interactive = OutputMode::from_parts(true, false, true, false, false, false, true);
    let mode_yes = OutputMode::from_parts(true, true, false, false, false, false, true);

    // 1. Dry-run makes zero POST requests.
    cmd_deploy(
        &[
            "--dry-run".to_string(),
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .expect("dry-run deploy");
    assert!(
        srv.requests
            .lock()
            .unwrap()
            .iter()
            .all(|(m, _, _, _)| m == "GET"),
        "dry-run must not send mutating requests"
    );

    // 2. First deploy creates v1.
    cmd_deploy(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .expect("deploy v1");
    assert_eq!(state.lock().unwrap().0, 1);

    // 3. Second identical deploy skips upload (unchanged digest).
    let before_reqs = srv.requests.lock().unwrap().len();
    cmd_deploy(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .expect("deploy unchanged skip");
    let post_count_after = srv.requests.lock().unwrap()[before_reqs..]
        .iter()
        .filter(|(m, _, _, _)| m == "POST")
        .count();
    assert_eq!(post_count_after, 0, "unchanged digest should skip POST");

    // 4. Modify function -> 409 conflict returns ExitCode::Conflict.
    fs::write(
        dir.join("src").join("hello.ts"),
        "export default function(input: { name: string }) { return { hi: input.name + '!' }; }\n",
    )
    .unwrap();
    state.lock().unwrap().3 = true;
    let err = cmd_deploy(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Conflict);
    state.lock().unwrap().3 = false;

    // 5. 413 quota exceeded returns ExitCode::Quota.
    state.lock().unwrap().4 = true;
    let err = cmd_deploy(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::Quota);
    state.lock().unwrap().4 = false;

    // 6. Rollback without --yes in non-interactive mode exits UsageOrConfirm (2); with --yes succeeds.
    let err = cmd_fn(
        &["rollback".to_string(), "hello".to_string(), "1".to_string()],
        &global,
        &mode_non_interactive,
    )
    .unwrap_err();
    assert_eq!(err.exit_code, ExitCode::UsageOrConfirm);

    cmd_fn(
        &["rollback".to_string(), "hello".to_string(), "1".to_string()],
        &global,
        &mode_yes,
    )
    .expect("rollback with --yes");

    unsafe {
        std::env::remove_var("SLICE_CONFIG_DIR");
        std::env::remove_var("SLICE_API_URL");
        std::env::remove_var("SLICE_CLOUD_ALLOW_INSECURE_HTTP");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn issue_288_device_name_sent_on_both_oauth_flows_and_override_sanitized() {
    use slice_cloud::auth::{
        OAuthMetadata, build_loopback_authorize_url, resolve_device_name,
        run_device_flow_with_device_name, sanitize_device_name,
    };

    // Sanitization: strips non-printable ASCII and clamps to 48 characters.
    let long = format!("  my-host-\u{0007}\u{2603}-{}  ", "a".repeat(60));
    let clean = sanitize_device_name(&long).expect("sanitized");
    assert_eq!(clean.len(), 48);
    assert!(clean.bytes().all(|b| (0x20..=0x7e).contains(&b)));
    assert!(clean.starts_with("my-host--"));

    // Override takes precedence over env/hostname.
    assert_eq!(resolve_device_name(Some("ci-runner-01")), "ci-runner-01");

    // 1. Loopback authorize URL includes device_name (both default and overridden).
    let meta = OAuthMetadata {
        authorization_endpoint: "https://api.slicevm.com/oauth/authorize".to_string(),
        token_endpoint: "https://api.slicevm.com/oauth/token".to_string(),
        device_authorization_endpoint: Some("https://api.slicevm.com/oauth/device".to_string()),
        revocation_endpoint: None,
    };
    let url_default = build_loopback_authorize_url(
        &meta,
        "http://127.0.0.1:43210/callback",
        "chal",
        "st",
        false,
        &resolve_device_name(None),
    );
    assert!(
        url_default.contains("device_name="),
        "loopback URL missing device_name: {}",
        url_default
    );
    let url_override = build_loopback_authorize_url(
        &meta,
        "http://127.0.0.1:43210/callback",
        "chal",
        "st",
        true,
        "custom-laptop-42",
    );
    assert!(
        url_override.contains("device_name=custom-laptop-42"),
        "loopback URL missing overridden device_name: {}",
        url_override
    );

    // 2. Device authorization flow sends device_name in POST body (default & override).
    let srv = MockHttpServer::start(|_method, path, body, _headers| match path {
        "/oauth/device" => {
            assert!(
                body.contains("client_id=slice-cli") && body.contains("scope=cli"),
                "unexpected device init body: {}",
                body
            );
            (
                200,
                json!({
                    "device_code": "dc_288",
                    "user_code": "ABCD-1234",
                    "verification_uri": "https://slicevm.com/device",
                    "expires_in": 60,
                    "interval": 1
                })
                .to_string(),
            )
        }
        "/oauth/token" => (
            200,
            json!({
                "token_type": "Bearer",
                "access_token": "slice_live_device_288",
                "expires_in": 3600,
                "refresh_token": "slice_ref_288",
                "scope": "cli"
            })
            .to_string(),
        ),
        _ => (404, json!({"error":{"code":"not_found"}}).to_string()),
    });

    let client = mock_client(&srv.base_url);
    let dev_meta = OAuthMetadata {
        authorization_endpoint: format!("{}/oauth/authorize", srv.base_url),
        token_endpoint: format!("{}/oauth/token", srv.base_url),
        device_authorization_endpoint: Some(format!("{}/oauth/device", srv.base_url)),
        revocation_endpoint: None,
    };

    let tok = run_device_flow_with_device_name(
        &client,
        &dev_meta,
        Duration::from_secs(10),
        "workstation-alpha",
    )
    .expect("device flow");
    assert_eq!(tok.access_token, "slice_live_device_288");

    let reqs = srv.requests.lock().unwrap();
    let device_post = reqs
        .iter()
        .find(|(m, p, _, _)| m == "POST" && p == "/oauth/device")
        .expect("POST /oauth/device recorded");
    assert!(
        device_post.2.contains("device_name=workstation-alpha"),
        "expected device_name=workstation-alpha in device POST body, got: {}",
        device_post.2
    );
}

#[test]
fn issue_288_partial_apply_failure_surfaces_applied_list() {
    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("slice_issue_288_apply_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src").join("hello.ts"),
        "export default function(input: { name: string }) { return { hi: input.name }; }\n",
    )
    .unwrap();
    let manifest_path = dir.join("slice.toml");
    fs::write(
        &manifest_path,
        r#"[cloud]
account = "acc_demo"

[cloud.functions.hello]
entry = "./src/hello.ts"

[cloud.mcp.demo]
description = "Demo MCP"
"#,
    )
    .unwrap();

    let srv = MockHttpServer::start(|method, path, _body, _headers| match (method, path) {
        ("GET", "/v1/manage/me") => (
            200,
            json!({
                "account": {"id": "acc_demo", "email": "dev@slicevm.com", "plan": "pro"},
                "session": {"name": "dev-laptop"}
            })
            .to_string(),
        ),
        ("POST", "/v1/manage/bundles") => (200, json!({"ok": true}).to_string()),
        ("POST", "/v1/manage/plan") => (
            200,
            json!({
                "planHash": "ph_partial_1",
                "changes": [
                    {"action": "create", "kind": "function", "name": "hello", "destructive": false},
                    {"action": "create", "kind": "server", "name": "demo", "destructive": false}
                ]
            })
            .to_string(),
        ),
        ("POST", "/v1/manage/apply") => (
            500,
            json!({
                "error": {
                    "code": "apply_step_failed",
                    "message": "failed creating server 'demo'"
                },
                "applied": [
                    {"action": "create", "kind": "function", "name": "hello"}
                ]
            })
            .to_string(),
        ),
        _ => (404, json!({"error":{"code":"not_found"}}).to_string()),
    });

    let cfg_dir = dir.join("cfg");
    let store = CredentialStore::from_dir(cfg_dir.clone());
    let mut cf = CredentialsFile {
        default: "default".to_string(),
        ..Default::default()
    };
    cf.profiles.insert(
        "default".to_string(),
        ProfileCredentials {
            api_url: srv.base_url.clone(),
            account_id: "acc_demo".to_string(),
            email: "dev@slicevm.com".to_string(),
            access_token: "slice_live_apply_288".to_string(),
            access_expires_at: 9_999_999_999,
            refresh_token: "slice_ref_apply_288".to_string(),
            refresh_expires_at: 9_999_999_999,
            scopes: vec!["cli".to_string()],
            created_at: 1,
            device_name: Some("dev-laptop".to_string()),
        },
    );
    store.save_credentials(&cf).expect("save creds");

    unsafe {
        std::env::set_var("SLICE_CONFIG_DIR", &cfg_dir);
        std::env::set_var("SLICE_API_URL", &srv.base_url);
        std::env::set_var("SLICE_CLOUD_ALLOW_INSECURE_HTTP", "1");
    }

    let global = GlobalCloudFlags::default();
    let mode_yes = OutputMode {
        json: false,
        yes: true,
        non_interactive: true,
        stdin_tty: false,
        stdout_tty: false,
        stderr_tty: false,
        color: false,
    };

    let err = cmd_deploy(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .unwrap_err();
    assert_eq!(err.code, "apply_step_failed");
    assert_eq!(err.exit_code, ExitCode::Unexpected);
    assert!(
        err.applied.as_ref().is_some_and(|a| a.len() == 1),
        "expected applied list on CloudError, got {:?}",
        err.applied
    );
    assert!(
        err.message.contains("create function hello") && err.message.contains("slice cloud deploy"),
        "expected applied item and re-run hint in error message, got: {}",
        err.message
    );
    let json_err = err.to_json_value();
    assert_eq!(json_err["applied"].as_array().map(Vec::len), Some(1));

    unsafe {
        std::env::remove_var("SLICE_CONFIG_DIR");
        std::env::remove_var("SLICE_API_URL");
        std::env::remove_var("SLICE_CLOUD_ALLOW_INSECURE_HTTP");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn issue_294_oauth_error_shapes_401_only_refresh_and_manifest_ranges() {
    use slice_cloud::auth::{OAuthMetadata, run_device_flow_with_device_name, send_authenticated};
    use slice_cloud::credentials::ResolvedAuth;
    use slice_cloud::http::HttpRequest;
    use slice_cloud::manifest::CloudManifest;

    // 1. OAuth RFC 6749/8628 string error shape ("authorization_pending" + "error_description")
    let polls = Arc::new(Mutex::new(0usize));
    let polls_srv = Arc::clone(&polls);
    let srv = MockHttpServer::start(move |_m, path, _b, _h| match path {
        "/oauth/device" => (
            200,
            json!({
                "device_code": "dc_294",
                "user_code": "WXYZ-9999",
                "verification_uri": "https://slicevm.com/device",
                "expires_in": 60,
                "interval": 1
            })
            .to_string(),
        ),
        "/oauth/token" => {
            let mut n = polls_srv.lock().unwrap();
            *n += 1;
            if *n == 1 {
                (
                    400,
                    json!({
                        "error": "authorization_pending",
                        "error_description": "waiting for user approval"
                    })
                    .to_string(),
                )
            } else {
                (
                    200,
                    json!({
                        "token_type": "Bearer",
                        "access_token": "slice_live_rfc8628_ok",
                        "expires_in": 3600,
                        "refresh_token": "slice_ref_294",
                        "scope": "cli"
                    })
                    .to_string(),
                )
            }
        }
        "/v1/forbidden" => (
            403,
            json!({"error": {"code": "insufficient_scope", "message": "missing scope"}})
                .to_string(),
        ),
        _ => (
            404,
            json!({"error": {"code": "not_found", "message": "nope"}}).to_string(),
        ),
    });

    let client = mock_client(&srv.base_url);
    let meta = OAuthMetadata {
        authorization_endpoint: format!("{}/oauth/authorize", srv.base_url),
        token_endpoint: format!("{}/oauth/token", srv.base_url),
        device_authorization_endpoint: Some(format!("{}/oauth/device", srv.base_url)),
        revocation_endpoint: None,
    };
    let tok = run_device_flow_with_device_name(&client, &meta, Duration::from_secs(10), "devbox")
        .expect("RFC 8628 string error shape must poll and succeed");
    assert_eq!(tok.access_token, "slice_live_rfc8628_ok");
    assert_eq!(*polls.lock().unwrap(), 2);

    // 2. 403 insufficient_scope must NOT trigger OAuth refresh.
    let dir = std::env::temp_dir().join(format!("slice_issue_294_403_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let store = CredentialStore::from_dir(dir.clone());
    let mut auth = ResolvedAuth::Profile {
        profile_name: "default".to_string(),
        creds: ProfileCredentials {
            api_url: srv.base_url.clone(),
            account_id: "acc_1".to_string(),
            email: "a@b.com".to_string(),
            access_token: "slice_live_orig".to_string(),
            access_expires_at: 9_999_999_999,
            refresh_token: "slice_ref_orig".to_string(),
            refresh_expires_at: 9_999_999_999,
            scopes: vec!["cli".to_string()],
            created_at: 1,
            device_name: None,
        },
    };
    let before = srv.requests.lock().unwrap().len();
    let err = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get("/v1/forbidden"),
    )
    .unwrap_err();
    assert_eq!(err.http_status, Some(403));
    assert_eq!(err.exit_code, ExitCode::Auth);
    let reqs_after = srv.requests.lock().unwrap().len();
    assert_eq!(
        reqs_after - before,
        1,
        "403 must not trigger refresh or retry"
    );
    let _ = fs::remove_dir_all(&dir);

    // 3. Local manifest range validation (#16): memory_kb < 256, daily_run_cap > 10_000_000, bad server name.
    assert!(
        CloudManifest::parse_str(
            "[cloud.functions.f]\nentry = \"./f.ts\"\nmemory_kb = 128\n",
            "slice.toml"
        )
        .is_err()
    );
    assert!(
        CloudManifest::parse_str("[cloud.mcp.srv]\ndaily_run_cap = 10000001\n", "slice.toml")
            .is_err()
    );
    assert!(
        CloudManifest::parse_str("[cloud.mcp.\"!bad!\"]\ndescription = \"x\"\n", "slice.toml")
            .is_err()
    );
}

#[test]
fn issue_294_nested_api_shapes_schema_in_plan_proxy_resolve_and_keys_revoke_encoding() {
    use slice_cloud::keys::cmd_keys;
    use slice_cloud::mcp::{cmd_mcp, resolve_mcp_proxy_path};

    let _env_guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("slice_issue_294_e2e_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src").join("hello.ts"),
        "export default function(input: { name: string }) { return { hi: input.name }; }\n",
    )
    .unwrap();
    let manifest_path = dir.join("slice.toml");
    fs::write(
        &manifest_path,
        r#"[cloud]
account = "acc_294"

[cloud.functions.hello]
entry = "./src/hello.ts"

[cloud.mcp.reports]
description = "Reports MCP"
"#,
    )
    .unwrap();

    let srv = MockHttpServer::start(|method, path, _body, _headers| {
        match (method, path) {
        ("GET", "/v1/manage/me") => (
            200,
            json!({"account": {"id": "acc_294", "email": "dev@slicevm.com", "plan": "free"}})
                .to_string(),
        ),
        ("GET", "/v1/manage/functions/hello") => (
            200,
            json!({
                "function": {
                    "name": "hello",
                    "activeVersion": 3,
                    "settings": {
                        "memoryKb": 16384,
                        "fuel": 25000000,
                        "timeoutMs": 5000,
                        "maxInFlight": 2,
                        "allowNet": [],
                        "logInputs": false
                    }
                },
                "bundle": {"digest": "sha256:olddigest", "bytes": 100}
            })
            .to_string(),
        ),
        ("POST", "/v1/manage/bundles") => (200, json!({"ok": true}).to_string()),
        ("POST", "/v1/manage/functions/hello/versions") => (
            200,
            json!({"function": {"activeVersion": 4}}).to_string(),
        ),
        ("POST", "/v1/manage/plan") => (
            200,
            json!({"planHash": "ph_294", "changes": []}).to_string(),
        ),
        ("GET", "/v1/manage/mcp/servers") => (
            200,
            json!({
                "servers": [
                    {"id": "srv_abc123", "name": "reports", "toolCount": 2, "codeMode": true, "url": "https://api.slicevm.com/mcp/srv_abc123"}
                ]
            })
            .to_string(),
        ),
        ("GET", "/v1/manage/mcp/servers/reports") => (
            200,
            json!({
                "server": {"id": "srv_abc123", "name": "reports", "url": "https://api.slicevm.com/mcp/srv_abc123", "codeMode": true},
                "tools": [{"toolName": "say_hi", "function": "hello"}]
            })
            .to_string(),
        ),
        ("POST", "/v1/manage/keys/Slice%20CLI%20on%20devbox/revoke") => {
            (200, json!({"revoked": true}).to_string())
        }
        _ => (404, json!({"error": {"code": "not_found", "message": "not found"}}).to_string()),
    }
    });

    let cfg_dir = dir.join("cfg");
    let store = CredentialStore::from_dir(cfg_dir.clone());
    let mut cf = CredentialsFile {
        default: "default".to_string(),
        ..Default::default()
    };
    cf.profiles.insert(
        "default".to_string(),
        ProfileCredentials {
            api_url: srv.base_url.clone(),
            account_id: "acc_294".to_string(),
            email: "dev@slicevm.com".to_string(),
            access_token: "slice_live_294".to_string(),
            access_expires_at: 9_999_999_999,
            refresh_token: "slice_ref_294".to_string(),
            refresh_expires_at: 9_999_999_999,
            scopes: vec!["cli".to_string()],
            created_at: 1,
            device_name: Some("devbox".to_string()),
        },
    );
    store.save_credentials(&cf).expect("save creds");

    unsafe {
        std::env::set_var("SLICE_CONFIG_DIR", &cfg_dir);
        std::env::set_var("SLICE_API_URL", &srv.base_url);
        std::env::set_var("SLICE_CLOUD_ALLOW_INSECURE_HTTP", "1");
    }

    let global = GlobalCloudFlags::default();
    let mode_yes = OutputMode {
        json: false,
        yes: true,
        non_interactive: true,
        stdin_tty: false,
        stdout_tty: false,
        stderr_tty: false,
        color: false,
    };

    // 1. Single-function deploy reads nested activeVersion=3 -> sends expectVersion=3 & Idempotency-Key without sha256:
    cmd_deploy(
        &[
            "hello".to_string(),
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .expect("single-fn deploy");

    // 2. Plan/apply sends schema and omits unset MCP server settings.
    cmd_deploy(
        &[
            "--dry-run".to_string(),
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode_yes,
    )
    .expect("plan dry-run");

    // 3. mcp list/show & mcp proxy path resolution (name -> id, default -> /mcp).
    cmd_mcp(&["list".to_string()], &global, &mode_yes).expect("mcp list");
    cmd_mcp(
        &["show".to_string(), "reports".to_string()],
        &global,
        &mode_yes,
    )
    .expect("mcp show");
    let client = mock_client(&srv.base_url);
    let mut auth = slice_cloud::credentials::ResolvedAuth::ApiKey {
        token: "slice_live_294".to_string(),
    };
    assert_eq!(
        resolve_mcp_proxy_path(&client, &store, &mut auth, "default"),
        "/mcp"
    );
    assert_eq!(
        resolve_mcp_proxy_path(&client, &store, &mut auth, "reports"),
        "/mcp/srv_abc123"
    );

    // 4. keys revoke with spaces URL-encodes the path cleanly.
    cmd_keys(
        &["revoke".to_string(), "Slice CLI on devbox".to_string()],
        &global,
        &mode_yes,
    )
    .expect("keys revoke with spaces");

    // 5. keys create --allow-full-access under CLI login fails locally before hitting server.
    let full_err = cmd_keys(
        &[
            "create".to_string(),
            "admin".to_string(),
            "--scopes".to_string(),
            "*".to_string(),
            "--allow-full-access".to_string(),
        ],
        &global,
        &mode_yes,
    )
    .unwrap_err();
    assert_eq!(full_err.code, "full_access_requires_api_key");

    // Verify recorded requests
    let reqs = srv.requests.lock().unwrap();
    let ver_post = reqs
        .iter()
        .find(|(m, p, _, _)| m == "POST" && p == "/v1/manage/functions/hello/versions")
        .expect("version POST");
    let ver_body: Value = serde_json::from_str(&ver_post.2).unwrap();
    assert_eq!(ver_body["expectVersion"], 3);

    let bundle_post = reqs
        .iter()
        .find(|(m, p, _, _)| m == "POST" && p == "/v1/manage/bundles")
        .expect("bundle POST");
    let idem = bundle_post
        .3
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("idempotency-key"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    assert!(
        !idem.starts_with("sha256:") && idem.len() == 64,
        "expected raw 64-hex Idempotency-Key without sha256: prefix, got: {}",
        idem
    );

    let plan_post = reqs
        .iter()
        .find(|(m, p, _, _)| m == "POST" && p == "/v1/manage/plan")
        .expect("plan POST");
    let plan_body: Value = serde_json::from_str(&plan_post.2).unwrap();
    assert_eq!(
        plan_body["spec"]["functions"]["hello"]["schema"]["properties"]["name"]["type"],
        "string"
    );
    let srv_spec = &plan_body["spec"]["mcpServers"]["reports"];
    assert!(srv_spec.get("runCode").is_none());
    assert!(srv_spec.get("codeMode").is_none());
    assert!(srv_spec.get("dailyRunCap").is_none());
    assert!(srv_spec.get("logInputs").is_none());
    assert_eq!(
        plan_body["spec"]["functions"]["hello"]["settings"],
        json!({})
    );

    unsafe {
        std::env::remove_var("SLICE_CONFIG_DIR");
        std::env::remove_var("SLICE_API_URL");
        std::env::remove_var("SLICE_CLOUD_ALLOW_INSECURE_HTTP");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn issue_301_unset_function_settings_omitted_from_plan_spec() {
    let toml_src = r#"
[cloud.functions.sales_chart]
entry = "./src/sales_chart.ts"
description = "Summarize quarterly sales"
timeout_ms = 5000
smoke_input = '{"region":"emea","amounts":[10,20]}'

[cloud.functions.bare]
entry = "./src/bare.ts"
"#;
    let manifest = CloudManifest::parse_str(toml_src, "slice.toml").expect("parse");
    let spec = manifest.to_spec(&BTreeMap::new());

    assert_eq!(
        spec["functions"]["sales_chart"]["settings"],
        json!({ "timeoutMs": 5000 })
    );
    assert_eq!(spec["functions"]["bare"]["settings"], json!({}));

    let bare = manifest.functions.get("bare").expect("bare fn");
    assert_eq!(bare.memory_kb, None);
    assert_eq!(bare.fuel, None);
    assert_eq!(bare.timeout_ms, None);
    assert_eq!(bare.max_in_flight, None);
    assert_eq!(bare.allow_net, None);
    assert_eq!(bare.log_inputs, None);
    assert_eq!(bare.effective_memory_kb(), 16_384);
    assert_eq!(bare.effective_fuel(), 25_000_000);
    assert_eq!(bare.effective_timeout_ms(), 5_000);
    assert!(bare.effective_allow_net().is_empty());
}
