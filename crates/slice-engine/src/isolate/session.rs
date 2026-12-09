//! Stateful Multi-Turn Agent Session (`SliceSession`) with `< 5 us` Checkpoint/Rollback (`#308`).
//!
//! Preserves top-level ECMAScript bindings (`const`, `let`, `var`, `function`, `class`, including
//! bindings created across top-level `await` steps), in-memory `node:fs` VFS state, and
//! tenant-partitioned `Slice.kv` state across sequential [`SliceSession::eval_step`] turns while
//! keeping each session 100% isolated from other sessions (even when interleaved on the same thread).

use crate::bindings::fs::VfsState;
use crate::boa_realm::{
    ActiveSourceSliceGuard, BOA_VFS_OWNER_TENANT, BOA_VFS_STATE, BOA_VIOLATION, REALM_CTL_RESET_WU,
    REALM_CTL_SET_DET_MODE, REALM_CTL_SET_NEXT_TICK, REALM_CTL_SYNC_ENV, WarmBoaRealm,
    call_realm_ctl, create_warm_boa_realm, ensure_realm_shards,
};
use crate::extensions::{ExtensionRegistry, HostToolSet, is_valid_code_mode_identifier};
use crate::isolate::exec_boa::{
    BoaSessionUnwindGuard, ensure_realm_det_funcs, ensure_realm_http_bridge,
    ensure_realm_kv_sandbox, ensure_realm_semver_fast,
};
use crate::isolate::{IsolateInterruptHandle, SliceIsolate};
use crate::js_preludes::{detect_needed_shards, needs_lazy_global_getters};
use serde::{Deserialize, Serialize};
use slice_sandbox::{CapabilityToken, SandboxViolation};
use std::sync::Arc;
use std::time::Instant;

/// Configuration for creating a stateful multi-turn [`SliceSession`].
#[derive(Clone)]
pub struct SessionConfig {
    pub tenant_id: String,
    pub slot_id: u32,
    pub capabilities: CapabilityToken,
    /// Cumulative CPU instruction fuel budget across the entire session lifecycle.
    pub fuel_limit: u64,
    /// Optional per-step fuel ceiling so a single runaway turn can trap and roll back
    /// without exhausting the session's remaining cumulative fuel budget.
    pub step_fuel_limit: Option<u64>,
    /// Hard memory ceiling in bytes across the session (Boa heap + VFS + `Slice.kv`).
    pub memory_limit_bytes: usize,
    /// Default per-step wall-clock timeout in milliseconds (`None` = disabled).
    pub timeout_ms: Option<u64>,
    /// Optional deterministic PRNG / clock seed.
    pub deterministic_seed: Option<u64>,
    /// Sensitive strings guarded by Ring 4 Egress DLP on stdout, return values, and tool payloads.
    pub egress_audit_secrets: Vec<String>,
    /// When `true`, `eval_step` automatically snapshots VFS + `Slice.kv` before each turn and
    /// restores the snapshot in `< 5 us` if the turn fails or hits a `SandboxViolation`.
    pub auto_rollback_on_error: bool,
    /// Optional low-level [`ExtensionRegistry`] (`Slice.ext.*`).
    pub extensions: Option<ExtensionRegistry>,
    /// Optional ergonomic JSON [`HostToolSet`] (`#307`) bound directly as top-level guest functions.
    pub host_tools: Option<Arc<HostToolSet>>,
    /// Initial typed JSON `inputs` bound into the session's global scope.
    pub inputs: serde_json::Map<String, serde_json::Value>,
}

