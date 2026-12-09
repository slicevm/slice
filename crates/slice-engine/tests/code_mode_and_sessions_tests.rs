use crate::{
    ExtError, HostToolConfig, HostToolSet, SessionConfig, SessionStepOptions, SliceIsolate,
    SliceSession,
};
use serde_json::json;
use slice_sandbox::{CapabilityToken, SandboxViolation};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn test_issue_307_host_tools_sync_async_and_typed_inputs() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_sync = Arc::clone(&calls);
    let calls_async = Arc::clone(&calls);

    let tools = Arc::new(
        HostToolSet::new()
            .tool("lookupOrder", move |ctx, arg| {
                calls_sync.fetch_add(1, Ordering::Relaxed);
                let id = arg.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                Ok(json!({
                    "id": id,
                    "tenant": ctx.tenant_id,
                    "total": id * 10,
                    "items": ["widget", "gadget"]
                }))
            })
            .async_tool("fetchCustomer", move |_ctx, arg| {
                let c = Arc::clone(&calls_async);
                async move {
                    c.fetch_add(1, Ordering::Relaxed);
                    let id = arg.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
                    Ok(json!({ "customerId": id, "tier": "enterprise" }))
                }
            }),
    );

    let caps = CapabilityToken::pure_compute().with_extension("tools");
    let mut iso = SliceIsolate::spawn(
        "tenant-307-sync-async",
        1,
        caps,
        5_000_000,
        32 * 1024 * 1024,
    );
    iso.set_host_tools(tools);
    iso.set_input("orderId", json!(42));
    iso.set_input("discount", json!(0.1));

    let code = r#"
        const order: { id: number; total: number; tenant: string } = lookupOrder({ id: orderId });
        const customer = await fetchCustomer({ id: 7 });
        const viaExt = Slice.ext.tools.lookupOrder({ id: 2 });
        const discounted = Math.round(order.total * (1 - discount));
        ({
            orderId: order.id,
            discounted,
            tenant: order.tenant,
            tier: customer.tier,
            viaExtTotal: viaExt.total
        });
    "#;

    let metrics = iso
        .execute_code_mode(code)
        .expect("code mode execution should succeed");
    assert_eq!(calls.load(Ordering::Relaxed), 3);
    assert!(
        metrics.fuel_consumed >= 1500,
        "tool calls should charge fuel"
    );

    let ret_json: serde_json::Value =
        serde_json::from_str(iso.last_return_json().expect("return_json captured"))
            .expect("valid JSON");
    assert_eq!(ret_json["orderId"], 42);
    assert_eq!(ret_json["discounted"].as_f64(), Some(378.0));
    assert_eq!(ret_json["tenant"], "tenant-307-sync-async");
    assert_eq!(ret_json["tier"], "enterprise");
    assert_eq!(ret_json["viaExtTotal"], 20);
}

