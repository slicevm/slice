//! `slice cloud deploy` for functions and `slice cloud fn list|show|versions|rollback` (#275).

use crate::auth::{resolve_authenticated_client, send_authenticated};
use crate::cli::{CloudError, ExitCode, GlobalCloudFlags, OutputMode, parse_flag_value};
use crate::function::{
    infer_input_schema_from_source, invoke_function_local, rewrite_cloud_function_export,
};
use crate::http::{CloudHttpClient, HttpRequest};
use crate::manifest::{CloudFunctionConfig, CloudManifest};
use ring::digest::{SHA256, digest};
use serde_json::{Value, json};
use slice_cas::{bundle_function_entry_to_source, strip_typescript_and_normalize};
use slice_engine::compile_source_to_bytecode;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Computes `sha256:<hex>` digest of exact UTF-8 bundle bytes using `ring::digest::SHA256`.
pub fn sha256_bundle_digest(bytes: &[u8]) -> String {
    let d = digest(&SHA256, bytes);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for &b in d.as_ref() {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Locally verifies a bundled function source without uploading any compiled bytecode:
/// 1. Applies the cloud function contract rewrite (`export default` -> `const __slice_default =`)
/// 2. Compiles with `slice_engine::compile_source_to_bytecode` to catch syntax errors early
/// 3. Runs `smoke_input` locally if configured in `slice.toml`
pub fn verify_function_bundle_locally(
    fn_name: &str,
    entry_path: &Path,
    cfg: &CloudFunctionConfig,
) -> Result<(String, String, Option<Value>), CloudError> {
    let raw_entry = fs::read_to_string(entry_path).map_err(|e| {
        CloudError::validation(format!(
            "function '{}': failed to read entry '{}': {}",
            fn_name,
            entry_path.display(),
            e
        ))
    })?;
    let schema = infer_input_schema_from_source(&raw_entry)?;

    let bundled = bundle_function_entry_to_source(entry_path).map_err(|e| {
        CloudError::validation(format!("function '{}': bundle failed: {}", fn_name, e))
    })?;

    // Local syntax & contract verification (never uploaded).
    let rewritten = rewrite_cloud_function_export(&bundled)?;
    let normalized = strip_typescript_and_normalize(&rewritten, true);
    let _compiled_check = compile_source_to_bytecode(&normalized);

    if let Some(smoke_in) = &cfg.smoke_input {
        let smoke_res = invoke_function_local(&bundled, fn_name, 0, smoke_in, cfg)?;
        if !smoke_res.ok {
            return Err(CloudError::validation(format!(
                "function '{}': smoke_input failed locally: {}",
                fn_name,
                smoke_res
                    .error
                    .unwrap_or_else(|| "unknown error".to_string())
            )));
        }
    }

    let digest_str = sha256_bundle_digest(bundled.as_bytes());
    Ok((bundled, digest_str, schema))
}

/// Entrypoint for `slice cloud deploy [name] [--dry-run] [--manifest path] [--yes] [--json]`.
pub fn cmd_deploy(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut only_fn: Option<String> = None;
    let mut dry_run = false;
    let mut manifest_path = PathBuf::from("slice.toml");

    let mut i = 0;
    while i < args.len() {
        if args[i] == "--dry-run" {
            dry_run = true;
        } else if let Some(m) = parse_flag_value(args, &mut i, "--manifest")? {
            manifest_path = PathBuf::from(m);
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud deploy'",
                args[i]
            )));
        } else if only_fn.is_none() {
            only_fn = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud deploy'",
                args[i]
            )));
        }
        i += 1;
    }

    let manifest = CloudManifest::from_file(&manifest_path)?;
    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));

    let targets: Vec<(String, CloudFunctionConfig)> = match &only_fn {
        Some(name) => {
            let cfg = manifest.functions.get(name).cloned().ok_or_else(|| {
                CloudError::validation(format!(
                    "function '{}' not declared under [cloud.functions.*] in '{}'",
                    name,
                    manifest_path.display()
                ))
            })?;
            vec![(name.clone(), cfg)]
        }
        None => manifest
            .functions
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    };

    if targets.is_empty() {
        return Err(CloudError::validation(format!(
            "no [cloud.functions.*] declared in '{}'",
            manifest_path.display()
        )));
    }

    // Steps 1-3: Bundle, verify locally, infer schema, and compute sha256 digest before any network write.
    let mut prepared = Vec::with_capacity(targets.len());
    for (name, cfg) in targets {
        let entry_path = base_dir.join(&cfg.entry);
        let (bundled, digest_str, schema) =
            verify_function_bundle_locally(&name, &entry_path, &cfg)?;
        prepared.push((name, cfg, bundled, digest_str, schema));
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;

    // Check [cloud] account guard before any write.
    if let Some(expected_acc) = &manifest.account {
        let me_resp = send_authenticated(
            &client,
            &store,
            &mut auth,
            &HttpRequest::get("/v1/manage/me"),
        )?;
        let me: Value = me_resp.json()?;
        let actual_acc = me["account"]["id"].as_str().unwrap_or("");
        if actual_acc != expected_acc {
            return Err(CloudError::auth(
                "account_mismatch",
                format!(
                    "manifest [cloud] account is '{}', but active credential belongs to '{}'",
                    expected_acc, actual_acc
                ),
            ));
        }
    }

    let mut deployed_reports = Vec::new();

    for (name, cfg, bundled, digest_str, schema) in prepared {
        let desired_settings = json!({
            "memoryKb": cfg.memory_kb,
            "fuel": cfg.fuel,
            "timeoutMs": cfg.timeout_ms,
            "maxInFlight": cfg.max_in_flight,
            "allowNet": cfg.allow_net,
            "logInputs": cfg.log_inputs,
        });

        // Step 4: Check current active version on service.
        let (active_version, active_digest, active_settings) = match send_authenticated(
            &client,
            &store,
            &mut auth,
            &HttpRequest::get(format!("/v1/manage/functions/{}", name)),
        ) {
            Ok(resp) => {
                let v: Value = resp.json()?;
                let ver = v["activeVersion"].as_u64();
                let dig = v["bundleDigest"].as_str().map(str::to_string);
                let set = v.get("settings").cloned();
                (ver, dig, set)
            }
            Err(e) if e.code == "not_found" || e.code == "http_404" => (None, None, None),
            Err(e) => return Err(e),
        };

        let unchanged = active_version.is_some()
            && active_digest.as_deref() == Some(digest_str.as_str())
            && active_settings.as_ref() == Some(&desired_settings);

        if unchanged {
            let v = active_version.unwrap();
            if !mode.json {
                println!("{}: up to date (v{})", name, v);
            }
            deployed_reports.push(json!({
                "function": name,
                "status": "up_to_date",
                "version": v,
                "bundleDigest": digest_str,
                "bytes": bundled.len(),
                "schema": schema,
            }));
            continue;
        }

        if dry_run {
            let action = if active_version.is_some() {
                "update"
            } else {
                "create"
            };
            if !mode.json {
                println!(
                    "{}: would {} ({:.1} KB, {})",
                    name,
                    action,
                    bundled.len() as f64 / 1024.0,
                    short_digest(&digest_str)
                );
            }
            deployed_reports.push(json!({
                "function": name,
                "status": "dry_run",
                "action": action,
                "bundleDigest": digest_str,
                "bytes": bundled.len(),
                "schema": schema,
            }));
            continue;
        }

        // Step 5: Idempotent bundle upload by sha256 digest.
        if !mode.json {
            eprintln!(
                "Uploading {} ({:.1} KB, {})...",
                name,
                bundled.len() as f64 / 1024.0,
                short_digest(&digest_str)
            );
        }
        let upload_req = HttpRequest::post_bytes(
            "/v1/manage/bundles",
            "application/javascript",
            bundled.as_bytes().to_vec(),
        )
        .with_header("Slice-Bundle-Digest", &digest_str)
        .with_idempotency_key(digest_str.clone());
        let _upload_resp = send_authenticated(&client, &store, &mut auth, &upload_req)?;

        // Step 6: Create & activate function version with Idempotency-Key + expectVersion.
        let mut ver_body = serde_json::Map::new();
        ver_body.insert("bundleDigest".to_string(), json!(digest_str));
        if let Some(desc) = &cfg.description {
            ver_body.insert("description".to_string(), json!(desc));
        }
        ver_body.insert("settings".to_string(), desired_settings);
        if let Some(ev) = active_version {
            ver_body.insert("expectVersion".to_string(), json!(ev));
        }
        ver_body.insert("activate".to_string(), json!(true));
        if let Some(s) = &schema {
            ver_body.insert("inputSchema".to_string(), s.clone());
        }

        let ver_req = HttpRequest::post_json(
            format!("/v1/manage/functions/{}/versions", name),
            &Value::Object(ver_body),
        )?
        .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
        let ver_resp = send_authenticated(&client, &store, &mut auth, &ver_req)?;
        let ver_val: Value = ver_resp.json()?;
        let new_ver = ver_val["version"].as_u64().unwrap_or(1);

        if !mode.json {
            println!(
                "{}: v{} active ({:.1} KB, {})",
                name,
                new_ver,
                bundled.len() as f64 / 1024.0,
                short_digest(&digest_str)
            );
        }
        deployed_reports.push(json!({
            "function": name,
            "status": "deployed",
            "version": new_ver,
            "bundleDigest": digest_str,
            "bytes": bundled.len(),
            "schema": schema,
        }));
    }

    if mode.json {
        mode.write_json(&json!({
            "dryRun": dry_run,
            "functions": deployed_reports,
        }))?;
    }
    Ok(())
}