impl SessionConfig {
    /// Creates a safe deny-by-default session configuration (`pure_compute()`, 5M fuel, 32 MiB RAM).
    pub fn new(tenant_id: impl Into<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            slot_id: 0,
            capabilities: CapabilityToken::pure_compute(),
            fuel_limit: 5_000_000,
            step_fuel_limit: None,
            memory_limit_bytes: 32 * 1024 * 1024,
            timeout_ms: None,
            deterministic_seed: None,
            egress_audit_secrets: Vec::new(),
            auto_rollback_on_error: false,
            extensions: None,
            host_tools: None,
            inputs: serde_json::Map::new(),
        }
    }

    pub fn with_slot_id(mut self, slot_id: u32) -> Self {
        self.slot_id = slot_id;
        self
    }

    pub fn with_capabilities(mut self, capabilities: CapabilityToken) -> Self {
        self.capabilities = capabilities;
        self
    }

    pub fn with_fuel_limit(mut self, fuel_limit: u64) -> Self {
        self.fuel_limit = fuel_limit;
        self
    }

    pub fn with_step_fuel_limit(mut self, step_fuel_limit: u64) -> Self {
        self.step_fuel_limit = Some(step_fuel_limit);
        self
    }

    pub fn with_memory_limit_bytes(mut self, memory_limit_bytes: usize) -> Self {
        self.memory_limit_bytes = memory_limit_bytes;
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    pub fn with_deterministic_seed(mut self, seed: u64) -> Self {
        self.deterministic_seed = Some(seed);
        self
    }

    pub fn with_egress_audit_secret(mut self, secret: impl Into<String>) -> Self {
        let s = secret.into();
        if !s.is_empty() {
            self.egress_audit_secrets.push(s);
        }
        self
    }

    pub fn with_auto_rollback(mut self, enable: bool) -> Self {
        self.auto_rollback_on_error = enable;
        self
    }

    pub fn with_extensions(mut self, extensions: ExtensionRegistry) -> Self {
        self.extensions = Some(extensions);
        self
    }

    pub fn with_host_tools(mut self, tools: Arc<HostToolSet>) -> Self {
        self.host_tools = Some(tools);
        self
    }

    pub fn with_input(mut self, name: impl Into<String>, value: serde_json::Value) -> Self {
        let key = name.into();
        if is_valid_code_mode_identifier(&key) {
            self.inputs.insert(key, value);
        }
        self
    }

    pub fn with_inputs(mut self, inputs: serde_json::Map<String, serde_json::Value>) -> Self {
        self.inputs = inputs;
        self
    }
}

/// Optional per-turn overrides passed to [`SliceSession::eval_step_with_options`].
#[derive(Debug, Clone, Default)]
pub struct SessionStepOptions {
    pub step_fuel_limit: Option<u64>,
    pub timeout_ms: Option<u64>,
    pub auto_rollback: Option<bool>,
    pub inputs: Option<serde_json::Map<String, serde_json::Value>>,
}

/// Structured result returned by a single [`SliceSession::eval_step`] turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStepOutcome {
    pub ok: bool,
    pub step_index: u64,
    pub stdout: Vec<String>,
    pub return_value: String,
    pub return_json: Option<String>,
    pub error: Option<String>,
    pub violation: Option<String>,
    #[serde(default)]
    pub denied_capabilities: Vec<String>,
    pub fuel_used: u64,
    pub total_fuel_used: u64,
    pub memory_used_bytes: usize,
    pub exec_time_ns: u64,
    pub rolled_back: bool,
    pub restore_time_ns: u64,
    pub checkpoints_taken: u32,
    pub restores_performed: u32,
}

/// RAII guard that swaps a session's private [`VfsState`] into the thread-local `BOA_VFS_STATE`
/// for the duration of a step, checkpoint, or restore, and swaps it back on drop so multiple
/// [`SliceSession`] instances interleaved on the same thread never share or clobber VFS files.
struct SessionVfsSwapGuard<'a> {
    session_vfs: &'a mut VfsState,
    prev_vfs: VfsState,
    prev_owner: compact_str::CompactString,
}