#[test]
fn test_issue_307_host_tools_fail_closed_err_slice_ext_denied() {
    let tools = Arc::new(
        HostToolSet::new()
            .tool("lookupOrder", |_ctx, arg| {
                Ok(json!({ "ok": true, "arg": arg }))
            })
            .tool("deleteUser", |_ctx, _arg| Ok(json!({ "deleted": true }))),
    );

    // Grant ONLY method-scoped `tools.lookupOrder`.
    let caps = CapabilityToken::pure_compute().with_extension("tools.lookupOrder");
    let mut iso = SliceIsolate::spawn("tenant-307-ocap", 2, caps, 5_000_000, 32 * 1024 * 1024);
    iso.set_host_tools(Arc::clone(&tools));

    let code = r#"
        const allowed = lookupOrder({ id: 9 });
        let deleteErr = "";
        try {
            deleteUser({ id: 1 });
        } catch (e: any) {
            deleteErr = String(e.code || "") + ":" + String(e.message || e);
        }
        let unknownErr = "";
        try {
            Slice.ext.tools.nonExistent({ id: 1 });
        } catch (e: any) {
            unknownErr = String(e.code || "") + ":" + String(e.message || e);
        }
        ({ allowedOk: allowed.ok, deleteErr, unknownErr });
    "#;

    let metrics = iso
        .execute_code_mode(code)
        .expect("caught OCap denials should complete cleanly");
    let ret: serde_json::Value =
        serde_json::from_str(iso.last_return_json().expect("return_json")).unwrap();
    assert_eq!(ret["allowedOk"], true);
    assert!(
        ret["deleteErr"]
            .as_str()
            .unwrap()
            .contains("ERR_SLICE_EXT_DENIED"),
        "ungranted tool must fail closed with ERR_SLICE_EXT_DENIED: {}",
        ret["deleteErr"]
    );
    assert!(
        ret["unknownErr"]
            .as_str()
            .unwrap()
            .contains("ERR_SLICE_EXT_DENIED"),
        "unregistered tool must fail closed with ERR_SLICE_EXT_DENIED: {}",
        ret["unknownErr"]
    );
    assert!(
        metrics
            .denied_capabilities
            .iter()
            .any(|d| d.contains("tools.deleteUser")),
        "denied_capabilities should audit tools.deleteUser: {:?}",
        metrics.denied_capabilities
    );

    // Zero-grant isolate must also fail closed on `lookupOrder`.
    let mut zero_iso = SliceIsolate::spawn(
        "tenant-307-zero",
        3,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    );
    zero_iso.set_host_tools(tools);
    let err = zero_iso
        .execute_code_mode("lookupOrder({ id: 1 })")
        .expect_err("ungranted tool call must fail closed");
    assert!(matches!(err, SandboxViolation::ExtensionDenied { .. }));
}

#[test]
fn test_issue_307_host_tools_exceptions_panics_dlp_and_global_quarantine() {
    let secret = "sk-live-secret-307-do-not-leak";
    let secret_for_return = secret.to_string();
    let secret_for_err = secret.to_string();

    let tools = Arc::new(
        HostToolSet::new()
            .tool("failSoft", |_ctx, _arg| {
                Err(ExtError::Message("order not found".to_string()))
            })
            .tool(
                "panicTool",
                |_ctx, _arg| -> Result<serde_json::Value, ExtError> {
                    panic!("internal postgres connection string leaked");
                },
            )
            .tool("leakInReturn", move |_ctx, _arg| {
                Ok(json!({ "leaked": secret_for_return }))
            })
            .tool("leakInError", move |_ctx, _arg| {
                Err(ExtError::Message(format!("db error: {secret_for_err}")))
            })
            .tool_with_config(
                "smallArg",
                HostToolConfig::new().with_max_arg_bytes(16),
                |_ctx, arg| Ok(arg),
            ),
    );

    // 1. Soft error & host panic propagate cleanly without leaking host panic internals.
    let caps = CapabilityToken::pure_compute().with_extension("tools");
    let mut iso = SliceIsolate::spawn(
        "tenant-307-err",
        4,
        caps.clone(),
        5_000_000,
        32 * 1024 * 1024,
    );
    iso.set_host_tools(Arc::clone(&tools));
    iso.set_input("customSecretInput", json!("only-for-this-isolate"));

    let code = r#"
        let softMsg = "";
        try { failSoft({}); } catch (e: any) { softMsg = String(e.message || e); }
        let panicMsg = "";
        try { panicTool({}); } catch (e: any) { panicMsg = String(e.message || e); }
        let argBoundMsg = "";
        try { smallArg({ data: "0123456789abcdefghijklmnopqrstuvwxyz" }); } catch (e: any) { argBoundMsg = String(e.message || e); }
        ({ softMsg, panicMsg, argBoundMsg, inputVal: customSecretInput });
    "#;
    iso.execute_code_mode(code)
        .expect("caught errors should succeed");
    let ret: serde_json::Value = serde_json::from_str(iso.last_return_json().unwrap()).unwrap();
    assert_eq!(ret["softMsg"], "order not found");
    assert_eq!(ret["panicMsg"], "host tool execution failed");
    assert!(!ret["panicMsg"].as_str().unwrap().contains("postgres"));
    assert!(
        ret["argBoundMsg"]
            .as_str()
            .unwrap()
            .contains("max_arg_bytes")
    );
    assert_eq!(ret["inputVal"], "only-for-this-isolate");

    // 2. Subsequent isolate on the same thread must NOT see leaked globals from previous isolate.
    let mut clean_iso = SliceIsolate::spawn(
        "tenant-307-clean",
        5,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    );
    clean_iso
        .execute_code_mode("({ hasTool: typeof failSoft, hasInput: typeof customSecretInput })")
        .expect("clean isolate runs");
    let clean_ret: serde_json::Value =
        serde_json::from_str(clean_iso.last_return_json().unwrap()).unwrap();
    assert_eq!(clean_ret["hasTool"], "undefined");
    assert_eq!(clean_ret["hasInput"], "undefined");

    // 3. Egress DLP blocks secret in tool return payload.
    let mut dlp_ret_iso = SliceIsolate::spawn(
        "tenant-307-dlp-ret",
        6,
        caps.clone(),
        5_000_000,
        32 * 1024 * 1024,
    );
    dlp_ret_iso.set_host_tools(Arc::clone(&tools));
    dlp_ret_iso.add_egress_audit_secret(secret);
    let err = dlp_ret_iso
        .execute_code_mode("leakInReturn({})")
        .expect_err("DLP must block secret returned from host tool");
    assert!(matches!(
        err,
        SandboxViolation::EgressSecretLeakBlocked { .. }
    ));

    // 4. Egress DLP blocks secret in tool error message.
    let mut dlp_err_iso =
        SliceIsolate::spawn("tenant-307-dlp-err", 7, caps, 5_000_000, 32 * 1024 * 1024);
    dlp_err_iso.set_host_tools(tools);
    dlp_err_iso.add_egress_audit_secret(secret);
    let err = dlp_err_iso
        .execute_code_mode("try { leakInError({}); } catch (e) { 'caught'; }")
        .expect_err("DLP must block secret in host tool error message");
    assert!(matches!(
        err,
        SandboxViolation::EgressSecretLeakBlocked { .. }
    ));
}

