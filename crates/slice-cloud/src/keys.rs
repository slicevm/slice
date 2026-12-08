//! `slice cloud keys list|create|revoke` (#278).

use crate::auth::{resolve_authenticated_client, send_authenticated};
use crate::cli::{CloudError, GlobalCloudFlags, OutputMode, parse_flag_value};
use crate::http::{CloudHttpClient, HttpRequest};
use serde_json::{Map, Value, json};
use std::io::Write;

/// Entrypoint for `slice cloud keys <list|create|revoke>`.
pub fn cmd_keys(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.is_empty() {
        return Err(CloudError::usage(
            "usage: slice cloud keys <list|create|revoke> [options]",
        ));
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    match sub {
        "list" => cmd_keys_list(rest, global, mode),
        "create" => cmd_keys_create(rest, global, mode),
        "revoke" => cmd_keys_revoke(rest, global, mode),
        other => Err(CloudError::usage(format!(
            "unknown 'slice cloud keys' subcommand '{}'",
            other
        ))),
    }
}

fn cmd_keys_list(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if let Some(bad) = args.first() {
        return Err(CloudError::usage(format!(
            "unexpected argument '{}' for 'slice cloud keys list'",
            bad
        )));
    }
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(
        &client,
        &store,
        &mut auth,
        &HttpRequest::get("/v1/manage/keys"),
    )?;
    let val: Value = resp.json()?;
    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }
    let keys = val["keys"]
        .as_array()
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();
    if keys.is_empty() {
        println!("No API keys found.");
        return Ok(());
    }
    for k in &keys {
        let id = k["id"].as_str().unwrap_or("-");
        let name = k["name"].as_str().unwrap_or("-");
        let kind = k["kind"].as_str().unwrap_or("-");
        let prefix = k["start"]
            .as_str()
            .or_else(|| k["prefix"].as_str())
            .unwrap_or("slice_live_...");
        let scopes = k["scopes"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .unwrap_or_default();
        let expires = k["expiresAt"].as_str().unwrap_or("never");
        println!(
            "{}  {}  kind={}  {}  scopes=[{}]  expires={}",
            id, name, kind, prefix, scopes, expires
        );
    }
    Ok(())
}

fn cmd_keys_create(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut name: Option<String> = None;
    let mut scopes: Vec<String> = Vec::new();
    let mut expires_days: Option<u64> = None;
    let mut allow_full_access = false;

    let mut i = 0;
    while i < args.len() {
        if let Some(s) = parse_flag_value(args, &mut i, "--scopes")? {
            for part in s.split([',', ' ']) {
                let p = part.trim();
                if !p.is_empty() {
                    scopes.push(p.to_string());
                }
            }
        } else if args[i] == "--deploy" {
            for sc in ["functions:write", "mcp:write", "account:read"] {
                scopes.push(sc.to_string());
            }
        } else if let Some(fn_name) = parse_flag_value(args, &mut i, "--invoke")? {
            if fn_name.is_empty() {
                return Err(CloudError::usage("--invoke requires a function name"));
            }
            scopes.push(format!("functions:invoke:{}", fn_name));
        } else if let Some(srv) = parse_flag_value(args, &mut i, "--mcp")? {
            if srv.is_empty() {
                return Err(CloudError::usage("--mcp requires a server name or id"));
            }
            scopes.push(format!("mcp:{}", srv));
        } else if let Some(days) = parse_flag_value(args, &mut i, "--expires-days")? {
            let parsed = days
                .parse::<u64>()
                .map_err(|_| CloudError::usage(format!("invalid --expires-days '{}'", days)))?;
            if parsed == 0 {
                return Err(CloudError::usage("--expires-days must be >= 1"));
            }
            expires_days = Some(parsed);
        } else if args[i] == "--allow-full-access" {
            allow_full_access = true;
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud keys create'",
                args[i]
            )));
        } else if name.is_none() {
            name = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud keys create'",
                args[i]
            )));
        }
        i += 1;
    }

    let name = name.ok_or_else(|| {
        CloudError::usage(
            "usage: slice cloud keys create <name> (--scopes <list> | --deploy | --invoke <fn> | --mcp <server>) [--expires-days N]",
        )
    })?;

    if scopes.is_empty() {
        return Err(CloudError::usage(
            "at least one scope is required (--scopes, --deploy, --invoke <fn>, or --mcp <server>)",
        ));
    }

    if scopes.iter().any(|s| s == "*") && !allow_full_access {
        return Err(CloudError::usage(
            "refusing to create a wildcard '*' full-access key without --allow-full-access",
        ));
    }

    // Deduplicate scopes while preserving order.
    let mut deduped = Vec::with_capacity(scopes.len());
    for sc in scopes {
        if !deduped.contains(&sc) {
            deduped.push(sc);
        }
    }

    let mut body = Map::new();
    body.insert("name".to_string(), json!(name));
    body.insert("scopes".to_string(), json!(deduped));
    if let Some(days) = expires_days {
        body.insert("expiresDays".to_string(), json!(days));
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    if (allow_full_access || deduped.iter().any(|s| s == "*")) && !auth.is_api_key() {
        return Err(CloudError::auth(
            "full_access_requires_api_key",
            "CLI login sessions cannot grant full access (*); use a full-access key in SLICE_API_KEY, or create it in the console",
        ));
    }
    let req = HttpRequest::post_json("/v1/manage/keys", &Value::Object(body))?
        .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
    let resp = send_authenticated(&client, &store, &mut auth, &req)?;
    let val: Value = resp.json()?;

    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }

    let secret = val["secret"]
        .as_str()
        .or_else(|| val["key"].as_str())
        .unwrap_or("");
    // Print the secret exactly once to stdout; send the warning note to stderr.
    println!("{}", secret);
    eprintln!(
        "Created API key '{}' (scopes: {}). Save this secret now; it will not be shown again.",
        name,
        deduped.join(", ")
    );
    Ok(())
}

fn cmd_keys_revoke(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.len() != 1 || args[0].starts_with('-') {
        return Err(CloudError::usage(
            "usage: slice cloud keys revoke <name-or-id>",
        ));
    }
    let target = &args[0];

    if !mode.check_destructive_confirmation(&format!("revoke API key '{}'", target))? {
        eprint!("Revoke API key '{}'? [y/N]: ", target);
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            return Err(CloudError::usage("revoke cancelled"));
        }
    }

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let req = HttpRequest::post_json(
        format!(
            "/v1/manage/keys/{}/revoke",
            crate::mcp::encode_segment(target)
        ),
        &json!({}),
    )?
    .with_idempotency_key(CloudHttpClient::generate_idempotency_key());
    let resp = send_authenticated(&client, &store, &mut auth, &req)?;
    let val: Value = if resp.body.is_empty() {
        json!({ "revoked": true, "key": target })
    } else {
        resp.json()
            .unwrap_or_else(|_| json!({ "revoked": true, "key": target }))
    };

    if mode.json {
        mode.write_json(&val)?;
    } else {
        println!("Revoked API key '{}'.", target);
    }
    Ok(())
}