impl<'a> SessionVfsSwapGuard<'a> {
    fn enter(session_vfs: &'a mut VfsState, tenant_id: &str) -> Self {
        let prev_vfs = BOA_VFS_STATE.with(|cell| {
            let mut dst = cell.borrow_mut();
            std::mem::replace(&mut *dst, std::mem::take(session_vfs))
        });
        let prev_owner = BOA_VFS_OWNER_TENANT.with(|cell| {
            let mut owner = cell.borrow_mut();
            std::mem::replace(&mut *owner, compact_str::CompactString::new(tenant_id))
        });
        Self {
            session_vfs,
            prev_vfs,
            prev_owner,
        }
    }
}

impl Drop for SessionVfsSwapGuard<'_> {
    fn drop(&mut self) {
        let updated_session_vfs = BOA_VFS_STATE.with(|cell| {
            let mut dst = cell.borrow_mut();
            std::mem::replace(&mut *dst, std::mem::take(&mut self.prev_vfs))
        });
        *self.session_vfs = updated_session_vfs;
        BOA_VFS_OWNER_TENANT.with(|cell| {
            *cell.borrow_mut() = std::mem::take(&mut self.prev_owner);
        });
    }
}

/// Stateful multi-turn agent session preserving top-level bindings, VFS files, and `Slice.kv`
/// state across sequential `eval_step(code)` calls with `< 5 us` checkpoint/rollback (`#308`).
pub struct SliceSession {
    isolate: SliceIsolate,
    realm: Option<WarmBoaRealm>,
    vfs_state: VfsState,
    cumulative_fuel_limit: u64,
    default_step_fuel_limit: Option<u64>,
    default_timeout_ms: Option<u64>,
    auto_rollback_on_error: bool,
    step_count: u64,
    last_restore_time_ns: u64,
    pending_inputs: serde_json::Map<String, serde_json::Value>,
    tools_bound_in_realm: bool,
}

impl SliceSession {
    /// Creates a new isolated multi-turn [`SliceSession`].
    pub fn new(config: SessionConfig) -> Self {
        let mut isolate = SliceIsolate::spawn(
            config.tenant_id,
            config.slot_id,
            config.capabilities,
            config.fuel_limit,
            config.memory_limit_bytes,
        );
        isolate.capture_return_json = true;
        if let Some(ext) = config.extensions {
            isolate.set_extensions(Some(ext));
        }
        if let Some(tools) = config.host_tools {
            isolate.set_host_tools(tools);
        }
        if let Some(seed) = config.deterministic_seed {
            isolate.set_deterministic_seed(Some(seed));
        }
        for secret in config.egress_audit_secrets {
            isolate.add_egress_audit_secret(secret);
        }
        isolate.set_wall_clock_limit_ms(config.timeout_ms);

        Self {
            isolate,
            realm: None,
            vfs_state: VfsState::default(),
            cumulative_fuel_limit: config.fuel_limit,
            default_step_fuel_limit: config.step_fuel_limit,
            default_timeout_ms: config.timeout_ms,
            auto_rollback_on_error: config.auto_rollback_on_error,
            step_count: 0,
            last_restore_time_ns: 0,
            pending_inputs: config.inputs,
            tools_bound_in_realm: false,
        }
    }

    /// Returns a read-only reference to the underlying [`SliceIsolate`].
    #[inline]
    pub fn isolate(&self) -> &SliceIsolate {
        &self.isolate
    }

    /// Returns a mutable reference to the underlying [`SliceIsolate`].
    #[inline]
    pub fn isolate_mut(&mut self) -> &mut SliceIsolate {
        &mut self.isolate
    }

    /// Returns a thread-safe [`IsolateInterruptHandle`] for cancelling active steps.
    #[inline]
    pub fn interrupt_handle(&mut self) -> IsolateInterruptHandle {
        self.isolate.interrupt_handle()
    }

    /// Number of `eval_step` turns executed in this session so far.
    #[inline]
    pub fn step_count(&self) -> u64 {
        self.step_count
    }

