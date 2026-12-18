//! Nested `Slice.evalSandbox` Sub-Isolate Execution and `node:vm` Syntax Validation Host Bindings.

use crate::bindings::helpers::try_adjust_isolate_memory_ctx;
use crate::boa_realm::SavedIsolateContextGuard;
use crate::isolate::{SandboxEvalOptions, SandboxEvalOutcome, SliceIsolate};
use slice_sandbox::CapabilityToken;

pub(super) fn register_sandbox_eval_and_syntax_host_functions(ctx: &mut boa_engine::Context) {
    use boa_engine::{JsValue as BoaVal, NativeFunction, js_string};

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_eval_sandbox"),
        2,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let code = args
                .first()
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();
            let (opts, deny_read, deny_write, deny_virtual, deny_net, deny_exec) =
                parse_sandbox_eval_options_arg(args.get(1), context)?;

            let scope_guard = SavedIsolateContextGuard::enter();

            let mut parent_caps = CapabilityToken::pure_compute();
            if !deny_read {
                for r in &scope_guard.saved_caps.read_prefixes {
                    parent_caps = parent_caps.with_read_prefix(r.clone());
                }
            }
            if !deny_write {
                for w in &scope_guard.saved_caps.write_prefixes {
                    parent_caps = parent_caps.with_write_prefix(w.clone());
                }
            }
            if !deny_virtual {
                for vm in &scope_guard.saved_caps.virtual_mounts {
                    parent_caps = parent_caps.with_virtual_mount(vm.clone());
                }
            }
            if !deny_net {
                for nh in &scope_guard.saved_net_hosts {
                    parent_caps = parent_caps.with_net_host(nh.clone());
                }
                parent_caps =
                    parent_caps.with_allow_private_networks(scope_guard.saved_allow_private_nets);
            }
            for (ek, ev) in &scope_guard.saved_env_map {
                parent_caps = parent_caps.with_env(ek.clone(), ev.clone());
            }
            if !deny_exec {
                for eb in &scope_guard.saved_exec_bins {
                    parent_caps = parent_caps.with_exec_binary(eb.clone());
                }
            }
            for ext in &scope_guard.saved_allowed_extensions {
                parent_caps = parent_caps.with_extension(ext.clone());
            }
            let (parent_allow_cp, parent_max_cp) = scope_guard.saved_checkpoint_cap;
            parent_caps = parent_caps.with_checkpoints(parent_allow_cp);
            if parent_max_cp < u32::MAX {
                let rem_cp = parent_max_cp.saturating_sub(scope_guard.saved_checkpoint_stats.0);
                parent_caps = parent_caps.with_max_checkpoints(Some(rem_cp));
            }
            let parent_rem_fuel = scope_guard
                .saved_fuel_budget
                .1
                .saturating_sub(scope_guard.saved_fuel_budget.0);
            let parent_used_mem = scope_guard.saved_kv_budget.0;
            let parent_limit_mem = scope_guard.saved_kv_budget.1;
            let mut proxy_parent = SliceIsolate::spawn(
                scope_guard.saved_tenant.clone(),
                98,
                parent_caps,
                parent_rem_fuel,
                parent_limit_mem,
            );
            proxy_parent.compartment.memory_used_bytes = parent_used_mem;
            proxy_parent.egress_audit_secrets = scope_guard.saved_egress_secrets.clone();
            proxy_parent.scoped_secrets = scope_guard.saved_scoped_secrets.clone();
            proxy_parent.extensions = scope_guard.saved_extensions.clone();
            let parent_tenant_for_trace = scope_guard.saved_tenant.clone();
            let outcome = if cfg!(debug_assertions) {
                let vfs_owner = crate::boa_realm::BOA_VFS_OWNER_TENANT.with(|o| o.borrow().clone());
                let vfs_snap =
                    crate::boa_realm::BOA_VFS_STATE.with(|v| v.borrow().snapshot_with_fds());
                let (out, new_owner, new_snap) = std::thread::Builder::new()
                    .name("slice-eval-sandbox".to_string())
                    .stack_size(8 * 1024 * 1024)
                    .spawn(move || {
                        crate::boa_realm::BOA_VFS_OWNER_TENANT
                            .with(|o| *o.borrow_mut() = vfs_owner);
                        crate::boa_realm::BOA_VFS_STATE
                            .with(|v| v.borrow_mut().restore_from_snapshot(vfs_snap));
                        let res = proxy_parent.eval_sandbox(&code, opts);
                        let no =
                            crate::boa_realm::BOA_VFS_OWNER_TENANT.with(|o| o.borrow().clone());
                        let ns = crate::boa_realm::BOA_VFS_STATE
                            .with(|v| v.borrow().snapshot_with_fds());
                        (res, no, ns)
                    })
                    .expect("failed to spawn slice-eval-sandbox thread")
                    .join()
                    .expect("slice-eval-sandbox thread panicked");
                crate::boa_realm::BOA_VFS_OWNER_TENANT.with(|o| *o.borrow_mut() = new_owner);
                crate::boa_realm::BOA_VFS_STATE
                    .with(|v| v.borrow_mut().restore_from_snapshot(new_snap));
                out
            } else {
                proxy_parent.eval_sandbox(&code, opts)
            };
            drop(scope_guard);
            if outcome.net_persisted_delta_bytes != 0 {
                let _ = try_adjust_isolate_memory_ctx(outcome.net_persisted_delta_bytes, context);
            }
            if outcome.checkpoints_taken > 0 || outcome.restores_performed > 0 {
                crate::boa_realm::BOA_CHECKPOINT_STATS.with(|s| {
                    let (taken, restored, restore_ns) = s.get();
                    s.set((
                        taken.saturating_add(outcome.checkpoints_taken),
                        restored.saturating_add(outcome.restores_performed),
                        restore_ns.saturating_add(outcome.restore_time_ns),
                    ));
                });
            }
            if outcome.fuel_used > 0 {
                crate::boa_realm::BOA_CHILD_FUEL_USED
                    .with(|cf| cf.set(cf.get().saturating_add(outcome.fuel_used)));
                crate::boa_realm::mark_exec_dirty(crate::boa_realm::EXEC_DIRTY_CHILD_FUEL);
                let remaining_after = crate::boa_realm::BOA_FUEL_BUDGET.with(|f| {
                    let (used, limit) = f.get();
                    let next_used = used.saturating_add(outcome.fuel_used);
                    f.set((next_used, limit));
                    limit.saturating_sub(next_used)
                });
                let cur_loop_limit = context.runtime_limits().loop_iteration_limit();
                if cur_loop_limit > remaining_after {
                    context
                        .runtime_limits_mut()
                        .set_loop_iteration_limit(remaining_after.max(1));
                }
            }
            if !outcome.denied_capabilities.is_empty() {
                crate::boa_realm::mark_exec_dirty(crate::boa_realm::EXEC_DIRTY_CHILD_PROC);
                crate::boa_realm::BOA_DENIED_CAPABILITIES.with(|d| {
                    let mut list = d.borrow_mut();
                    for entry in &outcome.denied_capabilities {
                        if list.len() >= 64 {
                            break;
                        }
                        let prefixed = if entry.starts_with("evalSandbox: ") {
                            entry.clone()
                        } else {
                            format!("evalSandbox: {entry}")
                        };
                        if !list.contains(&prefixed) {
                            list.push(prefixed);
                        }
                    }
                });
            }
            if crate::boa_realm::is_trace_recording_enabled() {
                crate::boa_realm::record_trace_event(
                    "sandbox.eval",
                    "slice.ocap",
                    100,
                    (outcome.total_time_us * 1_000.0).max(1.0) as u64,
                    serde_json::json!({
                        "parent_tenant": parent_tenant_for_trace,
                        "ok": outcome.ok,
                        "fuel_used": outcome.fuel_used,
                        "memory_used_bytes": outcome.memory_used_bytes,
                        "violation": outcome.violation
                    }),
                );
            }

            Ok(sandbox_outcome_to_js_object(outcome, context))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_vm_check_syntax"),
        2,
        NativeFunction::from_fn_ptr(|_this, args, context| {
            let code = args
                .first()
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();
            let filename = args
                .get(1)
                .filter(|v| !v.is_undefined() && !v.is_null())
                .map(|v| v.to_string(context))
                .transpose()?
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_default();
            let path_opt = if filename.is_empty() {
                None
            } else {
                Some(std::path::Path::new(filename.as_str()))
            };
            match slice_cas::check_syntax_source_detailed(&code, path_opt) {
                Ok(()) => Ok(BoaVal::null()),
                Err(diag) => {
                    let msg = format!("{} at line {}, col {}", diag.message, diag.line, diag.col);
                    Ok(BoaVal::from(js_string!(msg)))
                }
            }
        }),
    );
}