#[test]
fn test_issue_308_session_multiturn_bindings_vfs_kv_and_tla() {
    let tools = Arc::new(
        HostToolSet::new().async_tool("lookupOrder", |_ctx, arg| async move {
            let id = arg.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            Ok(json!({ "id": id, "total": id * 5 }))
        }),
    );

    let caps = CapabilityToken::pure_compute()
        .with_virtual_mount("/work")
        .with_extension("tools");

    let mut session = SliceSession::new(
        SessionConfig::new("tenant-308-multiturn")
            .with_capabilities(caps)
            .with_fuel_limit(5_000_000)
            .with_host_tools(tools)
            .with_input("multiplier", json!(2)),
    );

    // Step 1: define top-level `const` bindings, write VFS file, write `Slice.kv`.
    let s1 = session.eval_step(
        r#"
        const fs = require("node:fs");
        const data: number[] = [10, 20, 30];
        fs.writeFileSync("/work/notes.txt", "step-1-ok");
        Slice.kv.set("stage", "one");
        console.log("step1-done");
        data.length;
        "#,
    );
    assert!(s1.ok, "step 1 failed: {:?}", s1.error);
    assert_eq!(s1.step_index, 1);
    assert_eq!(s1.stdout, vec!["step1-done"]);
    assert_eq!(s1.return_json.as_deref(), Some("3"));

    // Step 2: reuse `data`, `multiplier`, VFS file, and `Slice.kv`.
    let s2 = session.eval_step(
        r#"
        const doubled = data.map((x: number) => x * multiplier);
        const note = fs.readFileSync("/work/notes.txt", "utf8");
        const stage = Slice.kv.get("stage");
        ({ doubled, note, stage });
        "#,
    );
    assert!(s2.ok, "step 2 failed: {:?}", s2.error);
    assert_eq!(s2.step_index, 2);
    assert!(s2.stdout.is_empty(), "stdout must be scoped per step");
    let v2: serde_json::Value = serde_json::from_str(s2.return_json.as_deref().unwrap()).unwrap();
    assert_eq!(v2["doubled"], json!([20, 40, 60]));
    assert_eq!(v2["note"], "step-1-ok");
    assert_eq!(v2["stage"], "one");

    // Step 3: top-level `await` host tool call that declares `const order = await ...`.
    let s3 = session.eval_step(
        r#"
        const order = await lookupOrder({ id: 42 });
        order.total;
        "#,
    );
    assert!(s3.ok, "step 3 TLA failed: {:?}", s3.error);
    assert_eq!(s3.return_json.as_deref(), Some("210"));

    // Step 4: reference `order` persisted from top-level `await` step AND `doubled` from step 2.
    let s4 = session.eval_step("order.total + doubled[0]");
    assert!(s4.ok, "step 4 failed: {:?}", s4.error);
    assert_eq!(s4.return_json.as_deref(), Some("230"));
    assert!(session.total_fuel_used() > 0);
}

