//! Regression tests for ECMAScript Annex B built-ins (#283):
//! `String.prototype.substr`, `trimLeft`/`trimRight`, HTML string methods,
//! `RegExp.prototype.compile`, metering under tight heap cages, and `.cas` execution.

use crate::{SliceIsolate, compile_source_to_bytecode, run_source_isolated};
use slice_sandbox::CapabilityToken;

const ANNEX_B_SCRIPT: &str = r##"
const errors = [];
function assertEq(label, got, exp) {
    if (got !== exp) errors.push(label + ": expected " + JSON.stringify(exp) + ", got " + JSON.stringify(got));
}

// 1. Exact repro from #283
assertEq("typeof instance substr", typeof "abc".substr, "function");
assertEq("typeof proto substr", typeof String.prototype.substr, "function");
assertEq("substr basic", "abcdef".substr(1, 3), "bcd");

for (const m of [
    "anchor", "big", "blink", "bold", "fixed", "fontcolor", "fontsize",
    "italics", "link", "small", "strike", "sub", "sup", "trimLeft", "trimRight"
]) {
    assertEq("String.prototype." + m, typeof String.prototype[m], "function");
}
assertEq("RegExp.prototype.compile", typeof RegExp.prototype.compile, "function");

// 2. substr edge cases
assertEq("substr negative start", "abcdef".substr(-3, 2), "de");
assertEq("substr negative start clamp", "abcdef".substr(-99, 2), "ab");
assertEq("substr start beyond len", "abc".substr(10, 2), "");
assertEq("substr missing len", "abcdef".substr(2), "cdef");
assertEq("substr NaN start", "abcdef".substr(NaN, 2), "ab");
assertEq("substr NaN len", "abcdef".substr(1, NaN), "");
assertEq("substr negative len", "abcdef".substr(1, -2), "");
assertEq("substr Infinity len", "abcdef".substr(2, Infinity), "cdef");
assertEq("substr surrogate pair", "a\u{1F600}b".substr(1, 2), "\u{1F600}");

// 3. trimLeft / trimRight strict identity with trimStart / trimEnd
assertEq("trimLeft === trimStart", String.prototype.trimLeft === String.prototype.trimStart, true);
assertEq("trimRight === trimEnd", String.prototype.trimRight === String.prototype.trimEnd, true);
assertEq("trimLeft behavior", "  hi  ".trimLeft(), "hi  ");
assertEq("trimRight behavior", "  hi  ".trimRight(), "  hi");

// 4. HTML wrapper methods & attribute quote escaping
assertEq("anchor escaping", "hi".anchor('a"b'), '<a name="a&quot;b">hi</a>');
assertEq("link escaping", "hi".link('https://x.test/?q="1"'), '<a href="https://x.test/?q=&quot;1&quot;">hi</a>');
assertEq("fontcolor escaping", "hi".fontcolor('"red"'), '<font color="&quot;red&quot;">hi</font>');
assertEq("fontsize", "hi".fontsize(7), '<font size="7">hi</font>');
assertEq("bold", "hi".bold(), "<b>hi</b>");
assertEq("italics", "hi".italics(), "<i>hi</i>");
assertEq("big", "hi".big(), "<big>hi</big>");
assertEq("small", "hi".small(), "<small>hi</small>");
assertEq("fixed", "hi".fixed(), "<tt>hi</tt>");
assertEq("blink", "hi".blink(), "<blink>hi</blink>");
assertEq("strike", "hi".strike(), "<strike>hi</strike>");
assertEq("sub", "hi".sub(), "<sub>hi</sub>");
assertEq("sup", "hi".sup(), "<sup>hi</sup>");

// 5. RegExp.prototype.compile
const re = /abc/i;
re.compile("def", "g");
assertEq("compile source", re.source, "def");
assertEq("compile flags", re.flags, "g");
assertEq("compile match", re.test("xxdefyy"), true);
assertEq("compile old no match", /def/g.test("abc"), false);

// 6. yaml 2.x lexer pattern (`this.buffer.substr(this.pos, n)`)
class MiniYamlLexer {
    constructor(buf) { this.buffer = buf; this.pos = 0; }
    peek(n) { return this.buffer.substr(this.pos, n); }
    parseKV() {
        const out = {};
        const lines = this.buffer.split("\n");
        for (const line of lines) {
            const trimmed = line.trimLeft().trimRight();
            if (!trimmed || trimmed.startsWith("#")) continue;
            const idx = trimmed.indexOf(":");
            if (idx > 0) {
                const k = trimmed.substr(0, idx).trimRight();
                const v = trimmed.substr(idx + 1).trimLeft();
                out[k] = isNaN(Number(v)) ? v : Number(v);
            }
        }
        return out;
    }
}
const lexer = new MiniYamlLexer("  a: 1  \n  name: slice  \n");
assertEq("yaml peek", lexer.peek(5), "  a: ");
const parsed = lexer.parseKV();
assertEq("yaml a", parsed.a, 1);
assertEq("yaml name", parsed.name, "slice");

if (errors.length > 0) {
    throw new Error("Annex B failures: " + errors.join(" | "));
}
console.log("ANNEX_B_OK");
"##;

#[test]
fn test_issue_283_annex_b_builtins_source_and_cas() {
    // 1. Direct source execution (Tier-1)
    let out_src = run_source_isolated(
        "annex-b-src",
        ANNEX_B_SCRIPT,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    )
    .expect("direct source Annex B execution must succeed");
    assert!(
        out_src.stdout.iter().any(|s| s.contains("ANNEX_B_OK")),
        "expected ANNEX_B_OK in stdout, got: {:?}",
        out_src.stdout
    );

    // 2. Compiled .cas bytecode execution
    let cas = compile_source_to_bytecode(ANNEX_B_SCRIPT);
    let mut iso = SliceIsolate::spawn(
        "annex-b-cas",
        0,
        CapabilityToken::pure_compute(),
        5_000_000,
        32 * 1024 * 1024,
    );
    let out_cas = iso
        .execute_bytecode(&cas, None)
        .expect("compiled .cas Annex B execution must succeed");
    assert!(
        out_cas.stdout.iter().any(|s| s.contains("ANNEX_B_OK")),
        "expected ANNEX_B_OK in .cas stdout, got: {:?}",
        out_cas.stdout
    );
}

#[test]
fn test_issue_283_annex_b_string_methods_are_heap_metered() {
    // Repeatedly calling substr / link on large strings under a tight heap cage must trap cleanly.
    let bomb_substr = r#"
let s = "a".repeat(2048);
let acc = [];
for (let i = 0; i < 400; i++) {
    acc.push(s.substr(0, 2000));
}
acc.length;
"#;
    let res_substr = run_source_isolated(
        "annex-b-meter-substr",
        bomb_substr,
        CapabilityToken::pure_compute(),
        5_000_000,
        64 * 1024,
    );
    assert!(
        res_substr.is_err(),
        "substr allocation loop must respect tight 64 KB heap cage"
    );

    let bomb_html = r#"
let q = '"'.repeat(4096);
let acc = [];
for (let i = 0; i < 100; i++) {
    acc.push("x".link(q));
}
acc.length;
"#;
    let res_html = run_source_isolated(
        "annex-b-meter-html",
        bomb_html,
        CapabilityToken::pure_compute(),
        5_000_000,
        64 * 1024,
    );
    assert!(
        res_html.is_err(),
        "HTML create_html quote-expansion loop must respect tight 64 KB heap cage"
    );
}
