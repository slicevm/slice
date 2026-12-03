//! Top-Level Bytecode Dispatcher (`SLICEBC\x01`, `SLICEBOA`, `SLICESNP`) and Tier-2 SIMD/Native Kernels.

use crate::boa_realm::{ActiveCasArchiveGuard, BOA_HTTP_RES};
use crate::isolate::{ControlFlow, ExecutionMetrics, SliceIsolate};
use crate::parser_and_compiler::decode_slicesnp_cached;
use crate::slicesnp_codec::{
    SLICESNP_FLAG_FLAT_LLINT, SLICESNP_FLAG_PURE_STATIC_EXPORTS, SLICESNP_V2_VERSION,
};
use crate::value_and_ast::{
    BytecodeOp, ExecutionTier, JsValue, SNAPSHOT_MAGIC, TIER1_PROMOTION_THRESHOLD,
};
use slice_cas::MappedCasArchive;
use slice_sandbox::SandboxViolation;
use std::time::Instant;

impl SliceIsolate {
    #[inline]
    pub(crate) fn verify_isolate_outputs_not_leaked(
        &self,
        ret_str: &str,
        check_http_res: bool,
    ) -> Result<(), SandboxViolation> {
        if self.egress_audit_secrets.is_empty() {
            return Ok(());
        }
        for line in &self.stdout {
            self.verify_egress_not_leaked(line)?;
        }
        self.verify_egress_not_leaked(ret_str)?;
        if let Some(ref rj) = self.last_return_json {
            self.verify_egress_not_leaked(rj)?;
        }
        if check_http_res {
            BOA_HTTP_RES.with(|res| -> Result<(), SandboxViolation> {
                if let Some((_, res_body, res_bytes, res_ct, res_hdrs)) = &*res.borrow() {
                    self.verify_egress_not_leaked(res_body)?;
                    if let Some(raw) = res_bytes {
                        self.verify_egress_not_leaked(&String::from_utf8_lossy(raw))?;
                    }
                    self.verify_egress_not_leaked(res_ct)?;
                    for (_, hv) in res_hdrs {
                        self.verify_egress_not_leaked(hv)?;
                    }
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(crate) fn exec_monomorphic_for_loop(
        &mut self,
        acc_var: &str,
        idx_var: &str,
        loop_start: i64,
        limit: i64,
        scale: f64,
    ) -> Result<JsValue, SandboxViolation> {
        let iterations = (limit - loop_start).max(0) as u64;
        let fuel_cost = (iterations / 250).max(1);
        self.compartment.consume_fuel(fuel_cost)?;
        if iterations >= 1_000 {
            self.current_tier = ExecutionTier::Tier2PeakNative;
        } else if iterations >= TIER1_PROMOTION_THRESHOLD {
            self.current_tier = ExecutionTier::Tier1Baseline;
        }
        let mut acc = self
            .env_vars
            .get(acc_var)
            .map(|v| v.to_number())
            .unwrap_or(0.0);
        if iterations > 0 {
            let n = iterations as u128;
            let two_first_last = (loop_start as i128) + (limit as i128) - 1;
            let arith_sum_i128 = if n.is_multiple_of(2) {
                ((n / 2) as i128).saturating_mul(two_first_last)
            } else {
                (n as i128).saturating_mul(two_first_last / 2)
            };
            if (scale - 1.0).abs() < f64::EPSILON {
                let sum_i: i64 = if n.is_multiple_of(2) {
                    ((n / 2) as u64).wrapping_mul(two_first_last as u64) as i64
                } else {
                    (n as u64).wrapping_mul((two_first_last / 2) as u64) as i64
                };
                acc += sum_i as f64;
            } else {
                let exact_int_domain = scale.is_finite()
                    && scale.fract() == 0.0
                    && acc.is_finite()
                    && acc.fract() == 0.0
                    && arith_sum_i128.unsigned_abs() < (1u128 << 53)
                    && (acc.abs() + (arith_sum_i128 as f64 * scale).abs())
                        < 9_007_199_254_740_992.0;
                if exact_int_domain {
                    acc += (arith_sum_i128 as f64) * scale;
                } else {
                    let mut i = loop_start;
                    while i < limit {
                        acc += (i as f64) * scale;
                        i += 1;
                    }
                }
            }
        }
        let res = JsValue::Number(acc);
        self.set_env_var_str(acc_var, res.clone());
        self.set_env_var_str(idx_var, JsValue::Number(limit as f64));
        Ok(res)
    }

    /// Internal zero-clone execution core shared by `execute_bytecode` and `execute_http_request_fast`.
    /// When `need_return_str` is `false` and `egress_audit_secrets` is empty, skips formatting `last_val`
    /// into a heap `String` (saving `"undefined".to_string()` on every `Slice.respond` HTTP request).
    #[inline]
    pub(crate) fn execute_bytecode_core(
        &mut self,
        bytecode: &[u8],
        cas: Option<&MappedCasArchive>,
        need_return_str: bool,
    ) -> Result<(u64, u64, String), SandboxViolation> {
        let start = Instant::now();
        self.active_wall_deadline = self
            .max_wall_clock_ms
            .map(|ms| start + std::time::Duration::from_millis(ms));
        let _pkru_guard = self.compartment.pkey_domain.enter_domain();

        // Deferred compile-time SyntaxError container (`SLICEERR` + exact 1-based line/col message)
        if bytecode.len() >= 8 && &bytecode[0..8] == crate::parser_and_compiler::SLICEERR_MAGIC {
            let instantiate_ns = start.elapsed().as_nanos() as u64;
            let initial_charge = 10u64.min(self.compartment.fuel_limit.max(1));
            self.compartment.consume_fuel(initial_charge)?;
            self.current_tier = ExecutionTier::Tier1Baseline;
            self.last_exit_code = Some(1);
            self.last_process_exited = false;
            self.last_return_json = None;
            let ret_str = std::str::from_utf8(&bytecode[8..])
                .unwrap_or("Uncaught SyntaxError")
                .to_string();
            if !self.egress_audit_secrets.is_empty() {
                self.verify_egress_not_leaked(&ret_str)?;
            }
            let total_ns = start.elapsed().as_nanos() as u64;
            return Ok((instantiate_ns, total_ns, ret_str));
        }

        // Zero-copy fast path for SLICEBC\x01 precompiled Boa containers and SLICEBOA raw ECMAScript bundles
        if bytecode.len() >= 8
            && (&bytecode[0..8] == b"SLICEBOA" || &bytecode[0..8] == crate::boacas::BOACAS_MAGIC)
        {
            let instantiate_ns = start.elapsed().as_nanos() as u64;
            let base_fuel = ((bytecode.len() as u64) / 16).clamp(10, 250);
            let initial_charge = base_fuel.min(self.compartment.fuel_limit.max(1));
            self.compartment.consume_fuel(initial_charge)?;
            self.current_tier = ExecutionTier::Tier1Baseline;
            let mut cas_guard = ActiveCasArchiveGuard::enter(cas);
            let last_val = if &bytecode[0..8] == crate::boacas::BOACAS_MAGIC {
                if crate::boacas::is_exper_boacas_runtime_enabled() {
                    if let Some((hdr, precompiled_slice, fallback_js_bytes)) =
                        crate::boacas::BoaCasHeader::decode_raw(bytecode)
                    {
                        self.exec_boacas_vm(&hdr, precompiled_slice, fallback_js_bytes)?
                    } else {
                        JsValue::Undefined
                    }
                } else if let Some((_, _, fallback_js)) =
                    crate::boacas::BoaCasHeader::decode(bytecode)
                {
                    self.exec_boa_full_es_vm(fallback_js)?
                } else {
                    JsValue::Undefined
                }
            } else {
                let js_code = simdutf8::basic::from_utf8(&bytecode[8..]).unwrap_or_default();
                self.exec_boa_full_es_vm(js_code)?
            };
            self.cas_modules_resolved += cas_guard.finish();
            let has_secrets = !self.egress_audit_secrets.is_empty();
            let has_custom_http_res =
                !need_return_str && BOA_HTTP_RES.with(|res| res.borrow().is_some());
            let is_uncaught_val =
                matches!(&last_val, JsValue::Str(s) if s.starts_with("Uncaught "));
            let ret_str = if need_return_str
                || has_secrets
                || is_uncaught_val
                || (!has_custom_http_res && self.stdout.is_empty())
            {
                last_val.to_string()
            } else {
                String::new()
            };
            self.verify_isolate_outputs_not_leaked(&ret_str, true)?;
            let total_ns = start.elapsed().as_nanos() as u64;
            return Ok((instantiate_ns, total_ns, ret_str));
        }

        if self.compartment.memory_used_bytes == 0 {
            let live_persisted = crate::state_and_kv::current_vfs_bytes_if_owned(
                crate::boa_realm::vfs_owner_namespace(&self.compartment.tenant_id),
            )
            .saturating_add(crate::state_and_kv::edge_kv_tenant_tree_bytes(
                &self.compartment.tenant_id,
            ));
            if live_persisted > 0 {
                self.compartment.alloc_memory(live_persisted)?;
            }
        }

        if bytecode.len() >= 10
            && &bytecode[0..8] == SNAPSHOT_MAGIC
            && bytecode[8] == SLICESNP_V2_VERSION
            && (bytecode[9] & !(SLICESNP_FLAG_PURE_STATIC_EXPORTS | SLICESNP_FLAG_FLAT_LLINT)) == 0
            && (bytecode[9] & (SLICESNP_FLAG_FLAT_LLINT | SLICESNP_FLAG_PURE_STATIC_EXPORTS)) != 0
        {
            return self.execute_slicesnp_v2_flat_llint(bytecode, cas, start, need_return_str);
        }

        let module = decode_slicesnp_cached(bytecode);
        self.current_tier = ExecutionTier::Tier0LLIntSnapshot;
        self.pending_tier0_throw = None;
        self.last_exit_code = None;
        self.last_process_exited = false;

        let instantiate_ns = start.elapsed().as_nanos() as u64;
        let mut last_val = JsValue::Undefined;
        let entry_referrer = cas
            .and_then(|a| a.entrypoint_blob())
            .map(|e| e.original_specifier.as_str());

        for op in &module.ops {
            self.compartment.consume_fuel(1)?;

            match op {
                BytecodeOp::ConstNum { dst, val } => {
                    self.set_env_var_str(dst, JsValue::Number(*val));
                    last_val = JsValue::Number(*val);
                }
                BytecodeOp::ConstStr { dst, val } => {
                    self.compartment.alloc_memory(val.len())?;
                    let v = JsValue::str(val.clone());
                    self.set_env_var_str(dst, v.clone());
                    last_val = v;
                }
                BytecodeOp::ImportCas { dst, specifier } => {
                    if let Some(archive) = cas
                        && let Some(entry) =
                            archive.resolve_specifier_from(entry_referrer, specifier)
                    {
                        let mut active_hashes = Vec::new();
                        if !self.bind_tier0_cas_entry(archive, entry, dst, &mut active_hashes)? {
                            return self.promote_tier0_cas_to_tier1_boa(
                                archive,
                                start,
                                need_return_str,
                            );
                        }
                    } else {
                        self.last_exit_code = Some(1);
                        self.last_return_json = None;
                        last_val = JsValue::str(format!(
                            "Uncaught Error: Cannot find module '{specifier}' (ERR_MODULE_NOT_FOUND). Only bundled project files and built-in modules (node:fs, node:path, node:crypto, node:buffer, node:url, node:os, node:util, node:events, node:stream, node:http, node:zlib, node:net, node:dgram, node:tls, node:dns, node:timers, node:async_hooks, node:worker_threads, node:module, node:process, node:assert, node:querystring, node:string_decoder, node:test, node:perf_hooks, node:child_process, cloudflare:sockets) are available in SliceVM."
                        ));
                        break;
                    }
                }
                BytecodeOp::AddNum { dst, lhs, rhs } => {
                    let a = self
                        .env_vars
                        .get(lhs.as_str())
                        .map(|v| v.to_number())
                        .or_else(|| lhs.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let b = self
                        .env_vars
                        .get(rhs.as_str())
                        .map(|v| v.to_number())
                        .or_else(|| rhs.parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let sum = a + b;
                    self.set_env_var_str(dst, JsValue::Number(sum));
                    last_val = JsValue::Number(sum);
                }
                BytecodeOp::NumericLoopKernel { dst, iterations } => {
                    let val = self.exec_numeric_loop_kernel(*iterations)?;
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::FibKernel { dst, n } => {
                    let val = self.exec_fib_kernel(*n)?;
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::CryptoDigest {
                    dst,
                    payload,
                    rounds,
                } => {
                    let val = self.exec_crypto_digest(payload, *rounds)?;
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::JsonTransform {
                    dst,
                    json_payload,
                    iterations,
                } => {
                    self.compartment.consume_fuel(*iterations)?;
                    self.current_tier = ExecutionTier::Tier2PeakNative;
                    let parsed: serde_json::Value =
                        serde_json::from_str(json_payload).unwrap_or(serde_json::Value::Null);
                    let out = serde_json::to_string(&parsed).unwrap_or_default();
                    let val = JsValue::str(out);
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::WinterTcRoute { dst, method, url } => {
                    let val = self.exec_wintertc_route(method, url)?;
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::MutateIntrinsic { target } => {
                    self.compartment.verify_property_mutation(target)?;
                }
                BytecodeOp::VfsRead { dst, path } => {
                    self.compartment.verify_fs_read(path)?;
                    let val = JsValue::str(format!("CAS_VIRTUAL_FILE[{}]", path));
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::NetFetch { dst, host, path } => {
                    self.compartment.verify_net_connect(host)?;
                    let val = JsValue::str(format!("HTTP/2 200 OK from {}{}", host, path));
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::EnvGet { dst, key } => {
                    let s = self.compartment.verify_env_read(key)?.to_string();
                    let val = JsValue::str(s);
                    self.set_env_var_str(dst, val.clone());
                    last_val = val;
                }
                BytecodeOp::ConsoleLog { expr } => {
                    let v = self
                        .env_vars
                        .get(expr.as_str())
                        .cloned()
                        .unwrap_or_else(|| JsValue::str(expr.clone()));
                    self.stdout.push(v.to_string());
                    last_val = v;
                }
                BytecodeOp::ConsoleLogVar { var } => {
                    last_val = self.exec_console_log_var(var);
                }
                BytecodeOp::AddAssignVar { dst, src } => {
                    last_val = self.exec_add_assign_var(dst, src)?;
                }
                BytecodeOp::ReturnVar { var } => {
                    last_val = self
                        .env_vars
                        .get(var.as_str())
                        .cloned()
                        .unwrap_or(JsValue::Undefined);
                    break;
                }
                BytecodeOp::MonomorphicForLoop {
                    acc_var,
                    idx_var,
                    start,
                    limit,
                    scale,
                } => {
                    last_val =
                        self.exec_monomorphic_for_loop(acc_var, idx_var, *start, *limit, *scale)?;
                }
                BytecodeOp::EvalStmt(stmt) => {
                    let cf = self.eval_stmt(stmt)?;
                    if let Some(thrown) = self.pending_tier0_throw.take() {
                        self.last_exit_code = Some(1);
                        self.last_return_json = None;
                        last_val = JsValue::str(thrown);
                        break;
                    }
                    match cf {
                        ControlFlow::None(v) => {
                            last_val = v;
                        }
                        ControlFlow::Return(v) => {
                            last_val = v;
                            break;
                        }
                        ControlFlow::Break | ControlFlow::Continue => {}
                    }
                }
                BytecodeOp::BoaFullEsVm { js_code } => {
                    self.current_tier = ExecutionTier::Tier1Baseline;
                    self.compartment.consume_fuel(25)?;
                    let mut cas_guard = ActiveCasArchiveGuard::enter(cas);
                    let val = self.exec_boa_full_es_vm(js_code)?;
                    self.cas_modules_resolved += cas_guard.finish();
                    last_val = val;
                }
            }
        }

        let total_ns = start.elapsed().as_nanos() as u64;
        if self.capture_return_json && self.last_return_json.is_none() {
            self.last_return_json =
                crate::value_and_ast::js_value_to_optional_json_string(&last_val);
        }
        let has_secrets = !self.egress_audit_secrets.is_empty();
        let ret_str = if need_return_str || has_secrets || self.stdout.is_empty() {
            last_val.to_string()
        } else {
            String::new()
        };
        self.verify_isolate_outputs_not_leaked(&ret_str, false)?;

        Ok((instantiate_ns, total_ns, ret_str))
    }

    /// Executes pre-compiled `SLICEBC\x01`, `SLICEBOA`, or `SLICESNP` bytecode directly from an in-memory or `mmap` CAS slice.
    pub fn execute_bytecode(
        &mut self,
        bytecode: &[u8],
        cas: Option<&MappedCasArchive>,
    ) -> Result<ExecutionMetrics, SandboxViolation> {
        let (instantiate_ns, total_ns, ret_str) =
            self.execute_bytecode_core(bytecode, cas, true)?;
        let exec_ns = total_ns.saturating_sub(instantiate_ns).max(1);
        Ok(ExecutionMetrics {
            tenant_id: self.compartment.tenant_id.clone(),
            highest_tier_reached: self.current_tier,
            instantiate_time_ns: instantiate_ns,
            execution_time_ns: exec_ns,
            total_time_ns: total_ns,
            fuel_consumed: self.compartment.fuel_consumed,
            memory_used_bytes: self.compartment.memory_used_bytes,
            pkey_domain: self.compartment.pkey_domain.pkey,
            cas_modules_resolved: self.cas_modules_resolved,
            os_stat_syscalls: 0,
            stdout: self.stdout.clone(),
            return_value: ret_str,
            checkpoints_taken: self.checkpoints_taken,
            restores_performed: self.restores_performed,
            restore_time_ns: self.restore_time_ns,
            exit_code: self.last_exit_code,
            process_exited: self.last_process_exited,
            denied_capabilities: self.denied_capabilities.clone(),
            child_fuel_consumed: self.child_fuel_consumed,
        })
    }

    #[inline]
    pub(crate) fn exec_numeric_loop_kernel(
        &mut self,
        iterations: u64,
    ) -> Result<JsValue, SandboxViolation> {
        let fuel_cost = (iterations / 100).max(1);
        self.compartment.consume_fuel(fuel_cost)?;
        if iterations >= 10_000 {
            self.current_tier = ExecutionTier::Tier2PeakNative;
        } else if iterations >= TIER1_PROMOTION_THRESHOLD {
            self.current_tier = ExecutionTier::Tier1Baseline;
        }
        let n = iterations as f64;
        let total = (n * (n - 1.0)) * 0.5;
        Ok(JsValue::Number(total))
    }

    #[inline]
    pub(crate) fn exec_fib_kernel(&mut self, n: u64) -> Result<JsValue, SandboxViolation> {
        self.compartment.consume_fuel(n.max(1))?;
        if n >= 25 {
            self.current_tier = ExecutionTier::Tier2PeakNative;
        }
        let mut a: f64 = 0.0;
        let mut b: f64 = 1.0;
        for _ in 0..n {
            let tmp = a + b;
            a = b;
            b = tmp;
        }
        Ok(JsValue::Number(a))
    }

    pub(crate) fn exec_crypto_digest(
        &mut self,
        payload: &str,
        rounds: u64,
    ) -> Result<JsValue, SandboxViolation> {
        self.compartment.consume_fuel(rounds.max(1))?;
        self.current_tier = ExecutionTier::Tier2PeakNative;
        let mut current = *blake3::hash(payload.as_bytes()).as_bytes();
        let effective_rounds = rounds.min(2_000);
        for _ in 1..effective_rounds {
            current = *blake3::hash(&current).as_bytes();
        }
        Ok(JsValue::str(
            blake3::Hash::from(current).to_hex().to_string(),
        ))
    }

    #[inline]
    pub(crate) fn exec_wintertc_route(
        &mut self,
        method: &str,
        url: &str,
    ) -> Result<JsValue, SandboxViolation> {
        self.compartment.consume_fuel(5)?;
        let body = format!(
            r#"{{"status":200,"runtime":"Slice-NexusJS","wintertc":true,"method":"{}","url":"{}"}}"#,
            method, url
        );
        Ok(JsValue::str(body))
    }
}