#[test]
fn test_issue_308_session_checkpoint_and_auto_rollback_on_trap() {
    let caps = CapabilityToken::pure_compute().with_virtual_mount("/work");
    let mut session = SliceSession::new(
        SessionConfig::new("tenant-308-rollback")
            .with_capabilities(caps)
            .with_fuel_limit(500_000)
            .with_step_fuel_limit(5_000)
            .with_auto_rollback(true),
    );

    // Step 1: seed baseline VFS + KV state.
    let s1 = session.eval_step(
        r#"
        const fs = require("node:fs");
        fs.writeFileSync("/work/state.txt", "v1");
        Slice.kv.set("counter", "10");
        "seeded";
        "#,
    );
    assert!(s1.ok, "step 1 failed: {:?}", s1.error);

    // Explicit checkpoint -> mutate -> restore.
    let cp = session.checkpoint();
    let s2 = session.eval_step(
        r#"
        fs.writeFileSync("/work/state.txt", "v2-dirty");
        Slice.kv.set("counter", "999");
        "mutated";
        "#,
    );
    assert!(s2.ok, "step 2 failed: {:?}", s2.error);
    assert!(session.restore(cp), "explicit restore should succeed");
    assert!(session.last_restore_time_ns() > 0);

    let s3 = session.eval_step(
        r#"({ file: fs.readFileSync("/work/state.txt", "utf8"), counter: Slice.kv.get("counter") })"#,
    );
    assert!(s3.ok, "step 3 failed: {:?}", s3.error);
    let v3: serde_json::Value = serde_json::from_str(s3.return_json.as_deref().unwrap()).unwrap();
    assert_eq!(v3["file"], "v1");
    assert_eq!(v3["counter"], "10");

    // Step 4: mutate VFS + KV and then hit per-step CPU fuel trap (`while (true) {}`).
    let s4 = session.eval_step(
        r#"
        fs.writeFileSync("/work/state.txt", "corrupted-before-trap");
        Slice.kv.set("counter", "666");
        while (true) {}
        "#,
    );
    assert!(!s4.ok, "infinite loop step must fail");
    assert!(s4.violation.is_some(), "fuel exhaustion violation expected");
    assert!(
        s4.rolled_back,
        "auto_rollback_on_error must roll back VFS + KV"
    );
    assert!(s4.restore_time_ns > 0);
    assert!(
        session.remaining_fuel() > 100_000,
        "per-step fuel trap must preserve remaining cumulative session fuel"
    );

    // Step 5: verify state was restored cleanly AND session is still healthy for retries.
    let s5 = session.eval_step(
        r#"({ file: fs.readFileSync("/work/state.txt", "utf8"), counter: Slice.kv.get("counter") })"#,
    );
    assert!(s5.ok, "step 5 retry failed: {:?}", s5.error);
    let v5: serde_json::Value = serde_json::from_str(s5.return_json.as_deref().unwrap()).unwrap();
    assert_eq!(v5["file"], "v1");
    assert_eq!(v5["counter"], "10");

    // Step 6: mutate VFS + KV and throw an uncaught JS error -> auto-rollback must also trigger.
    let s6 = session.eval_step_with_options(
        r#"
        fs.writeFileSync("/work/state.txt", "corrupted-before-throw");
        Slice.kv.set("counter", "777");
        throw new Error("boom");
        "#,
        SessionStepOptions {
            auto_rollback: Some(true),
            ..Default::default()
        },
    );
    assert!(!s6.ok);
    assert!(s6.rolled_back);
    assert!(s6.error.as_deref().unwrap_or("").contains("boom"));

    let s7 = session.eval_step(
        r#"({ file: fs.readFileSync("/work/state.txt", "utf8"), counter: Slice.kv.get("counter") })"#,
    );
    assert!(s7.ok);
    let v7: serde_json::Value = serde_json::from_str(s7.return_json.as_deref().unwrap()).unwrap();
    assert_eq!(v7["file"], "v1");
    assert_eq!(v7["counter"], "10");
}