fn read_js_string_array_prop(
    obj: &boa_engine::JsObject,
    keys: &[boa_engine::JsString],
    context: &mut boa_engine::Context,
) -> boa_engine::JsResult<(Vec<String>, bool)> {
    for key in keys {
        if !obj.has_own_property(key.clone(), context)? {
            continue;
        }
        let val = obj.get(key.clone(), context)?;
        if let Some(arr_obj) = val.as_object()
            && arr_obj.is_array()
        {
            let len = arr_obj
                .get(boa_engine::js_string!("length"), context)?
                .as_number()
                .map(|n| n.max(0.0) as usize)
                .unwrap_or(0);
            if len == 0 {
                return Ok((Vec::new(), true));
            }
            let mut out = Vec::with_capacity(len.min(64));
            for i in 0..len {
                let elem = arr_obj.get(i, context)?;
                if !elem.is_undefined() && !elem.is_null() {
                    out.push(elem.to_string(context)?.to_std_string_escaped());
                }
            }
            return Ok((out, false));
        }
    }
    Ok((Vec::new(), false))
}

fn parse_sandbox_eval_options_arg(
    arg: Option<&boa_engine::JsValue>,
    context: &mut boa_engine::Context,
) -> boa_engine::JsResult<(SandboxEvalOptions, bool, bool, bool, bool, bool)> {
    use boa_engine::js_string;
    let Some(val) = arg.filter(|v| !v.is_undefined() && !v.is_null()) else {
        return Ok((
            SandboxEvalOptions::default(),
            false,
            false,
            false,
            false,
            false,
        ));
    };

    if let Some(obj) = val.as_object() {
        let mut opts = SandboxEvalOptions::default();

        if obj.has_own_property(js_string!("fuel"), context)? {
            let v = obj.get(js_string!("fuel"), context)?;
            if let Some(n) = v.as_number().filter(|n| n.is_finite()) {
                opts.fuel = Some(n.max(0.0) as u64);
            }
        }

        for mk in [
            js_string!("memoryBytes"),
            js_string!("memory"),
            js_string!("maxMemoryBytes"),
        ] {
            if obj.has_own_property(mk.clone(), context)? {
                let v = obj.get(mk, context)?;
                if let Some(n) = v.as_number().filter(|n| n.is_finite()) {
                    opts.memory_bytes = Some(n.max(0.0) as usize);
                    break;
                }
            }
        }

        if obj.has_own_property(js_string!("tenantId"), context)? {
            let v = obj.get(js_string!("tenantId"), context)?;
            if !v.is_undefined() && !v.is_null() {
                opts.tenant_id = Some(v.to_string(context)?.to_std_string_escaped());
            }
        }

        if obj.has_own_property(js_string!("deterministicSeed"), context)? {
            let v = obj.get(js_string!("deterministicSeed"), context)?;
            if let Some(n) = v.as_number().filter(|n| n.is_finite()) {
                opts.deterministic_seed = Some(n.max(0.0) as u64);
            }
        }

        if obj.has_own_property(js_string!("auditSecret"), context)? {
            let v = obj.get(js_string!("auditSecret"), context)?;
            if !v.is_undefined() && !v.is_null() {
                opts.audit_secret = Some(v.to_string(context)?.to_std_string_escaped());
            }
        }

        let (audit_secrets, _) =
            read_js_string_array_prop(&obj, &[js_string!("auditSecrets")], context)?;
        opts.audit_secrets = audit_secrets;

        for ck in [js_string!("checkpoints"), js_string!("allowCheckpoints")] {
            if obj.has_own_property(ck.clone(), context)? {
                let v = obj.get(ck, context)?;
                if let Some(b) = v.as_boolean() {
                    opts.checkpoints = Some(b);
                    break;
                }
            }
        }

        if obj.has_own_property(js_string!("maxCheckpoints"), context)? {
            let v = obj.get(js_string!("maxCheckpoints"), context)?;
            if let Some(n) = v.as_number().filter(|n| n.is_finite()) {
                opts.max_checkpoints = Some(n.max(0.0) as u32);
            }
        }

        for tk in [
            js_string!("timeoutMs"),
            js_string!("wallClockMs"),
            js_string!("maxWallClockMs"),
        ] {
            if obj.has_own_property(tk.clone(), context)? {
                let v = obj.get(tk, context)?;
                if let Some(n) = v.as_number().filter(|n| n.is_finite()) {
                    opts.timeout_ms = Some(n.max(0.0) as u64);
                    break;
                }
            }
        }

        let (allow_read, deny_read) = read_js_string_array_prop(
            &obj,
            &[
                js_string!("allowRead"),
                js_string!("readPrefixes"),
                js_string!("fsRead"),
            ],
            context,
        )?;
        opts.allow_read = allow_read;

        let (allow_write, deny_write) = read_js_string_array_prop(
            &obj,
            &[
                js_string!("allowWrite"),
                js_string!("writePrefixes"),
                js_string!("fsWrite"),
            ],
            context,
        )?;
        opts.allow_write = allow_write;

        let (virtual_mounts, deny_virtual) = read_js_string_array_prop(
            &obj,
            &[js_string!("virtualMounts"), js_string!("virtualMount")],
            context,
        )?;
        opts.virtual_mounts = virtual_mounts;

        let (allow_net, deny_net) = read_js_string_array_prop(
            &obj,
            &[js_string!("allowNet"), js_string!("netHosts")],
            context,
        )?;
        opts.allow_net = allow_net;

        for key in [
            js_string!("allowPrivateNetworks"),
            js_string!("allow_private_networks"),
        ] {
            if obj.has_own_property(key.clone(), context)? {
                let v = obj.get(key, context)?;
                if let Some(b) = v.as_boolean() {
                    opts.allow_private_networks = Some(b);
                    break;
                }
            }
        }

        let (allow_exec, deny_exec) = read_js_string_array_prop(
            &obj,
            &[js_string!("allowExec"), js_string!("execBinaries")],
            context,
        )?;
        opts.allow_exec = allow_exec;

        let (allow_ext, _) = read_js_string_array_prop(
            &obj,
            &[
                js_string!("allowExt"),
                js_string!("allowExtensions"),
                js_string!("extensions"),
            ],
            context,
        )?;
        opts.allow_ext = allow_ext;

        let (allow_env, _) = read_js_string_array_prop(
            &obj,
            &[js_string!("allowEnv"), js_string!("envKeys")],
            context,
        )?;
        opts.allow_env = allow_env;

        return Ok((
            opts,
            deny_read,
            deny_write,
            deny_virtual,
            deny_net,
            deny_exec,
        ));
    }

    let opts_json = val.to_string(context)?.to_std_string_escaped();
    if opts_json == "{}" || opts_json.is_empty() {
        Ok((
            SandboxEvalOptions::default(),
            false,
            false,
            false,
            false,
            false,
        ))
    } else if !opts_json.contains("[]") {
        Ok((
            serde_json::from_str::<SandboxEvalOptions>(&opts_json).unwrap_or_default(),
            false,
            false,
            false,
            false,
            false,
        ))
    } else if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(&opts_json) {
        let has_empty_arr = |keys: &[&str]| -> bool {
            json_val.as_object().is_some_and(|o| {
                keys.iter().any(|k| {
                    o.get(*k)
                        .and_then(|v| v.as_array())
                        .is_some_and(|a| a.is_empty())
                })
            })
        };
        let dr = has_empty_arr(&["allowRead", "readPrefixes", "fsRead"]);
        let dw = has_empty_arr(&["allowWrite", "writePrefixes", "fsWrite"]);
        let dv = has_empty_arr(&["virtualMounts", "virtualMount"]);
        let dn = has_empty_arr(&["allowNet", "netHosts"]);
        let de = has_empty_arr(&["allowExec", "execBinaries"]);
        let parsed: SandboxEvalOptions = serde_json::from_value(json_val).unwrap_or_default();
        Ok((parsed, dr, dw, dv, dn, de))
    } else {
        Ok((
            SandboxEvalOptions::default(),
            false,
            false,
            false,
            false,
            false,
        ))
    }
}

