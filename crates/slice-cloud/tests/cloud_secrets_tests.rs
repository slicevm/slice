use serde_json::{Value, json};
use slice_cloud::cli::{GlobalCloudFlags, OutputMode};
use slice_cloud::manifest::CloudManifest;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const TEST_PUB_B64: &str = "z-Xzzt6eH0MrdbqL_sl_qW56wBPWZf23GxKcWhawkWA";
const TEST_KEY_ID: &str = "a0511353084cb181";
const TEST_ACCOUNT_ID: &str = "acc_aaaaaaaaaaaaaaaa";

fn read_http_request(stream: &mut std::net::TcpStream) -> (String, String, String) {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let mut header_end = None;
    let mut content_len = 0usize;
    loop {
        let n = stream.read(&mut tmp).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        if header_end.is_none()
            && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
        {
            header_end = Some(pos + 4);
            let hdr_str = String::from_utf8_lossy(&buf[..pos]);
            for line in hdr_str.lines() {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("content-length")
                {
                    content_len = v.trim().parse::<usize>().unwrap_or(0);
                }
            }
        }
        if let Some(he) = header_end
            && buf.len() >= he + content_len
        {
            break;
        }
    }
    let he = header_end.unwrap_or(buf.len());
    let hdr_str = String::from_utf8_lossy(&buf[..he]).to_string();
    let first = hdr_str.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let body = String::from_utf8_lossy(&buf[he..buf.len().min(he + content_len)]).to_string();
    (method, path, body)
}

fn write_json_response(stream: &mut std::net::TcpStream, status: u16, reason: &str, body: &Value) {
    let bytes = serde_json::to_vec(body).unwrap();
    let resp = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        reason,
        bytes.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.write_all(&bytes);
    let _ = stream.flush();
}

#[test]
fn test_issue_335_manifest_secrets_parsing_and_settings_merge() {
    let toml_src = r#"
[cloud.functions.summarize]
entry = "./src/summarize.ts"
allow_net = ["api.openai.com"]
secrets = ["OPENAI_API_KEY"]

[cloud.functions.clear_bindings]
entry = "./src/clear.ts"
secrets = []

[cloud.functions.keep_bindings]
entry = "./src/keep.ts"

[cloud.secrets.OPENAI_API_KEY]
hosts = ["api.openai.com"]
mode = "egress"
"#;
    let m = CloudManifest::parse_str(toml_src, "slice.toml").expect("valid manifest");
    let s1 = m.functions["summarize"].to_settings_json();
    assert_eq!(s1["secrets"], json!(["OPENAI_API_KEY"]));
    assert_eq!(s1["allowNet"], json!(["api.openai.com"]));

    let s2 = m.functions["clear_bindings"].to_settings_json();
    assert_eq!(s2["secrets"], json!([]));

    let s3 = m.functions["keep_bindings"].to_settings_json();
    assert!(s3.get("secrets").is_none());

    let sec = &m.secrets["OPENAI_API_KEY"];
    assert_eq!(sec.hosts, Some(vec!["api.openai.com".to_string()]));
    assert_eq!(sec.mode.as_deref(), Some("egress"));

    // Storing a plaintext value in slice.toml must fail closed.
    let bad_toml = r#"
[cloud.secrets.OPENAI_API_KEY]
hosts = ["api.openai.com"]
value = "sk-never-commit-this"
"#;
    let err = CloudManifest::parse_str(bad_toml, "slice.toml").expect_err("value must be rejected");
    assert!(err.message.contains("must never be stored in slice.toml"));
}

