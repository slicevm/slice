//! Deterministic Replay (`__slice_det_random`, `__slice_det_now`), `os` (`platform`, `arch`, `tmpdir`),
//! and `AsyncLocalStorage` Host Bindings.

use crate::boa_realm::{
    BOA_ALS_ACTIVE, BOA_ALS_SNAP, BOA_DET_STATE, DIRTY_ALS, mark_subsystem_dirty,
};
use crate::intrinsics::splitmix64_next_f64;

pub(crate) fn register_deterministic_host_functions(ctx: &mut boa_engine::Context) {
    use boa_engine::{JsValue as BoaVal, NativeFunction, js_string};
    if ctx
        .global_object()
        .has_own_property(js_string!("__slice_det_random"), ctx)
        .unwrap_or(false)
    {
        return;
    }

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_det_random"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let val = BOA_DET_STATE.with(|s| {
                if let Some((mut prng, clk)) = s.get() {
                    let r = splitmix64_next_f64(&mut prng);
                    s.set(Some((prng, clk)));
                    r
                } else {
                    -1.0
                }
            });
            Ok(BoaVal::from(val))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_det_now"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let val = BOA_DET_STATE.with(|s| {
                if let Some((prng, clk)) = s.get() {
                    let next_clk = clk.wrapping_add(1);
                    s.set(Some((prng, next_clk)));
                    next_clk as f64
                } else {
                    -1.0
                }
            });
            Ok(BoaVal::from(val))
        }),
    );
}

pub(crate) fn register_core_os_host_functions(ctx: &mut boa_engine::Context) {
    use boa_engine::{JsValue as BoaVal, NativeFunction, js_string};
    if ctx
        .global_object()
        .has_own_property(js_string!("__slice_os_platform"), ctx)
        .unwrap_or(false)
    {
        return;
    }

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_os_platform"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let is_det = BOA_DET_STATE.with(|s| s.get().is_some());
            let plat = if is_det {
                "linux"
            } else {
                match std::env::consts::OS {
                    "windows" => "win32",
                    "macos" => "darwin",
                    other => other,
                }
            };
            Ok(BoaVal::from(js_string!(plat)))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_os_arch"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let is_det = BOA_DET_STATE.with(|s| s.get().is_some());
            let arch = if is_det {
                "x64"
            } else {
                match std::env::consts::ARCH {
                    "x86_64" => "x64",
                    "aarch64" => "arm64",
                    other => other,
                }
            };
            Ok(BoaVal::from(js_string!(arch)))
        }),
    );
}

pub(crate) fn register_os_host_functions(ctx: &mut boa_engine::Context) {
    use boa_engine::{JsValue as BoaVal, NativeFunction, js_string};
    register_core_os_host_functions(ctx);
    if ctx
        .global_object()
        .has_own_property(js_string!("__slice_os_tmpdir"), ctx)
        .unwrap_or(false)
    {
        return;
    }
    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_os_tmpdir"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            let tmp = std::env::temp_dir().to_string_lossy().replace('\\', "/");
            Ok(BoaVal::from(js_string!(tmp)))
        }),
    );
}

pub(crate) fn register_async_hooks_host_functions(ctx: &mut boa_engine::Context) {
    use boa_engine::{JsValue as BoaVal, NativeFunction, js_string};
    if ctx
        .global_object()
        .has_own_property(js_string!("__slice_als_get"), ctx)
        .unwrap_or(false)
    {
        return;
    }

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_als_get"),
        0,
        NativeFunction::from_fn_ptr(|_this, _args, _context| {
            Ok(BOA_ALS_SNAP.with(|s| s.borrow().clone()))
        }),
    );

    crate::bindings::helpers::register_immutable_host_fn(
        ctx,
        js_string!("__slice_als_set"),
        1,
        NativeFunction::from_fn_ptr(|_this, args, _context| {
            let next = args.first().cloned().unwrap_or_else(BoaVal::undefined);
            mark_subsystem_dirty(DIRTY_ALS);
            BOA_ALS_ACTIVE.with(|a| a.set(true));
            let prev = BOA_ALS_SNAP.with(|s| s.replace(next));
            Ok(prev)
        }),
    );
}