    /// Cumulative fuel consumed across all completed turns in this session.
    #[inline]
    pub fn total_fuel_used(&self) -> u64 {
        self.isolate.compartment.fuel_consumed
    }

    /// Remaining cumulative fuel budget in this session.
    #[inline]
    pub fn remaining_fuel(&self) -> u64 {
        self.cumulative_fuel_limit
            .saturating_sub(self.isolate.compartment.fuel_consumed)
    }

    /// Duration in nanoseconds of the most recent `restore()` or auto-rollback.
    #[inline]
    pub fn last_restore_time_ns(&self) -> u64 {
        self.last_restore_time_ns
    }

    /// Queues a named JSON input to be bound onto the session's `globalThis` before the next step.
    pub fn set_input(&mut self, name: impl Into<String>, value: serde_json::Value) {
        let key = name.into();
        if is_valid_code_mode_identifier(&key) {
            self.pending_inputs.insert(key, value);
        }
    }

    /// Captures an instant (`< 5 us`) snapshot of this session's VFS and `Slice.kv` state.
    pub fn checkpoint(&mut self) -> u64 {
        let _vfs_guard =
            SessionVfsSwapGuard::enter(&mut self.vfs_state, &self.isolate.compartment.tenant_id);
        self.isolate.checkpoint()
    }

    /// Restores this session's VFS and `Slice.kv` state to `checkpoint_id` in `< 5 us`.
    pub fn restore(&mut self, checkpoint_id: u64) -> bool {
        let _vfs_guard =
            SessionVfsSwapGuard::enter(&mut self.vfs_state, &self.isolate.compartment.tenant_id);
        let t0 = Instant::now();
        let ok = self.isolate.restore(checkpoint_id);
        let elapsed_ns = (t0.elapsed().as_nanos() as u64).max(1);
        if ok {
            self.last_restore_time_ns = elapsed_ns;
        }
        ok
    }

    /// Releases a single checkpoint owned by this session.
    pub fn release_checkpoint(&mut self, checkpoint_id: u64) -> bool {
        self.isolate.release_checkpoint(checkpoint_id)
    }

    /// Releases all checkpoints owned by this session.
    pub fn clear_checkpoints(&mut self) -> usize {
        self.isolate.clear_checkpoints()
    }

    /// Reads a value from this session's isolated `Slice.kv` partition.
    #[inline]
    pub fn kv_get(&self, key: &str) -> Option<String> {
        self.isolate.kv_get(key)
    }

    /// Writes a value into this session's isolated `Slice.kv` partition.
    #[inline]
    pub fn kv_set(&mut self, key: &str, val: &str, ttl_ms: u64) -> Result<(), SandboxViolation> {
        self.isolate.kv_set(key, val, ttl_ms)
    }

    /// Deletes a key from this session's isolated `Slice.kv` partition.
    #[inline]
    pub fn kv_del(&mut self, key: &str) -> bool {
        self.isolate.kv_del(key)
    }

    /// Atomically increments an integer counter in this session's `Slice.kv` partition.
    #[inline]
    pub fn kv_incr(&mut self, key: &str, delta: i64) -> Result<i64, SandboxViolation> {
        self.isolate.kv_incr(key, delta)
    }

    /// Executes a single TypeScript/JavaScript turn against this session's shared state.
    pub fn eval_step(&mut self, code: &str) -> SessionStepOutcome {
        self.eval_step_with_options(code, SessionStepOptions::default())
    }

