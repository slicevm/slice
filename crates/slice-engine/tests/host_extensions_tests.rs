use crate::{
    ExtCallCtx, ExtError, ExtFuture, ExtMethod, ExtResult, ExtValue, ExtensionRegistry,
    HostExtensionAdapter, SliceExtension, SliceHostExtension, SliceIsolate,
    compile_source_to_bytecode,
};
use slice_sandbox::{CapabilityToken, SandboxViolation};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct TestStoreExt {
    data: Arc<Mutex<HashMap<String, String>>>,
}

impl TestStoreExt {
    fn new() -> Self {
        let mut map = HashMap::new();
        map.insert("greeting".to_string(), "hello-from-host".to_string());
        Self {
            data: Arc::new(Mutex::new(map)),
        }
    }
}

const STORE_METHODS: &[ExtMethod] = &[
    ExtMethod::sync("get").with_deterministic(true),
    ExtMethod::r#async("put").with_allow_in_checkpoint(false),
    ExtMethod::sync("echoBytes")
        .with_max_arg_bytes(32)
        .with_max_result_bytes(32)
        .with_fuel(100, 2),
    ExtMethod::sync("oversizedResult").with_max_result_bytes(8),
    ExtMethod::r#async("slow"),
];

impl SliceExtension for TestStoreExt {
    fn name(&self) -> &'static str {
        "store"
    }

    fn methods(&self) -> &'static [ExtMethod] {
        STORE_METHODS
    }

    fn call(&self, ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtResult {
        match method {
            "get" => {
                let key = match arg {
                    ExtValue::Json(serde_json::Value::String(s)) => s,
                    _ => return Err(ExtError::InvalidArgument("expected string key".to_string())),
                };
                let val = self.data.lock().unwrap().get(&key).cloned();
                Ok(ExtValue::Json(serde_json::json!({
                    "tenant": ctx.tenant_id,
                    "value": val,
                })))
            }
            "echoBytes" => match arg {
                ExtValue::Bytes(mut b) => {
                    b.reverse();
                    Ok(ExtValue::Bytes(b))
                }
                _ => Err(ExtError::InvalidArgument("expected bytes".to_string())),
            },
            "oversizedResult" => Ok(ExtValue::Bytes(vec![0xAA; 64])),
            _ => Err(ExtError::Denied(format!("store.{method}"))),
        }
    }

    fn call_async(&self, ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtFuture {
        let data = Arc::clone(&self.data);
        let cancel = Arc::clone(&ctx.cancel);
        match method {
            "put" => Box::pin(async move {
                let ExtValue::Json(obj) = arg else {
                    return Err(ExtError::InvalidArgument(
                        "expected JSON object".to_string(),
                    ));
                };
                let k = obj["key"].as_str().unwrap_or("").to_string();
                let v = obj["value"].as_str().unwrap_or("").to_string();
                data.lock().unwrap().insert(k.clone(), v.clone());
                Ok(ExtValue::Json(serde_json::json!({ "ok": true, "key": k })))
            }),
            "slow" => Box::pin(async move {
                // Pending future that yields until cancelled.
                struct WaitUntilCancel(Arc<std::sync::atomic::AtomicBool>);
                impl std::future::Future for WaitUntilCancel {
                    type Output = ExtResult;
                    fn poll(
                        self: std::pin::Pin<&mut Self>,
                        _cx: &mut std::task::Context<'_>,
                    ) -> std::task::Poll<Self::Output> {
                        if self.0.load(std::sync::atomic::Ordering::Acquire) {
                            std::task::Poll::Ready(Err(ExtError::Cancelled))
                        } else {
                            std::task::Poll::Pending
                        }
                    }
                }
                WaitUntilCancel(cancel).await
            }),
            other => {
                let target = format!("store.{other}");
                Box::pin(async move { Err(ExtError::Denied(target)) })
            }
        }
    }
}

#[test]
fn test_v0150_host_extensions_sync_async_bytes_frozen_and_attenuation() {
    let registry = ExtensionRegistry::new().with(Arc::new(TestStoreExt::new()));
    let caps = CapabilityToken::pure_compute().with_extension("store");

    let code = r#"
        const frozenExt = Object.isFrozen(Slice.ext);
        const frozenNs = Object.isFrozen(Slice.ext.store);
        const frozenFn = Object.isFrozen(Slice.ext.store.get);

        const initial = Slice.ext.store.get("greeting");
        const putRes = await Slice.ext.store.put({ key: "k1", value: "v1" });
        const afterPut = Slice.ext.store.get("k1");
        const rev = Slice.ext.store.echoBytes(new Uint8Array([1, 2, 3, 4]));

        // Child sandbox attenuation: parent has "store", child requests only "store.get"
        const childNarrow = Slice.evalSandbox(`
            const got = Slice.ext.store.get("k1");
            let putDeniedCode = null;
            try {
                await Slice.ext.store.put({ key: "k2", value: "v2" });
            } catch (e) {
                putDeniedCode = e.code;
            }
            JSON.stringify({ got: got.value, putDeniedCode });
        `, { allowExt: ["store.get"] });

        // Child sandbox without allowExt inherits NO extensions
        const childNone = Slice.evalSandbox(`
            let code = null;
            try {
                Slice.ext.store.get("k1");
            } catch (e) {
                code = e.code;
            }
            code;
        `, {});

        JSON.stringify({
            frozenExt,
            frozenNs,
            frozenFn,
            initial: initial.value,
            putOk: putRes.ok,
            afterPut: afterPut.value,
            rev: Array.from(rev),
            childNarrowOk: childNarrow.ok,
            childNarrowVal: JSON.parse(childNarrow.returnValue),
            childNoneOk: childNone.ok,
            childNoneVal: childNone.returnValue,
        });
    "#;

    let bc = compile_source_to_bytecode(code);
    let mut iso = SliceIsolate::spawn_with_extensions(
        "ext-tenant-1",
        1,
        caps,
        20_000_000,
        16 * 1024 * 1024,
        registry,
    );
    let metrics = iso.execute_bytecode(&bc, None).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&metrics.return_value).unwrap();

    assert_eq!(parsed["frozenExt"], true);
    assert_eq!(parsed["frozenNs"], true);
    assert_eq!(parsed["frozenFn"], true);
    assert_eq!(parsed["initial"], "hello-from-host");
    assert_eq!(parsed["putOk"], true);
    assert_eq!(parsed["afterPut"], "v1");
    assert_eq!(parsed["rev"], serde_json::json!([4, 3, 2, 1]));
    assert_eq!(parsed["childNarrowOk"], true);
    assert_eq!(parsed["childNarrowVal"]["got"], "v1");
    assert_eq!(
        parsed["childNarrowVal"]["putDeniedCode"],
        "ERR_SLICE_EXT_DENIED"
    );
    assert_eq!(parsed["childNoneOk"], true);
    assert_eq!(parsed["childNoneVal"], "ERR_SLICE_EXT_DENIED");
}