#[test]
fn test_issue_308_session_cross_session_isolation_interleaved() {
    let caps_a = CapabilityToken::pure_compute().with_virtual_mount("/work");
    let caps_b = CapabilityToken::pure_compute().with_virtual_mount("/work");

    let mut session_a =
        SliceSession::new(SessionConfig::new("tenant-308-iso-a").with_capabilities(caps_a));
    let mut session_b =
        SliceSession::new(SessionConfig::new("tenant-308-iso-b").with_capabilities(caps_b));

    // Session A writes binding, VFS, and KV.
    let a1 = session_a.eval_step(
        r#"
        const fs = require("node:fs");
        const secret = "alpha";
        fs.writeFileSync("/work/file.txt", "from-a");
        Slice.kv.set("k", "a");
        "a1";
        "#,
    );
    assert!(a1.ok, "a1 failed: {:?}", a1.error);

    // Session B on the exact same thread must see ZERO state from Session A.
    let b1_check = session_b.eval_step(
        r#"
        const fs = require("node:fs");
        ({
            hadSecret: typeof secret !== "undefined",
            hadFile: fs.existsSync("/work/file.txt"),
            hadKv: Slice.kv.get("k")
        });
        "#,
    );
    assert!(b1_check.ok, "b1_check failed: {:?}", b1_check.error);
    let vb1: serde_json::Value =
        serde_json::from_str(b1_check.return_json.as_deref().unwrap()).unwrap();
    assert_eq!(vb1["hadSecret"], false);
    assert_eq!(vb1["hadFile"], false);
    assert_eq!(vb1["hadKv"], serde_json::Value::Null);

    let b1 = session_b.eval_step(
        r#"
        const secret = "beta";
        fs.writeFileSync("/work/file.txt", "from-b");
        Slice.kv.set("k", "b");
        "b1";
        "#,
    );
    assert!(b1.ok, "b1 failed: {:?}", b1.error);

    // Session A resumes and sees ONLY its own binding, VFS, and KV.
    let a2 = session_a.eval_step(
        r#"({ secret, file: fs.readFileSync("/work/file.txt", "utf8"), kv: Slice.kv.get("k") })"#,
    );
    assert!(a2.ok, "a2 failed: {:?}", a2.error);
    let va2: serde_json::Value = serde_json::from_str(a2.return_json.as_deref().unwrap()).unwrap();
    assert_eq!(va2["secret"], "alpha");
    assert_eq!(va2["file"], "from-a");
    assert_eq!(va2["kv"], "a");

    // Session B resumes and sees ONLY its own binding, VFS, and KV.
    let b2 = session_b.eval_step(
        r#"({ secret, file: fs.readFileSync("/work/file.txt", "utf8"), kv: Slice.kv.get("k") })"#,
    );
    assert!(b2.ok, "b2 failed: {:?}", b2.error);
    let vb2: serde_json::Value = serde_json::from_str(b2.return_json.as_deref().unwrap()).unwrap();
    assert_eq!(vb2["secret"], "beta");
    assert_eq!(vb2["file"], "from-b");
    assert_eq!(vb2["kv"], "b");
}