#[test]
fn test_issue_335_secrets_set_rotate_stale_key_delete_and_plan_warnings() {
    // Serialize env mutation in this single test.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);

    let srv = std::thread::spawn(move || {
        let mut stale_returned = false;
        // Handle 11 requests across set (with stale_key retry), rotate, list, delete 409, delete --force, plan (GET secrets + POST plan)
        for _ in 0..11 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let (method, path, body) = read_http_request(&mut stream);
            rec_clone
                .lock()
                .unwrap()
                .push((method.clone(), path.clone(), body.clone()));

            match (method.as_str(), path.as_str()) {
                ("GET", "/v1/manage/secrets/public-key") => {
                    write_json_response(
                        &mut stream,
                        200,
                        "OK",
                        &json!({
                            "keyId": TEST_KEY_ID,
                            "publicKey": TEST_PUB_B64,
                            "accountId": TEST_ACCOUNT_ID,
                            "algorithm": "x25519-hkdf-sha256-aes256gcm",
                            "aad": "slice-secret-v1|<accountId>|<NAME>"
                        }),
                    );
                }
                ("POST", "/v1/manage/secrets/OPENAI_API_KEY") => {
                    if !stale_returned {
                        stale_returned = true;
                        write_json_response(
                            &mut stream,
                            409,
                            "Conflict",
                            &json!({
                                "error": {
                                    "code": "stale_key",
                                    "message": "public key rotated; re-fetch and reseal"
                                }
                            }),
                        );
                    } else {
                        write_json_response(
                            &mut stream,
                            201,
                            "Created",
                            &json!({
                                "created": true,
                                "secret": {
                                    "name": "OPENAI_API_KEY",
                                    "hosts": ["api.openai.com"],
                                    "mode": "egress"
                                }
                            }),
                        );
                    }
                }
                ("GET", "/v1/manage/secrets") => {
                    write_json_response(
                        &mut stream,
                        200,
                        "OK",
                        &json!({
                            "secrets": [{
                                "name": "OPENAI_API_KEY",
                                "hosts": ["api.openai.com"],
                                "mode": "egress",
                                "usedBy": ["summarize"],
                                "lastUsedAt": "2026-12-18T00:00:00Z"
                            }],
                            "limit": 25,
                            "enabled": true
                        }),
                    );
                }
                ("DELETE", "/v1/manage/secrets/OPENAI_API_KEY") => {
                    write_json_response(
                        &mut stream,
                        409,
                        "Conflict",
                        &json!({
                            "error": {
                                "code": "in_use",
                                "message": "secret is bound to active functions",
                                "usedBy": ["summarize", "chat"]
                            }
                        }),
                    );
                }
                ("DELETE", "/v1/manage/secrets/OPENAI_API_KEY?force=1") => {
                    write_json_response(&mut stream, 200, "OK", &json!({ "deleted": true }));
                }
                ("POST", "/v1/manage/plan") => {
                    write_json_response(
                        &mut stream,
                        400,
                        "Bad Request",
                        &json!({
                            "error": {
                                "code": "unknown_secret",
                                "message": "no secret named MISSING_KEY; add it first (console Secrets, or slice cloud secrets set MISSING_KEY)"
                            }
                        }),
                    );
                }
                _ => {
                    write_json_response(
                        &mut stream,
                        404,
                        "Not Found",
                        &json!({ "error": { "code": "not_found", "message": "not found" } }),
                    );
                }
            }
        }
    });

    let tmp_dir = std::env::temp_dir().join(format!("slice_cloud_335_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let dotenv_path = tmp_dir.join(".env");
    std::fs::write(&dotenv_path, "OPENAI_API_KEY=sk-secret-never-echo-999\n").unwrap();

    // Point slice-cloud at our local mock server via SLICE_API_URL + SLICE_API_KEY.
    // Note: Slice Cloud HTTP client permits http://127.0.0.1 for local tests.
    let api_url = format!("http://127.0.0.1:{}", port);
    unsafe {
        std::env::set_var("SLICE_API_URL", &api_url);
        std::env::set_var("SLICE_API_KEY", "slice_live_test_token_335");
    }

    let global = GlobalCloudFlags::default();
    let mode = OutputMode::from_parts(false, true, true, false, false, false, true);

    // 1. `set` with --from-dotenv + --host: triggers 409 stale_key -> retries -> succeeds with `envelope` and NO `value`.
    slice_cloud::secrets::cmd_secrets(
        &[
            "set".to_string(),
            "OPENAI_API_KEY".to_string(),
            "--host".to_string(),
            "api.openai.com".to_string(),
            "--from-dotenv".to_string(),
            dotenv_path.display().to_string(),
        ],
        &global,
        &mode,
    )
    .expect("set with stale_key retry should succeed");

    // 2. Rotate without --host or --mode: payload must omit `hosts` and `mode`.
    slice_cloud::secrets::cmd_secrets(
        &[
            "set".to_string(),
            "OPENAI_API_KEY".to_string(),
            "--from-dotenv".to_string(),
            dotenv_path.display().to_string(),
        ],
        &global,
        &mode,
    )
    .expect("rotate without hosts/mode should succeed");

    // 3. `list` succeeds.
    slice_cloud::secrets::cmd_secrets(&["list".to_string()], &global, &mode)
        .expect("list should succeed");

    // 4. `delete` without --force returns 409 in_use with function names in message.
    let del_err = slice_cloud::secrets::cmd_secrets(
        &["delete".to_string(), "OPENAI_API_KEY".to_string()],
        &global,
        &mode,
    )
    .expect_err("delete without --force on in-use secret must fail");
    assert_eq!(del_err.code, "in_use");
    assert!(
        del_err.message.contains("summarize") && del_err.message.contains("chat"),
        "409 in_use must list bound functions: {}",
        del_err.message
    );

    // 5. `delete --force` succeeds.
    slice_cloud::secrets::cmd_secrets(
        &[
            "delete".to_string(),
            "OPENAI_API_KEY".to_string(),
            "--force".to_string(),
        ],
        &global,
        &mode,
    )
    .expect("delete --force should succeed");

    // 6. `plan` with missing secret surfaces service `unknown_secret` message verbatim.
    let entry_path = tmp_dir.join("fn.ts");
    std::fs::write(
        &entry_path,
        "export default function() { return { ok: true }; }\n",
    )
    .unwrap();
    let manifest_path = tmp_dir.join("slice.toml");
    std::fs::write(
        &manifest_path,
        r#"
[cloud.functions.summarize]
entry = "./fn.ts"
allow_net = []
secrets = ["OPENAI_API_KEY", "MISSING_KEY"]
"#,
    )
    .unwrap();
    let plan_err = slice_cloud::deploy::cmd_plan(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode,
    )
    .expect_err("plan with missing secret must surface 400 unknown_secret");
    assert_eq!(plan_err.code, "unknown_secret");
    assert!(plan_err.message.contains("no secret named MISSING_KEY"));

    unsafe {
        std::env::remove_var("SLICE_API_URL");
        std::env::remove_var("SLICE_API_KEY");
    }

    let reqs = recorded.lock().unwrap();
    // Verify POST #1 & #2 (set + stale_key retry) have `envelope`, NO `value`, and NEVER contain plaintext.
    let posts: Vec<&(String, String, String)> = reqs
        .iter()
        .filter(|(m, p, _)| m == "POST" && p == "/v1/manage/secrets/OPENAI_API_KEY")
        .collect();
    assert_eq!(posts.len(), 3, "2 for initial set+retry, 1 for rotate");
    for (_, _, body) in &posts {
        let v: Value = serde_json::from_str(body).unwrap();
        assert!(v.get("envelope").and_then(Value::as_str).is_some());
        assert!(v.get("value").is_none(), "must never send plaintext value");
        assert!(!body.contains("sk-secret-never-echo-999"));
    }
    let rotate_val: Value = serde_json::from_str(&posts[2].2).unwrap();
    assert!(rotate_val.get("hosts").is_none());
    assert!(rotate_val.get("mode").is_none());

    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