fn sandbox_outcome_to_js_object(
    outcome: SandboxEvalOutcome,
    context: &mut boa_engine::Context,
) -> boa_engine::JsValue {
    use boa_engine::{
        JsValue as BoaVal, js_string, object::ObjectInitializer, property::Attribute,
    };

    let stdout_arr = boa_engine::object::builtins::JsArray::from_iter(
        outcome
            .stdout
            .into_iter()
            .map(|line| BoaVal::from(js_string!(line))),
        context,
    );
    let ret_json_val = match outcome.return_json {
        Some(s) => BoaVal::from(js_string!(s)),
        None => BoaVal::null(),
    };
    let err_val = match outcome.error {
        Some(s) => BoaVal::from(js_string!(s)),
        None => BoaVal::null(),
    };
    let viol_val = match outcome.violation {
        Some(s) => BoaVal::from(js_string!(s)),
        None => BoaVal::null(),
    };
    let denied_caps_arr = boa_engine::object::builtins::JsArray::from_iter(
        outcome
            .denied_capabilities
            .into_iter()
            .map(|entry| BoaVal::from(js_string!(entry))),
        context,
    );
    let exit_code_val = match outcome.exit_code {
        Some(c) => BoaVal::from(c),
        None => BoaVal::null(),
    };
    let attr = Attribute::WRITABLE | Attribute::ENUMERABLE | Attribute::CONFIGURABLE;

    ObjectInitializer::new(context)
        .property(js_string!("ok"), outcome.ok, attr)
        .property(js_string!("exitCode"), exit_code_val, attr)
        .property(js_string!("processExited"), outcome.process_exited, attr)
        .property(js_string!("stdout"), stdout_arr, attr)
        .property(
            js_string!("returnValue"),
            js_string!(outcome.return_value),
            attr,
        )
        .property(js_string!("returnJson"), ret_json_val, attr)
        .property(js_string!("error"), err_val, attr)
        .property(js_string!("violation"), viol_val, attr)
        .property(js_string!("deniedCapabilities"), denied_caps_arr, attr)
        .property(js_string!("fuelUsed"), outcome.fuel_used as f64, attr)
        .property(
            js_string!("childFuelUsed"),
            outcome.child_fuel_used as f64,
            attr,
        )
        .property(
            js_string!("memoryUsedBytes"),
            outcome.memory_used_bytes as f64,
            attr,
        )
        .property(
            js_string!("peakMemoryBytes"),
            outcome.peak_memory_bytes as f64,
            attr,
        )
        .property(
            js_string!("spawnTimeNs"),
            outcome.spawn_time_ns as f64,
            attr,
        )
        .property(
            js_string!("compileTimeNs"),
            outcome.compile_time_ns as f64,
            attr,
        )
        .property(js_string!("execTimeNs"), outcome.exec_time_ns as f64, attr)
        .property(js_string!("totalTimeUs"), outcome.total_time_us, attr)
        .property(
            js_string!("checkpointsTaken"),
            f64::from(outcome.checkpoints_taken),
            attr,
        )
        .property(
            js_string!("restoresPerformed"),
            f64::from(outcome.restores_performed),
            attr,
        )
        .property(
            js_string!("restoreTimeNs"),
            outcome.restore_time_ns as f64,
            attr,
        )
        .build()
        .into()
}