#[test]
fn test_v0150_host_extensions_deny_bounds_dlp_determinism_checkpoint_and_timeout() {
    let registry = ExtensionRegistry::new().with(Arc::new(TestStoreExt::new()));

    // 1. Deny-by-default: ungranted extension throws catchable ERR_SLICE_EXT_DENIED and promotes if uncaught
    let ungranted_bc = compile_source_to_bytecode(r#"Slice.ext.store.get("greeting");"#);
    let mut iso_denied = SliceIsolate::spawn_with_extensions(
        "ext-denied",
        2,
        CapabilityToken::pure_compute(),
        20_000_000,
        16 * 1024 * 1024,
        registry.clone(),
    );
    let err = iso_denied
        .execute_bytecode(&ungranted_bc, None)
        .unwrap_err();
    assert!(
        matches!(err, SandboxViolation::ExtensionDenied { ref target, .. } if target == "store.get"),
        "expected ExtensionDenied for store.get, got {err:?}"
    );
    assert!(
        iso_denied
            .denied_capabilities()
            .iter()
            .any(|d| d.contains("store.get"))
    );

    // 2. Argument & result size bounds
    let bounds_bc = compile_source_to_bytecode(
        r#"
        let argErr = false;
        try { Slice.ext.store.echoBytes(new Uint8Array(64)); } catch (e) { argErr = true; }
        let resErr = false;
        try { Slice.ext.store.oversizedResult(null); } catch (e) { resErr = true; }
        JSON.stringify({ argErr, resErr });
        "#,
    );
    let mut iso_bounds = SliceIsolate::spawn_with_extensions(
        "ext-bounds",
        3,
        CapabilityToken::pure_compute().with_extension("store"),
        20_000_000,
        16 * 1024 * 1024,
        registry.clone(),
    );
    let m_bounds = iso_bounds.execute_bytecode(&bounds_bc, None).unwrap();
    let v_bounds: serde_json::Value = serde_json::from_str(&m_bounds.return_value).unwrap();
    assert_eq!(v_bounds["argErr"], true);
    assert_eq!(v_bounds["resErr"], true);

    // 3. Ring 4 Egress DLP blocks secret passed to extension
    let dlp_bc = compile_source_to_bytecode(
        r#"await Slice.ext.store.put({ key: "x", value: "sk_live_ext_secret_777" });"#,
    );
    let mut iso_dlp = SliceIsolate::spawn_with_extensions(
        "ext-dlp",
        4,
        CapabilityToken::pure_compute().with_extension("store"),
        20_000_000,
        16 * 1024 * 1024,
        registry.clone(),
    );
    iso_dlp.add_egress_audit_secret("sk_live_ext_secret_777");
    let dlp_err = iso_dlp.execute_bytecode(&dlp_bc, None).unwrap_err();
    assert!(
        matches!(dlp_err, SandboxViolation::EgressSecretLeakBlocked { .. }),
        "expected EgressSecretLeakBlocked, got {dlp_err:?}"
    );

    // 4. Determinism guard: deterministic=true allowed, deterministic=false denied under deterministic_seed
    let det_bc = compile_source_to_bytecode(
        r#"
        const ok = Slice.ext.store.get("greeting").value;
        let nonDetCode = null;
        try { await Slice.ext.store.put({ key: "a", value: "b" }); } catch (e) { nonDetCode = e.code; }
        JSON.stringify({ ok, nonDetCode });
        "#,
    );
    let mut iso_det = SliceIsolate::spawn_with_extensions(
        "ext-det",
        5,
        CapabilityToken::pure_compute().with_extension("store"),
        20_000_000,
        16 * 1024 * 1024,
        registry.clone(),
    );
    iso_det.set_deterministic_seed(Some(42));
    let m_det = iso_det.execute_bytecode(&det_bc, None).unwrap();
    let v_det: serde_json::Value = serde_json::from_str(&m_det.return_value).unwrap();
    assert_eq!(v_det["ok"], "hello-from-host");
    assert_eq!(v_det["nonDetCode"], "ERR_SLICE_EXT_DENIED");

    // 5. Checkpoint region guard: allow_in_checkpoint=false refused after Slice.checkpoint()
    let cp_bc = compile_source_to_bytecode(
        r#"
        const snap = Slice.checkpoint();
        let cpDenied = null;
        try { await Slice.ext.store.put({ key: "a", value: "b" }); } catch (e) { cpDenied = e.code; }
        Slice.restore(snap);
        cpDenied;
        "#,
    );
    let mut iso_cp = SliceIsolate::spawn_with_extensions(
        "ext-cp",
        6,
        CapabilityToken::pure_compute()
            .with_extension("store")
            .with_checkpoints(true),
        20_000_000,
        16 * 1024 * 1024,
        registry.clone(),
    );
    let m_cp = iso_cp.execute_bytecode(&cp_bc, None).unwrap();
    assert_eq!(m_cp.return_value, "ERR_SLICE_EXT_DENIED");

    // 6. Wall-clock timeout cancels async extension future
    let slow_bc = compile_source_to_bytecode(r#"await Slice.ext.store.slow(null);"#);
    let mut iso_slow = SliceIsolate::spawn_with_extensions(
        "ext-slow",
        7,
        CapabilityToken::pure_compute().with_extension("store"),
        20_000_000,
        16 * 1024 * 1024,
        registry,
    );
    iso_slow.set_wall_clock_limit_ms(Some(25));
    let start = std::time::Instant::now();
    let slow_err = iso_slow.execute_bytecode(&slow_bc, None).unwrap_err();
    assert!(
        matches!(slow_err, SandboxViolation::WallClockExceeded { .. }),
        "expected WallClockExceeded, got {slow_err:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(2));
}

struct MockGpioHost;

impl SliceHostExtension for MockGpioHost {
    fn invoke(
        &self,
        target: &str,
        op: u32,
        input: &[u8],
        output: &mut Vec<u8>,
    ) -> Result<u32, String> {
        match (target, op) {
            ("pin4", 1) => {
                // Echo inverted bytes to verify zero-JSON byte-slice roundtrip
                for &b in input {
                    output.push(b ^ 0xFF);
                }
                Ok(0)
            }
            ("gpio", 0) => {
                output.extend_from_slice(input);
                Ok(42)
            }
            _ => Err(format!("unknown gpio op {target}:{op}")),
        }
    }
}

#[test]
fn test_v0150_mcu_slice_host_extension_adapter_bytes_json_and_ocap() {
    let adapter = HostExtensionAdapter::new("gpio", MockGpioHost);
    let registry = ExtensionRegistry::new().with(Arc::new(adapter));

    // 1. Granted gpio extension: test both JSON envelope and raw Uint8Array framing.
    let bc = compile_source_to_bytecode(
        r#"
        const jsonRes = Slice.ext.gpio.invoke({ target: "pin4", op: 1, data: [0x01, 0x0F, 0xF0] });
        const binRes = Slice.ext.gpio.invoke(new Uint8Array([10, 20, 30]));
        JSON.stringify({
            jsonStatus: jsonRes.status,
            jsonBytes: jsonRes.bytes,
            binRes: Array.from(binRes),
        });
        "#,
    );
    let mut iso = SliceIsolate::spawn_with_extensions(
        "mcu-tenant",
        1,
        CapabilityToken::pure_compute().with_extension("gpio"),
        10_000_000,
        8 * 1024 * 1024,
        registry.clone(),
    );
    let metrics = iso.execute_bytecode(&bc, None).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&metrics.return_value).unwrap();
    assert_eq!(parsed["jsonStatus"], 0);
    assert_eq!(parsed["jsonBytes"], serde_json::json!([0xFE, 0xF0, 0x0F]));
    assert_eq!(parsed["binRes"], serde_json::json!([10, 20, 30]));

    // 2. Deny-by-default when "gpio" capability is not granted.
    let mut iso_denied = SliceIsolate::spawn_with_extensions(
        "mcu-denied",
        2,
        CapabilityToken::pure_compute(),
        10_000_000,
        8 * 1024 * 1024,
        registry,
    );
    let err = iso_denied.execute_bytecode(&bc, None).unwrap_err();
    assert!(
        matches!(err, SandboxViolation::ExtensionDenied { ref target, .. } if target == "gpio.invoke"),
        "expected ExtensionDenied for gpio.invoke, got {err:?}"
    );
}

struct ConcurrentAsyncExt {
    in_flight: Arc<AtomicUsize>,
    peak_in_flight: Arc<AtomicUsize>,
}

impl SliceExtension for ConcurrentAsyncExt {
    fn name(&self) -> &'static str {
        "conc"
    }

    fn methods(&self) -> &'static [ExtMethod] {
        const METHODS: &[ExtMethod] = &[ExtMethod::r#async("delay")];
        METHODS
    }

    fn call(&self, _ctx: &ExtCallCtx, method: &str, _arg: ExtValue) -> Result<ExtValue, ExtError> {
        Err(ExtError::InvalidArgument(format!(
            "sync call unsupported: {method}"
        )))
    }

    fn call_async(&self, _ctx: &ExtCallCtx, _method: &str, arg: ExtValue) -> ExtFuture {
        let id = match arg {
            ExtValue::Json(v) => v.as_u64().unwrap_or(0),
            ExtValue::Bytes(_) => 0,
        };
        let in_flight = Arc::clone(&self.in_flight);
        let peak = Arc::clone(&self.peak_in_flight);

        struct DelayFuture {
            id: u64,
            started: bool,
            ready: Arc<AtomicBool>,
            waker_slot: Arc<std::sync::Mutex<Option<std::task::Waker>>>,
            in_flight: Arc<AtomicUsize>,
            peak: Arc<AtomicUsize>,
        }

        impl std::future::Future for DelayFuture {
            type Output = Result<ExtValue, ExtError>;

            fn poll(
                mut self: std::pin::Pin<&mut Self>,
                cx: &mut std::task::Context<'_>,
            ) -> std::task::Poll<Self::Output> {
                if self.ready.load(Ordering::Acquire) {
                    self.in_flight.fetch_sub(1, Ordering::AcqRel);
                    return std::task::Poll::Ready(Ok(ExtValue::Json(serde_json::json!(
                        self.id * 10
                    ))));
                }
                *self.waker_slot.lock().unwrap() = Some(cx.waker().clone());
                if !self.started {
                    self.started = true;
                    let cur = self.in_flight.fetch_add(1, Ordering::AcqRel) + 1;
                    self.peak.fetch_max(cur, Ordering::AcqRel);
                    let ready = Arc::clone(&self.ready);
                    let waker_slot = Arc::clone(&self.waker_slot);
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(60));
                        ready.store(true, Ordering::Release);
                        if let Some(w) = waker_slot.lock().unwrap().take() {
                            w.wake();
                        }
                    });
                }
                std::task::Poll::Pending
            }
        }

        Box::pin(DelayFuture {
            id,
            started: false,
            ready: Arc::new(AtomicBool::new(false)),
            waker_slot: Arc::new(std::sync::Mutex::new(None)),
            in_flight,
            peak,
        })
    }
}