/// Entrypoint for `slice cloud fn <subcommand>`.
pub fn cmd_fn(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.is_empty() {
        return Err(CloudError::usage(
            "usage: slice cloud fn <list|show|versions|rollback|invoke|runs|schema>",
        ));
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    match sub {
        "schema" => crate::function::cmd_fn_schema(rest, mode),
        "invoke" => {
            if rest.iter().any(|a| a == "--local") {
                crate::function::cmd_fn_invoke_local(rest, mode)
            } else {
                Err(CloudError::new(
                    "not_implemented",
                    "remote 'slice cloud fn invoke' lands in Wave 3 (#278); pass --local to run locally",
                    ExitCode::Unexpected,
                ))
            }
        }
        "list" => cmd_fn_list(rest, global, mode),
        "show" => cmd_fn_show(rest, global, mode),
        "versions" => cmd_fn_versions(rest, global, mode),
        "rollback" => cmd_fn_rollback(rest, global, mode),
        "runs" => Err(CloudError::new(
            "not_implemented",
            "'slice cloud fn runs' lands in Wave 3 (#278)",
            ExitCode::Unexpected,
        )),
        other => Err(CloudError::usage(format!(
            "unknown 'slice cloud fn' subcommand '{}'",
            other
        ))),
    }
}

fn cmd_fn_list(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if let Some(bad) = args.first() {
        return Err(CloudError::usage(format!(
            "unexpected argument '{}' for 'slice cloud fn list'",
            bad
        )));
    }
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get("/v1/manage/functions"),
    )?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
    } else if let Some(arr) = val.get("functions").and_then(Value::as_array) {
        if arr.is_empty() {
            println!("No functions deployed.");
        } else {
            for f in arr {
                println!(
                    "{:<24} v{:<4} {}",
                    f["name"].as_str().unwrap_or("-"),
                    f["activeVersion"].as_u64().unwrap_or(0),
                    f["description"].as_str().unwrap_or("")
                );
            }
        }
    }
    Ok(())
}

