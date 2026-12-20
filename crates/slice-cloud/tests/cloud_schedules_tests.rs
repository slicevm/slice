use serde_json::{Value, json};
use slice_cloud::cli::{ExitCode, GlobalCloudFlags, OutputMode};
use slice_cloud::manifest::CloudManifest;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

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
fn test_issue_341_manifest_schedules_simple_section_clear_omit_and_validation() {
    let toml_src = r#"
[cloud.functions.simple]
entry = "./src/simple.ts"
schedules = ["0 9 * * MON-FRI", "@hourly"]

[cloud.functions.full]
entry = "./src/full.ts"

[cloud.functions.full.schedules.morning]
cron = "0 9 * * MON-FRI"
input = '{"region": "eu"}'
pause_after = 5

[cloud.functions.full.schedules.hourly]
cron = "@hourly"

[cloud.functions.cleared]
entry = "./src/cleared.ts"
schedules = []

[cloud.functions.untouched]
entry = "./src/untouched.ts"
"#;
    let m = CloudManifest::parse_str(toml_src, "slice.toml").expect("valid schedules manifest");
    let spec = m.to_spec(&BTreeMap::new());

    // 1. Simple form
    assert_eq!(
        spec["functions"]["simple"]["schedules"],
        json!([
            { "cron": "0 9 * * MON-FRI" },
            { "cron": "@hourly" }
        ])
    );

    // 2. Full section form: input is parsed JSON value (not string), pause_after -> pauseAfter
    assert_eq!(
        spec["functions"]["full"]["schedules"],
        json!([
            { "cron": "0 9 * * MON-FRI", "input": { "region": "eu" }, "pauseAfter": 5 },
            { "cron": "@hourly" }
        ])
    );

    // 3. Explicit empty list clears stored schedules
    assert_eq!(spec["functions"]["cleared"]["schedules"], json!([]));

    // 4. Omitted schedules key leaves stored schedules untouched
    assert!(spec["functions"]["untouched"].get("schedules").is_none());

    // 5. Validation: invalid JSON in `input` fails locally with file:line
    let bad_json = r#"
[cloud.functions.digest]
entry = "./src/digest.ts"

[cloud.functions.digest.schedules.morning]
cron = "0 9 * * *"
input = '{not-json}'
"#;
    let err_json = CloudManifest::parse_str(bad_json, "slice.toml").expect_err("bad JSON");
    assert_eq!(err_json.exit_code, ExitCode::Validation);
    assert!(
        err_json.message.contains("slice.toml:7:") && err_json.message.contains("invalid JSON"),
        "expected file:line diagnostic, got: {}",
        err_json.message
    );

    // 6. Validation: both forms on one function fails naming the function
    let both_forms = r#"
[cloud.functions.digest]
entry = "./src/digest.ts"
schedules = ["@hourly"]

[cloud.functions.digest.schedules.morning]
cron = "0 9 * * *"
"#;
    let err_both = CloudManifest::parse_str(both_forms, "slice.toml").expect_err("both forms");
    assert_eq!(err_both.exit_code, ExitCode::Validation);
    assert!(
        err_both.message.contains("digest"),
        "error must name the function: {}",
        err_both.message
    );

    // 7. Validation: unknown key in a schedule section fails with file:line
    let bad_key = r#"
[cloud.functions.digest]
entry = "./src/digest.ts"

[cloud.functions.digest.schedules.morning]
cron = "0 9 * * *"
timezone = "UTC"
"#;
    let err_key = CloudManifest::parse_str(bad_key, "slice.toml").expect_err("unknown key");
    assert_eq!(err_key.exit_code, ExitCode::Validation);
    assert!(err_key.message.contains("slice.toml:7:") && err_key.message.contains("timezone"));

    // 8. Validation: pause_after out of range (> 100) and missing cron
    let bad_pause = r#"
[cloud.functions.digest]
entry = "./src/digest.ts"

[cloud.functions.digest.schedules.morning]
cron = "0 9 * * *"
pause_after = 101
"#;
    assert!(CloudManifest::parse_str(bad_pause, "slice.toml").is_err());

    let missing_cron = r#"
[cloud.functions.digest]
entry = "./src/digest.ts"

[cloud.functions.digest.schedules.morning]
pause_after = 3
"#;
    assert!(CloudManifest::parse_str(missing_cron, "slice.toml").is_err());
}