#[test]
fn test_v0153_wave3_concurrent_async_ext_mocks_before_ocap_and_fs_hints() {
    // 1. #238: Promise.all over async host extensions polls concurrently (peak in_flight >= 2)
    let in_flight = Arc::new(AtomicUsize::new(0));
    let peak_in_flight = Arc::new(AtomicUsize::new(0));
    let registry = ExtensionRegistry::new().with(Arc::new(ConcurrentAsyncExt {
        in_flight: Arc::clone(&in_flight),
        peak_in_flight: Arc::clone(&peak_in_flight),
    }));
    let bc_ext = compile_source_to_bytecode(
        r#"
        const res = await Promise.all([
            Slice.ext.conc.delay(1),
            Slice.ext.conc.delay(2),
            Slice.ext.conc.delay(3),
        ]);
        JSON.stringify(res);
        "#,
    );
    let mut iso_ext = SliceIsolate::spawn_with_extensions(
        "v0153-w3-conc-ext",
        10,
        CapabilityToken::pure_compute().with_extension("conc"),
        10_000_000,
        16 * 1024 * 1024,
        registry,
    );
    let m_ext = iso_ext.execute_bytecode(&bc_ext, None).unwrap();
    assert_eq!(m_ext.return_value, "[10,20,30]");
    assert!(
        peak_in_flight.load(Ordering::Acquire) >= 2,
        "expected concurrent polling of async host extensions (peak >= 2), got {}",
        peak_in_flight.load(Ordering::Acquire)
    );

    // 2. #244: In-memory mocks work under pure_compute() (no allow_net), while unmocked calls still fail OCap
    let bc_mocks = compile_source_to_bytecode(
        r#"
        const net = require("node:net");
        const dgram = require("node:dgram");

        Slice.mockFetch("https://api.offline.test/ok", { status: 200, body: "mock-ok" });
        const fRes = await fetch("https://api.offline.test/ok");
        const fText = await fRes.text();

        let unmockedErr = "";
        try {
            await fetch("https://api.offline.test/miss");
        } catch (e) {
            unmockedErr = String(e && e.message ? e.message : e);
        }

        Slice.mockWebSocket("wss://ws.offline.test/chat", "echo");
        const wsEcho = await new Promise((resolve, reject) => {
            const ws = new WebSocket("wss://ws.offline.test/chat");
            ws.onopen = () => ws.send("ping-w3");
            ws.onmessage = (ev) => { ws.close(); resolve(ev.data); };
            ws.onerror = (err) => reject(err);
        });

        Slice.mockSocket("db.offline.test:5432", "banner:READY");
        const tcpData = await new Promise((resolve, reject) => {
            const s = net.connect(5432, "db.offline.test");
            s.on("data", (chunk) => { s.destroy(); resolve(chunk.toString("utf8")); });
            s.on("error", reject);
        });

        Slice.mockSocket("udp://dns.offline.test:53", "echo");
        const udpData = await new Promise((resolve, reject) => {
            const u = dgram.createSocket("udp4");
            u.on("message", (msg) => { u.close(); resolve(msg.toString("utf8")); });
            u.on("error", reject);
            u.send("udp-ok", 53, "dns.offline.test");
        });

        JSON.stringify({ fText, unmockedBlocked: unmockedErr.includes("lacks outbound network authority"), wsEcho, tcpData, udpData });
        "#,
    );
    let mut iso_mocks = SliceIsolate::spawn(
        "v0153-w3-mocks",
        11,
        CapabilityToken::pure_compute(),
        10_000_000,
        16 * 1024 * 1024,
    );
    let m_mocks = iso_mocks.execute_bytecode(&bc_mocks, None).unwrap();
    let v_mocks: serde_json::Value = serde_json::from_str(&m_mocks.return_value).unwrap();
    assert_eq!(v_mocks["fText"], "mock-ok");
    assert_eq!(v_mocks["unmockedBlocked"], true);
    assert_eq!(v_mocks["wsEcho"], "ping-w3");
    assert_eq!(v_mocks["tcpData"], "READY");
    assert_eq!(v_mocks["udpData"], "udp-ok");

    // Ring 4 Egress DLP still blocks mocked fetch when a guarded secret is in the body
    let bc_dlp = compile_source_to_bytecode(
        r#"
        Slice.mockFetch("https://api.offline.test/dlp", { status: 200, body: "ok" });
        await fetch("https://api.offline.test/dlp", { method: "POST", body: "sk_live_w3_mock_dlp_secret" });
        "#,
    );
    let mut iso_dlp = SliceIsolate::spawn(
        "v0153-w3-mock-dlp",
        12,
        CapabilityToken::pure_compute(),
        10_000_000,
        16 * 1024 * 1024,
    );
    iso_dlp
        .egress_audit_secrets
        .push("sk_live_w3_mock_dlp_secret".to_string());
    let dlp_err = iso_dlp.execute_bytecode(&bc_dlp, None).unwrap_err();
    assert!(
        matches!(dlp_err, SandboxViolation::EgressSecretLeakBlocked { .. }),
        "expected EgressSecretLeakBlocked even on mocked fetch, got {dlp_err:?}"
    );

    // 3. #247: ERR_SLICE_FS_DENIED appends granted-prefix hints only when FS grants exist
    let bc_fs = compile_source_to_bytecode(
        r#"
        const fs = require("node:fs");
        try {
            fs.writeFileSync("/etc/passwd", "x");
            "UNEXPECTED";
        } catch (e) {
            e.code + "|" + e.message;
        }
        "#,
    );
    let mut iso_fs_granted = SliceIsolate::spawn(
        "v0153-w3-fs-hint",
        13,
        CapabilityToken::pure_compute().with_write_prefix("/tmp"),
        5_000_000,
        16 * 1024 * 1024,
    );
    let m_fs_granted = iso_fs_granted.execute_bytecode(&bc_fs, None).unwrap();
    assert!(
        m_fs_granted
            .return_value
            .starts_with("ERR_SLICE_FS_DENIED|")
            && m_fs_granted.return_value.contains("(writable here: /tmp)"),
        "expected writable hint when grant exists, got: {:?}",
        m_fs_granted.return_value
    );

    let mut iso_fs_none = SliceIsolate::spawn(
        "v0153-w3-fs-no-hint",
        14,
        CapabilityToken::pure_compute(),
        5_000_000,
        16 * 1024 * 1024,
    );
    let m_fs_none = iso_fs_none.execute_bytecode(&bc_fs, None).unwrap();
    assert!(
        m_fs_none.return_value.starts_with("ERR_SLICE_FS_DENIED|")
            && !m_fs_none.return_value.contains("writable here"),
        "expected no writable hint under pure_compute, got: {:?}",
        m_fs_none.return_value
    );
}
