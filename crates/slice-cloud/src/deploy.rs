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

/// Entrypoint for `slice cloud plan [name] [--prune] [--manifest path] [--json]`.
pub fn cmd_plan(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    cmd_deploy_impl(args, global, mode, true, true)
}

/// Entrypoint for `slice cloud deploy [name] [--dry-run] [--prune] [--manifest path] [--yes] [--json]`.
pub fn cmd_deploy(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    cmd_deploy_impl(args, global, mode, false, false)
}

fn cmd_deploy_impl(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
    default_dry_run: bool,
    force_plan: bool,
) -> Result<(), CloudError> {
    let mut only_fn: Option<String> = None;
    let mut dry_run = default_dry_run;
    let mut prune = false;
    let mut manifest_path = PathBuf::from("slice.toml");

    let mut i = 0;
    while i < args.len() {
        if args[i] == "--dry-run" {
            dry_run = true;
        } else if args[i] == "--prune" {
            prune = true;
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

    let any_target_has_schedules = targets.iter().any(|(_, cfg)| cfg.schedules.is_some());
    let use_plan_apply = force_plan
        || any_target_has_schedules
        || (only_fn.is_none() && (!manifest.mcp_servers.is_empty() || prune));

    if targets.is_empty() && !use_plan_apply {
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

    let secret_warnings = collect_secret_plan_warnings_and_sync_metadata(
        &client, &store, &mut auth, &manifest, dry_run, mode,
    )?;

    if use_plan_apply {
        let scoped_manifest;
        let plan_manifest = if let Some(ref name) = only_fn {
            let mut m = CloudManifest {
                account: manifest.account.clone(),
                functions: std::collections::BTreeMap::new(),
                mcp_servers: std::collections::BTreeMap::new(),
                secrets: manifest.secrets.clone(),
            };
            if let Some(cfg) = manifest.functions.get(name) {
                m.functions.insert(name.clone(), cfg.clone());
            }
            scoped_manifest = m;
            &scoped_manifest
        } else {
            &manifest
        };
        return run_declarative_plan_apply(
            &client,
            &store,
            &mut auth,
            plan_manifest,
            &prepared,
            dry_run,
            if only_fn.is_some() { false } else { prune },
            &secret_warnings,
            mode,
        );
    }

    let mut deployed_reports = Vec::new();

    for (name, cfg, bundled, digest_str, schema) in prepared {
        let desired_settings = cfg.to_settings_json();

        // Step 4: Check current active version on service.
        let (active_version, active_digest, active_settings) = match send_authenticated(
            &client,
            &store,
            &mut auth,
            &HttpRequest::get(format!("/v1/manage/functions/{}", name)),
        ) {
            Ok(resp) => {
                let v: Value = resp.json()?;
                let ver = v["function"]["activeVersion"]
                    .as_u64()
                    .or_else(|| v["activeVersion"].as_u64());
                let dig = v["bundle"]["digest"]
                    .as_str()
                    .or_else(|| v["bundleDigest"].as_str())
                    .map(str::to_string);
                let set = v["function"]
                    .get("settings")
                    .or_else(|| v.get("settings"))
                    .cloned();
                (ver, dig, set)
            }
            Err(e) if e.code == "not_found" || e.code == "http_404" => (None, None, None),
            Err(e) => return Err(e),
        };

        let settings_match = match (active_settings.as_ref(), desired_settings.as_object()) {
            (Some(Value::Object(active)), Some(desired)) => desired
                .iter()
                .all(|(k, v)| active.get(k).is_some_and(|av| av == v)),
            (None, Some(desired)) => desired.is_empty(),
            _ => false,
        };
        let unchanged = active_version.is_some()
            && active_digest.as_deref() == Some(digest_str.as_str())
            && settings_match;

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
        let upload_idem_key = digest_str
            .strip_prefix("sha256:")
            .unwrap_or(&digest_str)
            .to_string();
        let upload_req = HttpRequest::post_bytes(
            "/v1/manage/bundles",
            "application/javascript",
            bundled.as_bytes().to_vec(),
        )
        .with_header("Slice-Bundle-Digest", &digest_str)
        .with_idempotency_key(upload_idem_key);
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
        let new_ver = ver_val["function"]["activeVersion"]
            .as_u64()
            .or_else(|| ver_val["version"].as_u64())
            .unwrap_or(1);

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
        let mut out = serde_json::Map::new();
        out.insert("dryRun".to_string(), json!(dry_run));
        out.insert("functions".to_string(), json!(deployed_reports));
        if !secret_warnings.is_empty() {
            out.insert("warnings".to_string(), json!(secret_warnings));
        }
        mode.write_json(&Value::Object(out))?;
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
                cmd_fn_invoke_remote(rest, global, mode)
            }
        }
        "list" => cmd_fn_list(rest, global, mode),
        "show" => cmd_fn_show(rest, global, mode),
        "versions" => cmd_fn_versions(rest, global, mode),
        "rollback" => cmd_fn_rollback(rest, global, mode),
        "runs" => cmd_fn_runs(rest, global, mode),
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
            let digest = v["bundle"]["digest"]
                .as_str()
                .or_else(|| v["bundleDigest"].as_str())
                .unwrap_or("(source)");
            println!(
                "v{:<4} {}{}",
                v["version"].as_u64().unwrap_or(0),
                digest,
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
                .and_then(|v| v["version"].as_u64())
                .ok_or_else(|| {
                    CloudError::validation(format!(
                        "cannot determine active version for function '{}'; pass an explicit <version>",
                        name
                    ))
                })?;
            versions
                .iter()
                .filter_map(|v| v["version"].as_u64())
                .filter(|&v| v != active)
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

fn host_allowed_by_allow_net(allow_net: Option<&Vec<String>>, host: &str) -> bool {
    let Some(list) = allow_net else {
        return false;
    };
    let mut caps = slice_sandbox::CapabilityToken::pure_compute();
    for entry in list {
        caps.insert_net_host(entry);
    }
    let Some(canon_host) = slice_sandbox::canonicalize_net_grant_entry(host) else {
        return false;
    };
    if caps.allowed_net_hosts.contains(&canon_host) || caps.allowed_net_hosts.contains("*") {
        return true;
    }
    if let Some((h, p_str)) = canon_host.rsplit_once(':')
        && let Ok(port) = p_str.parse::<u16>()
    {
        let (explicit, wild) =
            slice_sandbox::check_net_host_grant(&caps.allowed_net_hosts, h, port, false);
        return explicit || wild;
    }
    let (explicit, wild) =
        slice_sandbox::check_net_host_grant(&caps.allowed_net_hosts, &canon_host, 443, false);
    explicit || wild
}

fn collect_secret_plan_warnings_and_sync_metadata(
    client: &CloudHttpClient,
    store: &crate::credentials::CredentialStore,
    auth: &mut crate::credentials::ResolvedAuth,
    manifest: &CloudManifest,
    dry_run: bool,
    mode: &OutputMode,
) -> Result<Vec<String>, CloudError> {
    let any_fn_secrets = manifest
        .functions
        .values()
        .any(|f| f.secrets.as_ref().is_some_and(|s| !s.is_empty()));
    if !any_fn_secrets && manifest.secrets.is_empty() {
        return Ok(Vec::new());
    }

    // Fetch existing account secrets metadata (never values). If the endpoint returns 403/404
    // (e.g. feature flag off or older mock server), continue so the service returns its own
    // authoritative error on plan/deploy.
    let mut remote_secrets: std::collections::BTreeMap<String, (Vec<String>, String)> =
        std::collections::BTreeMap::new();
    let mut remote_list_loaded = false;
    if let Ok(resp) =
        send_authenticated(client, store, auth, &HttpRequest::get("/v1/manage/secrets"))
        && let Ok(val) = resp.json::<Value>()
        && let Some(arr) = val["secrets"].as_array()
    {
        remote_list_loaded = true;
        for item in arr {
            if let Some(name) = item["name"].as_str() {
                let hosts: Vec<String> = item["hosts"]
                    .as_array()
                    .map(|h| {
                        h.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let smode = item["mode"].as_str().unwrap_or("egress").to_string();
                remote_secrets.insert(name.to_string(), (hosts, smode));
            }
        }
    }

    let mut warnings = Vec::new();

    // Check `[cloud.secrets.NAME]` declarations (metadata only; never asks for or stores values).
    for (sname, scfg) in &manifest.secrets {
        if remote_list_loaded && !remote_secrets.contains_key(sname) {
            warnings.push(format!(
                "secret '{}' declared in [cloud.secrets.{}] does not exist in your account; run 'slice cloud secrets set {}' first",
                sname, sname, sname
            ));
        } else if !dry_run
            && remote_list_loaded
            && let Some((cur_hosts, cur_mode)) = remote_secrets.get(sname)
        {
            let hosts_changed = scfg.hosts.as_ref().is_some_and(|h| h != cur_hosts);
            let mode_changed = scfg.mode.as_ref().is_some_and(|m| m != cur_mode);
            if hosts_changed || mode_changed {
                let mut body = serde_json::Map::new();
                if let Some(h) = &scfg.hosts {
                    body.insert("hosts".to_string(), json!(h));
                }
                if let Some(m) = &scfg.mode {
                    body.insert("mode".to_string(), json!(m));
                }
                let req = HttpRequest::post_json(
                    format!("/v1/manage/secrets/{}", sname),
                    &Value::Object(body),
                )?
                .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
                let _ = send_authenticated(client, store, auth, &req)?;
            }
        }
    }

    // Warn when any bound secret's host is missing from the function's `allow_net`.
    for (fn_name, fcfg) in &manifest.functions {
        let Some(bound) = &fcfg.secrets else {
            continue;
        };
        for sname in bound {
            let hosts_opt = manifest
                .secrets
                .get(sname)
                .and_then(|s| s.hosts.as_ref())
                .or_else(|| remote_secrets.get(sname).map(|(h, _)| h));
            if let Some(hosts) = hosts_opt {
                for host in hosts {
                    if !host_allowed_by_allow_net(fcfg.allow_net.as_ref(), host) {
                        warnings.push(format!(
                            "{} is sent to {}, which is not in allow_net (function '{}')",
                            sname, host, fn_name
                        ));
                    }
                }
            }
        }
    }

    if !mode.json {
        for w in &warnings {
            eprintln!("warning: {}", w);
        }
    }
    Ok(warnings)
}

#[allow(clippy::too_many_arguments)]
fn run_declarative_plan_apply(
    client: &CloudHttpClient,
    store: &crate::credentials::CredentialStore,
    auth: &mut crate::credentials::ResolvedAuth,
    manifest: &CloudManifest,
    prepared: &[(String, CloudFunctionConfig, String, String, Option<Value>)],
    dry_run: bool,
    prune: bool,
    secret_warnings: &[String],
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut digests = std::collections::BTreeMap::new();
    let mut schemas = std::collections::BTreeMap::new();
    for (name, _, bundled, digest_str, schema) in prepared {
        digests.insert(name.clone(), digest_str.clone());
        schemas.insert(name.clone(), schema.clone());
        if !dry_run {
            let idem_key = digest_str
                .strip_prefix("sha256:")
                .unwrap_or(digest_str)
                .to_string();
            let upload_req = HttpRequest::post_bytes(
                "/v1/manage/bundles",
                "application/javascript",
                bundled.as_bytes().to_vec(),
            )
            .with_header("Slice-Bundle-Digest", digest_str)
            .with_idempotency_key(idem_key);
            let _ = send_authenticated(client, store, auth, &upload_req)?;
        }
    }

    let spec = manifest.to_spec_with_schemas(&digests, &schemas);
    let plan_req = HttpRequest::post_json(
        "/v1/manage/plan",
        &json!({
            "spec": spec,
            "prune": prune,
        }),
    )?;
    let plan_resp = send_authenticated(client, store, auth, &plan_req)?;
    let plan: Value = plan_resp.json()?;

    let plan_hash = plan["planHash"].as_str().unwrap_or("").to_string();
    let empty_vec = Vec::new();
    let changes = plan["changes"].as_array().unwrap_or(&empty_vec);
    let has_mutations = changes
        .iter()
        .any(|c| c["action"].as_str().unwrap_or("noop") != "noop");
    let has_destructive = changes
        .iter()
        .any(|c| c["destructive"].as_bool().unwrap_or(false));

    if !mode.json {
        print!("{}", crate::mcp::render_plan_ascii(&plan));
    }

    if dry_run || !has_mutations {
        if mode.json {
            let mut out = serde_json::Map::new();
            out.insert("dryRun".to_string(), json!(dry_run));
            out.insert("applied".to_string(), json!(false));
            out.insert("plan".to_string(), plan);
            if !secret_warnings.is_empty() {
                out.insert("warnings".to_string(), json!(secret_warnings));
            }
            mode.write_json(&Value::Object(out))?;
        }
        return Ok(());
    }

    if has_destructive
        && !mode.check_destructive_confirmation("apply destructive Slice Cloud deploy plan")?
    {
        eprint!("Plan contains destructive changes. Apply anyway? [y/N]: ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(CloudError::usage("deploy cancelled"));
        }
    }

    let apply_req = HttpRequest::post_json(
        "/v1/manage/apply",
        &json!({
            "spec": spec,
            "planHash": plan_hash,
            "prune": prune,
        }),
    )?
    .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
    let apply_resp = match send_authenticated(client, store, auth, &apply_req) {
        Ok(resp) => resp,
        Err(mut err) => {
            if let Some(applied_list) = err.applied.as_ref()
                && !applied_list.is_empty()
            {
                let summary = format_applied_changes(applied_list);
                if !mode.json {
                    eprintln!("Already applied before failure:\n{}", summary);
                    eprintln!("Run 'slice cloud deploy' again to converge remaining changes.");
                }
                err.message = format!(
                    "{} (already applied: {}; run 'slice cloud deploy' again to converge)",
                    err.message,
                    applied_list
                        .iter()
                        .map(format_single_applied)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            return Err(err);
        }
    };
    let applied: Value = apply_resp.json()?;

    if mode.json {
        let mut out = serde_json::Map::new();
        out.insert("dryRun".to_string(), json!(false));
        out.insert("applied".to_string(), json!(true));
        out.insert("plan".to_string(), plan);
        out.insert("result".to_string(), applied);
        if !secret_warnings.is_empty() {
            out.insert("warnings".to_string(), json!(secret_warnings));
        }
        mode.write_json(&Value::Object(out))?;
    } else {
        println!("Deploy plan applied successfully.");
    }
    Ok(())
}

fn format_single_applied(item: &Value) -> String {
    if let Some(s) = item.as_str() {
        return s.to_string();
    }
    if let Some(obj) = item.as_object() {
        let action = obj
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("applied");
        let kind = obj
            .get("kind")
            .or_else(|| obj.get("type"))
            .and_then(Value::as_str);
        let name = obj
            .get("target")
            .or_else(|| obj.get("name"))
            .or_else(|| obj.get("id"))
            .and_then(Value::as_str);
        let detail = obj.get("detail").and_then(Value::as_str);
        return match (kind, name, detail) {
            (Some(k), Some(n), Some(d)) if !d.is_empty() => {
                format!("{} {} {} ({})", action, k, n, d)
            }
            (Some(k), Some(n), _) => format!("{} {} {}", action, k, n),
            (None, Some(n), _) => format!("{} {}", action, n),
            _ => item.to_string(),
        };
    }
    item.to_string()
}

fn format_applied_changes(items: &[Value]) -> String {
    items
        .iter()
        .map(|it| format!("  - {}", format_single_applied(it)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Entrypoint for remote `slice cloud fn invoke <name> [--input json | --input-file f] [--version N]` (#278).
fn cmd_fn_invoke_remote(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut fn_name: Option<String> = None;
    let mut input_json: Option<String> = None;
    let mut input_file: Option<PathBuf> = None;
    let mut version: Option<u64> = None;

    let mut i = 0;
    while i < args.len() {
        if let Some(inp) = parse_flag_value(args, &mut i, "--input")? {
            input_json = Some(inp);
        } else if let Some(f) = parse_flag_value(args, &mut i, "--input-file")? {
            input_file = Some(PathBuf::from(f));
        } else if let Some(v) = parse_flag_value(args, &mut i, "--version")? {
            let parsed = v
                .parse::<u64>()
                .map_err(|_| CloudError::usage(format!("invalid --version '{}'", v)))?;
            version = Some(parsed);
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud fn invoke'",
                args[i]
            )));
        } else if fn_name.is_none() {
            fn_name = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud fn invoke'",
                args[i]
            )));
        }
        i += 1;
    }

    let fn_name = fn_name.ok_or_else(|| {
        CloudError::usage(
            "usage: slice cloud fn invoke <name> [--input json | --input-file f] [--version N]",
        )
    })?;

    if input_json.is_some() && input_file.is_some() {
        return Err(CloudError::usage(
            "pass either --input or --input-file, not both",
        ));
    }

    let raw_input = if let Some(p) = input_file {
        fs::read_to_string(&p).map_err(|e| {
            CloudError::validation(format!(
                "failed to read --input-file '{}': {}",
                p.display(),
                e
            ))
        })?
    } else {
        input_json.unwrap_or_else(|| "{}".to_string())
    };
    let parsed_input: Value = serde_json::from_str(&raw_input)
        .map_err(|e| CloudError::validation(format!("invalid --input JSON: {}", e)))?;

    let mut payload = serde_json::Map::new();
    payload.insert("input".to_string(), parsed_input);
    if let Some(v) = version {
        payload.insert("version".to_string(), json!(v));
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let req = HttpRequest::post_json(
        format!("/v1/functions/{}/invoke", fn_name),
        &Value::Object(payload),
    )?;
    let resp = send_authenticated(&client, &store, &mut auth, &req)?;
    let req_id_hdr = resp.request_id();
    let val: Value = resp.json()?;

    let ok = val["ok"].as_bool().unwrap_or(true);
    let err_msg = || -> String {
        if let Some(s) = val["error"].as_str() {
            return s.to_string();
        }
        if let Some(v) = val.get("violation")
            && !v.is_null()
        {
            return v
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string());
        }
        if let Some(r) = val.get("result")
            && !r.is_null()
        {
            return r
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| r.to_string());
        }
        "cloud function invocation failed".to_string()
    };

    if mode.json {
        mode.write_json(&val)?;
        if !ok {
            return Err(CloudError::new(
                "function_run_failed",
                err_msg(),
                ExitCode::Unexpected,
            ));
        }
        return Ok(());
    }

    let stdout_lines = val["stdout"].as_array().or_else(|| val["logs"].as_array());
    if let Some(logs) = stdout_lines {
        for l in logs {
            if let Some(s) = l.as_str() {
                eprintln!("[log] {}", s);
            }
        }
    }
    let run_id = req_id_hdr
        .as_deref()
        .or_else(|| val["runId"].as_str())
        .unwrap_or("-");
    let dur_ms = val["telemetry"]["totalUs"]
        .as_f64()
        .map(|us| us / 1000.0)
        .or_else(|| val["durationMs"].as_f64())
        .unwrap_or(0.0);
    if !ok {
        let msg = err_msg();
        eprintln!("run={} duration={:.2}ms", run_id, dur_ms);
        return Err(CloudError::new(
            "function_run_failed",
            msg,
            ExitCode::Unexpected,
        ));
    }

    println!(
        "{}",
        serde_json::to_string_pretty(&val["result"]).unwrap_or_else(|_| "null".to_string())
    );
    eprintln!("run={} duration={:.2}ms", run_id, dur_ms);
    Ok(())
}

/// Entrypoint for `slice cloud fn runs <name> [--limit N] [--json]` (#278).
fn cmd_fn_runs(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut fn_name: Option<String> = None;
    let mut limit: Option<u64> = None;

    let mut i = 0;
    while i < args.len() {
        if let Some(l) = parse_flag_value(args, &mut i, "--limit")? {
            let parsed = l
                .parse::<u64>()
                .map_err(|_| CloudError::usage(format!("invalid --limit '{}'", l)))?;
            limit = Some(parsed);
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud fn runs'",
                args[i]
            )));
        } else if fn_name.is_none() {
            fn_name = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud fn runs'",
                args[i]
            )));
        }
        i += 1;
    }

    let fn_name = fn_name.ok_or_else(|| {
        CloudError::usage("usage: slice cloud fn runs <name> [--limit N] [--json]")
    })?;

    let path = match limit {
        Some(n) => format!("/v1/functions/{}/runs?limit={}", fn_name, n),
        None => format!("/v1/functions/{}/runs", fn_name),
    };

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(&client, &store, &mut auth, &HttpRequest::get(path))?;
    let val: Value = resp.json()?;

    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }

    let runs = val["runs"]
        .as_array()
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();
    if runs.is_empty() {
        println!("No runs recorded for '{}'.", fn_name);
        return Ok(());
    }
    for r in &runs {
        let at = r["at"]
            .as_str()
            .or_else(|| r["createdAt"].as_str())
            .unwrap_or("-");
        let status = if let Some(s) = r["status"].as_str() {
            s.to_string()
        } else if let Some(ok) = r["ok"].as_bool() {
            if ok {
                "ok".to_string()
            } else if let Some(stopped) = r["stopped"].as_str() {
                stopped.to_string()
            } else {
                "error".to_string()
            }
        } else {
            "-".to_string()
        };
        let dur = r["ms"]
            .as_f64()
            .or_else(|| r["durationMs"].as_f64())
            .unwrap_or(0.0);
        let vm_ms = r["vmMs"].as_f64();
        let via = r["via"].as_str().unwrap_or("-");
        let err = r["error"].as_str().unwrap_or("");
        if let Some(vm) = vm_ms {
            if err.is_empty() {
                println!(
                    "{}  {:<8}  {:.2}ms (vm {:.2}ms)  {}",
                    at, status, dur, vm, via
                );
            } else {
                println!(
                    "{}  {:<8}  {:.2}ms (vm {:.2}ms)  {}  {}",
                    at, status, dur, vm, via, err
                );
            }
        } else if err.is_empty() {
            println!("{}  {:<8}  {:.2}ms  {}", at, status, dur, via);
        } else {
            println!("{}  {:<8}  {:.2}ms  {}  {}", at, status, dur, via, err);
        }
    }
    Ok(())
}