#[test]
fn test_issue_341_deploy_plan_errors_and_schedules_cli_commands() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let recorded: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let rec_clone = Arc::clone(&recorded);

    let srv = std::thread::spawn(move || {
        let mut plan_call = 0usize;
        // 8 requests total:
        // 1: POST /v1/manage/bundles (deploy)
        // 2: POST /v1/manage/plan (deploy -> create)
        // 3: POST /v1/manage/apply (deploy -> applied)
        // 4: POST /v1/manage/plan (plan -> 409 limit)
        // 5: POST /v1/manage/plan (plan -> 400 bad_spec)
        // 6: GET /v1/manage/schedules (schedules list)
        // 7: GET /v1/manage/functions/digest/schedules (schedules list digest)
        // 8: GET /v1/manage/schedules/preview?cron=... (schedules preview)
        for _ in 0..8 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let (method, path, body) = read_http_request(&mut stream);
            rec_clone
                .lock()
                .unwrap()
                .push((method.clone(), path.clone(), body.clone()));

            match (method.as_str(), path.as_str()) {
                ("POST", "/v1/manage/bundles") => {
                    write_json_response(&mut stream, 200, "OK", &json!({ "uploaded": true }));
                }
                ("POST", "/v1/manage/plan") => {
                    plan_call += 1;
                    if plan_call == 1 {
                        write_json_response(
                            &mut stream,
                            200,
                            "OK",
                            &json!({
                                "planHash": "plan_sched_1",
                                "changes": [{
                                    "kind": "function",
                                    "target": "digest",
                                    "action": "create",
                                    "destructive": false,
                                    "detail": "new function, 1 schedule"
                                }]
                            }),
                        );
                    } else if plan_call == 2 {
                        write_json_response(
                            &mut stream,
                            409,
                            "Conflict",
                            &json!({
                                "error": {
                                    "code": "limit",
                                    "message": "Free plan allows at most 1 schedule running at most hourly"
                                }
                            }),
                        );
                    } else {
                        write_json_response(
                            &mut stream,
                            400,
                            "Bad Request",
                            &json!({
                                "error": {
                                    "code": "bad_spec",
                                    "message": "functions.digest.schedules[0].cron: invalid cron expression"
                                }
                            }),
                        );
                    }
                }
                ("POST", "/v1/manage/apply") => {
                    write_json_response(&mut stream, 200, "OK", &json!({ "applied": true }));
                }
                ("GET", "/v1/manage/schedules")
                | ("GET", "/v1/manage/functions/digest/schedules") => {
                    write_json_response(
                        &mut stream,
                        200,
                        "OK",
                        &json!({
                            "schedules": [{
                                "id": "sch_1",
                                "function": "digest",
                                "cron": "0 9 * * MON-FRI",
                                "description": "every weekday at 09:00 UTC",
                                "enabled": true,
                                "pausedReason": null,
                                "pauseAfter": 3,
                                "failures": 0,
                                "next": ["2026-12-21T09:00:00Z", "2026-12-22T09:00:00Z", "2026-12-23T09:00:00Z"],
                                "lastRun": { "at": "2026-12-18T09:00:00Z", "runId": "run_1", "status": "ok", "error": null }
                            }]
                        }),
                    );
                }
                ("GET", p) if p.starts_with("/v1/manage/schedules/preview?cron=") => {
                    write_json_response(
                        &mut stream,
                        200,
                        "OK",
                        &json!({
                            "valid": true,
                            "cron": "0 9 * * MON-FRI",
                            "description": "every weekday at 09:00 UTC",
                            "next": ["2026-12-21T09:00:00Z", "2026-12-22T09:00:00Z", "2026-12-23T09:00:00Z"],
                            "shortestIntervalMinutes": 1440,
                            "allowed": true,
                            "minIntervalMinutes": 60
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

    let tmp_dir = std::env::temp_dir().join(format!("slice_cloud_341_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let entry_path = tmp_dir.join("digest.ts");
    std::fs::write(
        &entry_path,
        "export default function(input: any, ctx: any) { return { ok: true, sched: ctx.schedule ?? null }; }\n",
    )
    .unwrap();
    let manifest_path = tmp_dir.join("slice.toml");
    std::fs::write(
        &manifest_path,
        r#"
[cloud.functions.digest]
entry = "./digest.ts"
schedules = ["0 9 * * *"]
"#,
    )
    .unwrap();

    let api_url = format!("http://127.0.0.1:{}", port);
    unsafe {
        std::env::set_var("SLICE_API_URL", &api_url);
        std::env::set_var("SLICE_API_KEY", "slice_live_test_token_341");
    }

    let global = GlobalCloudFlags::default();
    let mode = OutputMode::from_parts(false, true, true, false, false, false, true);

    // 1. `slice cloud deploy` on a function-only manifest with schedules routes through plan+apply!
    slice_cloud::deploy::cmd_deploy(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode,
    )
    .expect("deploy with schedules should succeed via plan+apply");

    // 2. `slice cloud plan` surfaces 409 limit unchanged with ExitCode::Quota.
    let err_limit = slice_cloud::deploy::cmd_plan(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode,
    )
    .expect_err("plan 409 limit must fail");
    assert_eq!(err_limit.code, "limit");
    assert_eq!(err_limit.exit_code, ExitCode::Quota);
    assert!(
        err_limit
            .message
            .contains("Free plan allows at most 1 schedule")
    );

    // 3. `slice cloud plan` surfaces 400 bad_spec unchanged with ExitCode::Validation.
    let err_spec = slice_cloud::deploy::cmd_plan(
        &[
            "--manifest".to_string(),
            manifest_path.display().to_string(),
        ],
        &global,
        &mode,
    )
    .expect_err("plan 400 bad_spec must fail");
    assert_eq!(err_spec.code, "bad_spec");
    assert_eq!(err_spec.exit_code, ExitCode::Validation);
    assert!(
        err_spec
            .message
            .contains("functions.digest.schedules[0].cron")
    );

    // 4. `slice cloud schedules list`, `list digest`, and `preview "0 9 * * MON-FRI"`.
    slice_cloud::schedules::cmd_schedules(&["list".to_string()], &global, &mode)
        .expect("schedules list");
    slice_cloud::schedules::cmd_schedules(
        &["list".to_string(), "digest".to_string()],
        &global,
        &mode,
    )
    .expect("schedules list digest");
    slice_cloud::schedules::cmd_schedules(
        &["preview".to_string(), "0 9 * * MON-FRI".to_string()],
        &global,
        &mode,
    )
    .expect("schedules preview");

    unsafe {
        std::env::remove_var("SLICE_API_URL");
        std::env::remove_var("SLICE_API_KEY");
    }

    let reqs = recorded.lock().unwrap();
    // Verify plan & apply bodies both carried `spec.functions.digest.schedules = [{"cron": "0 9 * * *"}]`.
    let apply_body = reqs
        .iter()
        .find(|(m, p, _)| m == "POST" && p == "/v1/manage/apply")
        .map(|(_, _, b)| b.as_str())
        .expect("apply request recorded");
    let apply_val: Value = serde_json::from_str(apply_body).unwrap();
    assert_eq!(
        apply_val["spec"]["functions"]["digest"]["schedules"],
        json!([{ "cron": "0 9 * * *" }])
    );

    let preview_path = reqs
        .iter()
        .find(|(m, p, _)| m == "GET" && p.starts_with("/v1/manage/schedules/preview"))
        .map(|(_, p, _)| p.as_str())
        .expect("preview request recorded");
    assert_eq!(
        preview_path,
        "/v1/manage/schedules/preview?cron=0%209%20%2A%20%2A%20MON-FRI"
    );

    let _ = srv.join();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