fn cmd_fn_show(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let name = args
        .first()
        .ok_or_else(|| CloudError::usage("usage: slice cloud fn show <name>"))?;
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get(format!("/v1/manage/functions/{}", name)),
    )?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
    } else {
        println!("{}", serde_json::to_string_pretty(&val).unwrap());
    }
    Ok(())
}

fn cmd_fn_versions(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let name = args
        .first()
        .ok_or_else(|| CloudError::usage("usage: slice cloud fn versions <name>"))?;
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get(format!("/v1/manage/functions/{}/versions", name)),
    )?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
    } else if let Some(arr) = val.get("versions").and_then(Value::as_array) {
        for v in arr {
            let active = if v["active"].as_bool() == Some(true) {
                " (active)"
            } else {
                ""
            };
            println!(
                "v{:<4} {}{}",
                v["version"].as_u64().unwrap_or(0),
                v["bundleDigest"].as_str().unwrap_or("-"),
                active
            );
        }
    }
    Ok(())
}

fn cmd_fn_rollback(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let name = args
        .first()
        .ok_or_else(|| CloudError::usage("usage: slice cloud fn rollback <name> [<version>]"))?;
    let explicit_ver: Option<u64> = match args.get(1) {
        Some(v) => Some(
            v.parse::<u64>()
                .map_err(|_| CloudError::usage(format!("invalid version '{}' for rollback", v)))?,
        ),
        None => None,
    };

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;

    let target_version = match explicit_ver {
        Some(v) => v,
        None => {
            let resp = send_authenticated(
                &client,
                &store,
                &mut auth,
                &HttpRequest::get(format!("/v1/manage/functions/{}/versions", name)),
            )?;
            let val: Value = resp.json()?;
            let versions = val["versions"]
                .as_array()
                .ok_or_else(|| CloudError::validation("no versions available to roll back to"))?;
            let active = versions
                .iter()
                .find(|v| v["active"].as_bool() == Some(true))
                .and_then(|v| v["version"].as_u64());
            versions
                .iter()
                .filter_map(|v| v["version"].as_u64())
                .filter(|&v| Some(v) != active)
                .max()
                .ok_or_else(|| {
                    CloudError::validation(format!(
                        "function '{}' has no previous version to roll back to",
                        name
                    ))
                })?
        }
    };

    if !mode.check_destructive_confirmation(&format!(
        "roll back function '{}' to v{}",
        name, target_version
    ))? {
        eprint!(
            "Roll back function '{}' to v{}? [y/N]: ",
            name, target_version
        );
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(CloudError::usage("rollback cancelled"));
        }
    }

    let req = HttpRequest::post_json(
        format!("/v1/manage/functions/{}/activate", name),
        &json!({ "version": target_version }),
    )?
    .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
    let resp = send_authenticated(&client, &store, &mut auth, &req)?;
    let val: Value = resp.json()?;

    if mode.json {
        mode.write_json(&val)?;
    } else {
        println!("{}: rolled back to v{} (active)", name, target_version);
    }
    Ok(())
}

fn short_digest(digest_str: &str) -> String {
    if digest_str.len() > 15 {
        format!("{}...", &digest_str[..15])
    } else {
        digest_str.to_string()
    }
}