    /// Executes a single TypeScript/JavaScript turn with explicit per-step overrides.
    pub fn eval_step_with_options(
        &mut self,
        code: &str,
        opts: SessionStepOptions,
    ) -> SessionStepOutcome {
        let start = Instant::now();
        self.step_count = self.step_count.saturating_add(1);
        let step_index = self.step_count;
        let auto_rollback = opts.auto_rollback.unwrap_or(self.auto_rollback_on_error);
        let step_fuel_cap = opts.step_fuel_limit.or(self.default_step_fuel_limit);
        let step_timeout = opts.timeout_ms.or(self.default_timeout_ms);

        let fuel_before = self.isolate.compartment.fuel_consumed;
        let remaining_cumulative = self.cumulative_fuel_limit.saturating_sub(fuel_before);
        if remaining_cumulative == 0 {
            let violation = SandboxViolation::CpuFuelExhausted {
                tenant_id: self.isolate.compartment.tenant_id.clone(),
                limit: self.cumulative_fuel_limit,
            };
            return SessionStepOutcome {
                ok: false,
                step_index,
                stdout: Vec::new(),
                return_value: "undefined".to_string(),
                return_json: None,
                error: Some(violation.to_string()),
                violation: Some(violation.to_string()),
                denied_capabilities: Vec::new(),
                fuel_used: 0,
                total_fuel_used: fuel_before,
                memory_used_bytes: self.isolate.compartment.memory_used_bytes,
                exec_time_ns: (start.elapsed().as_nanos() as u64).max(1),
                rolled_back: false,
                restore_time_ns: 0,
                checkpoints_taken: 0,
                restores_performed: 0,
            };
        }

        // Transpile TypeScript -> JS cleanly via Oxc (preserving top-level bindings).
        let js_source =
            match slice_cas::compile_ts_or_js_checked_with_ast_hook(code, true, false, |_| {}) {
                Ok(src) => src,
                Err(diag) => {
                    return SessionStepOutcome {
                        ok: false,
                        step_index,
                        stdout: Vec::new(),
                        return_value: "undefined".to_string(),
                        return_json: None,
                        error: Some(diag.to_uncaught_error_string()),
                        violation: None,
                        denied_capabilities: Vec::new(),
                        fuel_used: 0,
                        total_fuel_used: fuel_before,
                        memory_used_bytes: self.isolate.compartment.memory_used_bytes,
                        exec_time_ns: (start.elapsed().as_nanos() as u64).max(1),
                        rolled_back: false,
                        restore_time_ns: 0,
                        checkpoints_taken: 0,
                        restores_performed: 0,
                    };
                }
            };

        let esm_lowered: std::borrow::Cow<'_, str> =
            if slice_cas::needs_unbundled_esm_lowering(&js_source) {
                std::borrow::Cow::Owned(slice_cas::lower_unbundled_esm(&js_source))
            } else {
                js_source
            };
        let clean = slice_cas::compiler::blank_leading_shebang(&esm_lowered);
        let eval_script: std::borrow::Cow<'_, str> =
            if let Some(wrapped) = slice_cas::wrap_session_top_level_await_script(&clean) {
                std::borrow::Cow::Owned(wrapped)
            } else {
                clean
            };

        let auto_cp_id = if auto_rollback {
            Some(self.checkpoint())
        } else {
            None
        };

        // Merge any per-step inputs into pending_inputs before binding onto the realm.
        if let Some(step_inputs) = opts.inputs {
            for (k, v) in step_inputs {
                if is_valid_code_mode_identifier(&k) {
                    self.pending_inputs.insert(k, v);
                }
            }
        }

        // Configure per-step fuel ceiling & timeout temporarily on the underlying isolate.
        let effective_step_fuel = step_fuel_cap
            .map(|cap| cap.min(remaining_cumulative))
            .unwrap_or(remaining_cumulative);
        self.isolate.compartment.fuel_limit = fuel_before.saturating_add(effective_step_fuel);
        self.isolate.set_wall_clock_limit_ms(step_timeout);
        self.isolate.stdout.clear();
        self.isolate.last_return_json = None;
        self.isolate.last_exit_code = None;
        self.isolate.last_process_exited = false;
        self.isolate.denied_capabilities.clear();
        self.isolate.checkpoints_taken = 0;
        self.isolate.restores_performed = 0;
        self.isolate.restore_time_ns = 0;
        self.isolate.capture_return_json = true;

        // Swap this session's private VFS into thread-local BOA_VFS_STATE for the duration of the turn.
        let (exec_result, returned_realm) = {
            let _vfs_guard = SessionVfsSwapGuard::enter(
                &mut self.vfs_state,
                &self.isolate.compartment.tenant_id,
            );
            let _active_src_guard = ActiveSourceSliceGuard::new(&eval_script);
            let flags = self.isolate.setup_boa_compartment_thread_locals();
            let mut unwind_guard = BoaSessionUnwindGuard::new();

            let mut realm = self.realm.take().unwrap_or_else(|| {
                let mut r = create_warm_boa_realm();
                r.owner_tenant =
                    compact_str::CompactString::new(&self.isolate.compartment.tenant_id);
                r
            });
            if realm.has_pending_wu {
                call_realm_ctl(&mut realm, REALM_CTL_RESET_WU, false);
                realm.has_pending_wu = false;
            }

            let has_slice_dot = memchr::memmem::find(eval_script.as_bytes(), b"Slice.").is_some();
            let has_next_tick = eval_script.contains("nextTick");
            let has_http_kw = (has_slice_dot
                && (eval_script.contains("Slice.request")
                    || eval_script.contains("Slice.respond")))
                || eval_script.contains("__slice_http_");
            let has_semver_kw =
                eval_script.contains("__slice_semver_") || eval_script.contains("__slice_fast_");
            let has_kv_kw = has_slice_dot
                && (eval_script.contains("Slice.kv")
                    || eval_script.contains("Slice.checkpoint")
                    || eval_script.contains("Slice.restore")
                    || eval_script.contains("Slice.releaseCheckpoint")
                    || eval_script.contains("Slice.evalSandbox"));

            if flags.has_env_keys {
                call_realm_ctl(&mut realm, REALM_CTL_SYNC_ENV, true);
            }
            if self.isolate.deterministic_seed.is_some() {
                ensure_realm_det_funcs(&mut realm);
                call_realm_ctl(&mut realm, REALM_CTL_SET_DET_MODE, true);
            }
            if has_next_tick {
                call_realm_ctl(&mut realm, REALM_CTL_SET_NEXT_TICK, true);
            }
            if has_http_kw {
                ensure_realm_http_bridge(&mut realm);
            }
            if has_semver_kw {
                ensure_realm_semver_fast(&mut realm);
            }
            if has_kv_kw {
                ensure_realm_kv_sandbox(&mut realm);
            }

            ensure_realm_shards(
                &mut realm,
                detect_needed_shards(&eval_script, false),
                needs_lazy_global_getters(&eval_script),
            );

            // Bind host tools once per session realm, and bind any newly queued inputs.
            let mut bind_violation: Option<SandboxViolation> = None;
            if !self.tools_bound_in_realm && !self.isolate.host_tool_names.is_empty() {
                self.isolate.code_mode_inputs = None;
                if let Err(v) = self.isolate.bind_code_mode_globals(&mut realm) {
                    bind_violation = Some(v);
                } else {
                    self.tools_bound_in_realm = true;
                }
            }
            if bind_violation.is_none() && !self.pending_inputs.is_empty() {
                let queued = std::mem::take(&mut self.pending_inputs);
                let saved_tools = std::mem::take(&mut self.isolate.host_tool_names);
                self.isolate.code_mode_inputs = Some(queued);
                let bind_res = self.isolate.bind_code_mode_globals(&mut realm);
                self.isolate.code_mode_inputs = None;
                self.isolate.host_tool_names = saved_tools;
                if let Err(v) = bind_res {
                    bind_violation = Some(v);
                }
            }

            let eval_res = if let Some(v) = bind_violation {
                BOA_VIOLATION.with(|slot| *slot.borrow_mut() = Some(v));
                Ok(boa_engine::JsValue::undefined())
            } else {
                self.isolate.apply_boa_realm_runtime_limits(&mut realm);
                // Evaluate directly at top-level script scope (no `{ ... }` wrapper) so
                // `const`, `let`, `var`, `function`, and `class` bindings persist across steps.
                realm
                    .ctx
                    .eval(boa_engine::Source::from_bytes(eval_script.as_bytes()))
            };

            let check_ses = eval_script.contains("prototype")
                || eval_script.contains("__proto__")
                || eval_script.contains("Reflect")
                || eval_script.contains("defineProperty")
                || eval_script.contains("defineProperties")
                || eval_script.contains("setPrototypeOf")
                || eval_script.contains("getPrototypeOf")
                || eval_script.contains("constructor")
                || eval_script.contains("Object[");

            let (kept_realm, outcome) = self.isolate.finish_boa_compartment_execution_inner(
                realm,
                flags,
                false,
                has_next_tick,
                check_ses,
                eval_res,
                true,
            );
            unwind_guard.disarm();
            (outcome, kept_realm)
        };

        // Restore the session's cumulative fuel limit and retained realm.
        self.isolate.compartment.fuel_limit = self.cumulative_fuel_limit;
        self.isolate
            .set_wall_clock_limit_ms(self.default_timeout_ms);
        if returned_realm.is_some() {
            self.realm = returned_realm;
        } else {
            // Realm was quarantined due to SES intrinsic mutation; next step boots a clean realm.
            self.realm = None;
            self.tools_bound_in_realm = false;
        }

        let fuel_after = self.isolate.compartment.fuel_consumed;
        let fuel_used = fuel_after.saturating_sub(fuel_before);
        let denied_capabilities = self.isolate.denied_capabilities.clone();
        let checkpoints_taken = self.isolate.checkpoints_taken;
        let mut restores_performed = self.isolate.restores_performed;
        let mut restore_time_ns = self.isolate.restore_time_ns;

        let mut ok = false;
        let mut return_value = "undefined".to_string();
        let mut return_json = None;
        let mut error = None;
        let mut violation_str = None;

        match exec_result {
            Ok(val) => {
                let ret_str = val.to_string();
                if let Err(dlp_violation) = self
                    .isolate
                    .verify_isolate_outputs_not_leaked(&ret_str, false)
                {
                    let msg = self.isolate.format_violation(&dlp_violation);
                    error = Some(msg.clone());
                    violation_str = Some(msg);
                } else if self.isolate.last_exit_code == Some(1)
                    && !self.isolate.last_process_exited
                    && ret_str.starts_with("Uncaught ")
                {
                    error = Some(ret_str);
                } else {
                    ok = true;
                    return_value = ret_str;
                    return_json = self.isolate.last_return_json.clone();
                }
            }
            Err(v) => {
                let msg = self.isolate.format_violation(&v);
                error = Some(msg.clone());
                violation_str = Some(msg);
            }
        }

        let mut rolled_back = false;
        if let Some(cp_id) = auto_cp_id {
            if !ok && self.restore(cp_id) {
                rolled_back = true;
                restores_performed = restores_performed.saturating_add(1);
                restore_time_ns = restore_time_ns.saturating_add(self.last_restore_time_ns);
            }
            let _ = self.release_checkpoint(cp_id);
        }

        SessionStepOutcome {
            ok,
            step_index,
            stdout: self.isolate.safe_stdout(),
            return_value,
            return_json,
            error,
            violation: violation_str,
            denied_capabilities,
            fuel_used,
            total_fuel_used: fuel_after,
            memory_used_bytes: self.isolate.compartment.memory_used_bytes,
            exec_time_ns: (start.elapsed().as_nanos() as u64).max(1),
            rolled_back,
            restore_time_ns,
            checkpoints_taken,
            restores_performed,
        }
    }
}

impl Drop for SliceSession {
    fn drop(&mut self) {
        let _ = self.isolate.clear_checkpoints();
    }
}
