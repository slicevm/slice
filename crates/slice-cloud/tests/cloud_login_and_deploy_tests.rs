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
    assert_eq!(f.memory_kb, 65536);
    assert_eq!(f.fuel, 25_000_000);
    assert_eq!(f.timeout_ms, 3000);
    assert_eq!(f.allow_net, vec!["api.stripe.com".to_string()]);
    assert!(f.smoke_input.is_some());

    let mcp = cloud
        .mcp_servers
        .get("Support desk")
        .expect("quoted MCP server key");
    assert_eq!(mcp.description.as_deref(), Some("Support tools"));
    assert!(mcp.code_mode);
    assert_eq!(mcp.daily_run_cap, 5000);
    assert!(mcp.tools.contains_key("sales_chart"));

    let mut digests = BTreeMap::new();
    digests.insert("sales_chart".to_string(), "sha256:deadbeef".to_string());
    let spec = cloud.to_spec(&digests);
    assert_eq!(
        spec["functions"]["sales_chart"]["bundleDigest"],
        "sha256:deadbeef"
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
    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("schema")
        .join("parity_cases.json");
    let raw = fs::read_to_string(&fixture_path).expect("read parity_cases.json");
    let cases: Vec<Value> = serde_json::from_str(&raw).expect("parse parity_cases.json");
    assert!(cases.len() >= 8);

    for case in cases {
        let name = case["name"].as_str().unwrap();
        let source = case["source"].as_str().unwrap();
        let expected = &case["expected"];
        let actual = infer_input_schema_from_source(source)
            .unwrap_or_else(|e| panic!("fixture '{}' failed: {}", name, e));
        if expected.is_null() {
            assert!(
                actual.is_none(),
                "fixture '{}': expected None, got {:?}",
                name,
                actual
            );
        } else {
            assert_eq!(
                actual.as_ref(),
                Some(expected),
                "fixture '{}' schema mismatch",
                name
            );
        }
    }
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
        memory_kb: 65536,
        fuel: 50_000_000,
        timeout_ms: 5000,
        allow_net: vec![],
        log_inputs: false,
        max_in_flight: 10,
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
        memory_kb: 65536,
        fuel: 50_000_000,
        timeout_ms: 5000,
        allow_net: vec![],
        log_inputs: false,
        max_in_flight: 10,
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

#[test]
fn deploy_lifecycle_unchanged_skip_conflict_quota_dry_run_and_rollback() {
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
