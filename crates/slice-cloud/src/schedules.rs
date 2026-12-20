//! `slice cloud schedules list [FUNCTION]` and `slice cloud schedules preview "<cron>"` (#341).

use crate::auth::{resolve_authenticated_client, send_authenticated};
use crate::cli::{CloudError, GlobalCloudFlags, OutputMode};
use crate::http::HttpRequest;
use serde_json::Value;

/// Percent-encodes a query parameter value per RFC 3986 unreserved characters.
fn encode_query_component(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len() * 3);
    for &b in raw.as_bytes() {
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

/// Entrypoint for `slice cloud schedules <list|preview> [args...]`.
pub fn cmd_schedules(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    if args.is_empty() {
        return Err(CloudError::usage(
            "usage: slice cloud schedules <list [FUNCTION] | preview \"<cron>\">",
        ));
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    match sub {
        "list" => cmd_schedules_list(rest, global, mode),
        "preview" => cmd_schedules_preview(rest, global, mode),
        other => Err(CloudError::usage(format!(
            "unknown 'slice cloud schedules' subcommand '{}'; expected list or preview",
            other
        ))),
    }
}

fn cmd_schedules_list(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut fn_filter: Option<String> = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud schedules list'",
                arg
            )));
        } else if fn_filter.is_none() {
            fn_filter = Some(arg.clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected argument '{}' for 'slice cloud schedules list'",
                arg
            )));
        }
    }

    let path = match &fn_filter {
        Some(name) => format!("/v1/manage/functions/{}/schedules", name),
        None => "/v1/manage/schedules".to_string(),
    };

    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(&client, &store, &mut auth, &HttpRequest::get(path))?;
    let val: Value = resp.json()?;

    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }

    let schedules = val["schedules"]
        .as_array()
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();

    if schedules.is_empty() {
        println!("No schedules configured.");
        return Ok(());
    }

    for s in &schedules {
        let func = s["function"]
            .as_str()
            .or(fn_filter.as_deref())
            .unwrap_or("-");
        let cron = s["cron"].as_str().unwrap_or("-");
        let desc = s["description"].as_str().unwrap_or(cron);
        let enabled = s["enabled"].as_bool().unwrap_or(true);
        let paused_reason = s["pausedReason"].as_str();
        let state = if enabled {
            "on".to_string()
        } else if let Some(reason) = paused_reason {
            format!("paused({})", reason)
        } else {
            "paused".to_string()
        };
        let next_run = s["next"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            .unwrap_or("-");
        let last_run = match s.get("lastRun").and_then(Value::as_object) {
            Some(lr) => {
                let st = lr.get("status").and_then(Value::as_str).unwrap_or("-");
                let at = lr.get("at").and_then(Value::as_str).unwrap_or("-");
                format!("{} ({})", st, at)
            }
            None => "never".to_string(),
        };
        println!(
            "{}  \"{}\" ({})  state={}  next={}  lastRun={}",
            func, cron, desc, state, next_run, last_run
        );
    }
    Ok(())
}

fn cmd_schedules_preview(
    args: &[String],
    global: &GlobalCloudFlags,
    mode: &OutputMode,
) -> Result<(), CloudError> {
    let mut cron_expr: Option<String> = None;
    for arg in args {
        if arg.starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud schedules preview'",
                arg
            )));
        } else if cron_expr.is_none() {
            cron_expr = Some(arg.clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected argument '{}' for 'slice cloud schedules preview' (quote the cron expression)",
                arg
            )));
        }
    }

    let cron = cron_expr
        .ok_or_else(|| CloudError::usage("usage: slice cloud schedules preview \"<cron>\""))?;

    let path = format!(
        "/v1/manage/schedules/preview?cron={}",
        encode_query_component(&cron)
    );
    let (client, store, mut auth) = resolve_authenticated_client(global.profile.as_deref())?;
    let resp = send_authenticated(&client, &store, &mut auth, &HttpRequest::get(path))?;
    let val: Value = resp.json()?;

    if mode.json {
        mode.write_json(&val)?;
        return Ok(());
    }

    if val["valid"].as_bool() == Some(false) {
        let err_msg = val["error"].as_str().unwrap_or("invalid cron expression");
        return Err(CloudError::validation(err_msg));
    }

    let desc = val["description"].as_str().unwrap_or("-");
    let allowed = val["allowed"].as_bool().unwrap_or(true);
    let shortest = val["shortestIntervalMinutes"].as_u64();
    let min_allowed = val["minIntervalMinutes"].as_u64();

    println!("Cron        : {}", val["cron"].as_str().unwrap_or(&cron));
    println!("Description : {}", desc);
    if let Some(next_arr) = val["next"].as_array()
        && !next_arr.is_empty()
    {
        println!("Next runs   :");
        for t in next_arr.iter().take(3) {
            if let Some(ts) = t.as_str() {
                println!("  - {}", ts);
            }
        }
    }
    match (allowed, shortest, min_allowed) {
        (true, Some(s), _) => println!("Plan        : allowed (shortest interval: {}m)", s),
        (true, None, _) => println!("Plan        : allowed"),
        (false, Some(s), Some(m)) => println!(
            "Plan        : NOT allowed (shortest interval {}m < plan minimum {}m)",
            s, m
        ),
        (false, _, _) => println!("Plan        : NOT allowed on current plan"),
    }
    Ok(())
}
