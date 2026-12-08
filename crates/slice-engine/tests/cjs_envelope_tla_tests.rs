//! Regression tests for #295: nested `exports.default` / `module.exports` inside IIFEs,
//! strings, or comments must not trigger `__SLICE_RC` handler wrapping or break top-level `await`.

use crate::{HttpRequestContext, SliceIsolate, compile_source_to_bytecode, run_source_isolated};
use slice_sandbox::CapabilityToken;

#[test]
fn test_issue_295_nested_cjs_iife_with_top_level_await() {
    let repro = r#"
const f = (x) => x;
const e = (function() { var exports = {}, module = { exports }; exports.default = 1; return module.exports; })();
const o = await f(2);
console.log(o, JSON.stringify(e));
"#;

    // 1. Direct source execution
    let out_src = run_source_isolated(
        "issue-295-src",
        repro,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    )
    .expect("direct source execution of #295 repro must succeed");
    assert!(
        out_src
            .stdout
            .iter()
            .any(|s| s.contains("2") && s.contains("\"default\":1")),
        "expected '2 {{\"default\":1}}' in stdout, got: {:?}",
        out_src.stdout
    );

    // 2. Compiled .cas bytecode execution
    let cas = compile_source_to_bytecode(repro);
    let mut iso = SliceIsolate::spawn(
        "issue-295-cas",
        0,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    );
    let out_cas = iso
        .execute_bytecode(&cas, None)
        .expect(".cas execution of #295 repro must succeed");
    assert!(
        out_cas
            .stdout
            .iter()
            .any(|s| s.contains("2") && s.contains("\"default\":1")),
        "expected '2 {{\"default\":1}}' in .cas stdout, got: {:?}",
        out_cas.stdout
    );
}

#[test]
fn test_issue_295_cloud_deploy_iife_bundle_with_top_level_await_and_completion_value() {
    let script = r#"
// Comment mentioning exports.default = 1 and module.exports = {}
const note = "exports.default = 1; module.exports = {}";
const __slice_default = (() => {
    var exports = {}, module = { exports: exports };
    Object.defineProperty(exports, "__esModule", { value: true });
    exports.default = async function(input) {
        return { doubled: input.n * 2, noteLen: note.length };
    };
    return exports.__esModule ? exports.default : module.exports;
})();
const out = await __slice_default({ n: 21 });
JSON.stringify(out);
"#;

    let cas = compile_source_to_bytecode(script);
    let mut iso = SliceIsolate::spawn(
        "issue-295-cloud-bundle",
        0,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    );
    let res = iso
        .execute_bytecode(&cas, None)
        .expect("cloud bundle + top-level await must succeed");
    assert_eq!(
        res.return_value, r#"{"doubled":42,"noteLen":40}"#,
        "top-level completion value must be preserved"
    );
}

#[test]
fn test_issue_295_export_default_fetch_handler_still_works() {
    let handler = r#"
export default {
    fetch(req) {
        return new Response("handler-ok:" + new URL(req.url).pathname, { status: 200 });
    }
};
"#;
    let cas = compile_source_to_bytecode(handler);
    let mut iso = SliceIsolate::spawn(
        "issue-295-fetch-handler",
        0,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    );
    let req = HttpRequestContext {
        method: "GET",
        path: "/hello",
        query: "",
        headers: &[],
        body: "",
        body_bytes: None,
        tenant_id: "issue-295-fetch-handler",
    };
    let resp = iso
        .execute_http_request(&cas, None, &req)
        .expect("export default { fetch } handler must still execute");
    assert_eq!(resp.status_code, 200);
    assert_eq!(resp.response_body, "handler-ok:/hello");
}
