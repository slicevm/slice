//! TypeScript / Decorator / Explicit-Resource-Management / Auto-Accessor / Standalone ESM Helpers.

use crate::compiler::diagnostics::default_oxc_parse_options;
use crate::linker::{
    VIRTUAL_NO_FS_DIR, has_esm_default_export_marker, is_builtin_module, is_jsx_runtime_builtin,
    slice_with_edits, transform_module_to_cjs,
};
use oxc::ast_visit::{Visit, walk};
use std::path::Path;

#[inline]
fn format_blake3_rc_hex(digest: &blake3::Hash) -> String {
    let key_u64 = u64::from_le_bytes(digest.as_bytes()[0..8].try_into().unwrap());
    format!("{:016x}", key_u64)
}

#[inline]
pub(crate) fn compute_slice_rc_hex_key(payload: &str) -> String {
    format_blake3_rc_hex(&blake3::hash(payload.as_bytes()))
}

#[inline]
pub(crate) fn compute_slice_rc_hex_key_parts(modules_code: &str, entry_body: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(modules_code.as_bytes());
    hasher.update(b"\n");
    hasher.update(entry_body.as_bytes());
    format_blake3_rc_hex(&hasher.finalize())
}

#[inline]
fn is_ascii_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

#[inline]
pub(crate) fn contains_ident_token(bytes: &[u8], kw: &[u8]) -> bool {
    for pos in memchr::memmem::find_iter(bytes, kw) {
        let left_ok = pos == 0 || !is_ascii_ident_byte(bytes[pos - 1]);
        let end = pos + kw.len();
        let right_ok = end == bytes.len() || !is_ascii_ident_byte(bytes[end]);
        if left_ok && right_ok {
            return true;
        }
    }
    false
}

/// Fast zero-allocation pre-scan checking whether `source` may contain any TypeScript, JSX,
/// decorator (`@`), auto-accessor (`accessor`), or explicit resource management (`using`) syntax.
///
/// Uses identifier-boundary checks instead of space-padded `" kw "` substrings so keywords at
/// BOF, after `(`, `{`, `;`, or `\n` (such as `constructor(readonly x = 1)` or `abstract class A`)
/// are never missed.
#[inline]
pub(crate) fn may_contain_ts_or_jsx(source: &str) -> bool {
    let bytes = source.as_bytes();
    if memchr::memchr3(b':', b'<', b'!', bytes).is_some() || memchr::memchr(b'@', bytes).is_some() {
        return true;
    }
    for kw in [
        &b"interface"[..],
        &b"type"[..],
        &b"enum"[..],
        &b"namespace"[..],
        &b"declare"[..],
        &b"as"[..],
        &b"satisfies"[..],
        &b"implements"[..],
        &b"abstract"[..],
        &b"readonly"[..],
        &b"public"[..],
        &b"private"[..],
        &b"protected"[..],
        &b"override"[..],
        &b"accessor"[..],
        &b"using"[..],
    ] {
        if contains_ident_token(bytes, kw) {
            return true;
        }
    }
    false
}

/// Returns `(needs_cjs_module_mode, has_accessor_property)` for an already-parsed Oxc `Program`:
/// - `needs_cjs_module_mode`: `true` when `import x = require("...")` or `export = ...` is present,
///   telling `oxc::transformer` to emit CommonJS (`const x = require(...)` / `module.exports = ...`)
///   instead of raising an ESM diagnostic.
/// - `has_accessor_property`: `true` when any class contains an `accessor` property.
pub(crate) fn inspect_ts_transform_flags(program: &oxc::ast::ast::Program<'_>) -> (bool, bool) {
    use oxc::ast::ast::{
        AccessorProperty, TSExportAssignment, TSImportEqualsDeclaration, TSModuleReference,
    };
    use oxc::ast_visit::{Visit, walk};

    struct Inspector {
        needs_cjs_mode: bool,
        has_accessor: bool,
    }

    impl<'a> Visit<'a> for Inspector {
        #[inline]
        fn visit_ts_export_assignment(&mut self, _it: &TSExportAssignment<'a>) {
            self.needs_cjs_mode = true;
        }

        #[inline]
        fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
            if matches!(
                it.module_reference,
                TSModuleReference::ExternalModuleReference(_)
            ) {
                self.needs_cjs_mode = true;
            }
            walk::walk_ts_import_equals_declaration(self, it);
        }

        #[inline]
        fn visit_accessor_property(&mut self, _it: &AccessorProperty<'a>) {
            self.has_accessor = true;
        }
    }

    let mut inspector = Inspector {
        needs_cjs_mode: false,
        has_accessor: false,
    };
    inspector.visit_program(program);
    (inspector.needs_cjs_mode, inspector.has_accessor)
}

/// Self-contained ES2020 runtime helpers emitted only when Oxc lowers `@decorator` or `using` / `await using`.
pub(crate) const SLICE_OXC_BABEL_HELPERS: &str = r#"var babelHelpers = globalThis.babelHelpers || (globalThis.babelHelpers = {
  decorate: function(decorators, target, key, desc) {
    var c = arguments.length, r = c < 3 ? target : desc === null ? desc = Object.getOwnPropertyDescriptor(target, key) : desc, d;
    for (var i = decorators.length - 1; i >= 0; i--) {
      if (d = decorators[i]) r = (c < 3 ? d(r) : c > 3 ? d(target, key, r) : d(target, key)) || r;
    }
    if (c > 3 && r) Object.defineProperty(target, key, r);
    return r;
  },
  decorateParam: function(index, decorator) {
    return function(target, key) { decorator(target, key, index); };
  },
  decorateMetadata: function(k, v) {
    if (typeof Reflect === "object" && typeof Reflect.metadata === "function") return Reflect.metadata(k, v);
  },
  usingCtx: function() {
    var symSync = Symbol.dispose || Symbol.for("Symbol.dispose");
    var symAsync = Symbol.asyncDispose || Symbol.for("Symbol.asyncDispose");
    var stack = [], NO_ERR = {}, err = NO_ERR, hasErr = false;
    function pushDisp(v, asyncMode) {
      if (v === null || v === undefined) return v;
      if (typeof v !== "object" && typeof v !== "function") throw new TypeError("Object expected to be disposable");
      var fn = asyncMode ? (v[symAsync] || v[symSync]) : v[symSync];
      if (typeof fn !== "function") throw new TypeError("Object is not disposable");
      stack.push({ v: v, fn: fn, a: asyncMode });
      return v;
    }
    function wrapSuppressed(nextErr, prevErr) {
      if (typeof SuppressedError === "function") return new SuppressedError(nextErr, prevErr, "An error was suppressed during disposal");
      var e = new Error("An error was suppressed during disposal");
      e.name = "SuppressedError";
      e.error = nextErr;
      e.suppressed = prevErr;
      return e;
    }
    return {
      e: NO_ERR,
      u: function(v) { return pushDisp(v, false); },
      a: function(v) { return pushDisp(v, true); },
      d: function() {
        var caught = this.e !== NO_ERR;
        if (caught) { err = this.e; hasErr = true; }
        function next() {
          while (stack.length > 0) {
            var item = stack.pop();
            try {
              var res = item.fn.call(item.v);
              if (item.a) return Promise.resolve(res).then(next, onDispErr);
            } catch (e) {
              onDispErr(e);
            }
          }
          if (hasErr) throw err;
        }
        function onDispErr(e) {
          err = hasErr ? wrapSuppressed(e, err) : e;
          hasErr = true;
          return next();
        }
        return next();
      }
    };
  }
});
"#;

/// Lowers remaining ES Stage-3 `accessor` class elements (`accessor x = 1;`, `static accessor y = 2;`)
/// into standard ES2022 private backing fields (`#__slice_acc_N`) + `get` / `set` pairs.
pub(crate) fn lower_auto_accessors_in_js(js_code: &str) -> String {
    use oxc::ast::ast::{AccessorProperty, Class, PropertyKey};
    use oxc::ast_visit::{Visit, walk};
    use oxc::span::GetSpan;

    if !contains_ident_token(js_code.as_bytes(), b"accessor") {
        return js_code.to_string();
    }

    let allocator = oxc::allocator::Allocator::default();
    let parse_opts = default_oxc_parse_options();
    let mut ret = oxc::parser::Parser::new(
        &allocator,
        js_code,
        oxc::span::SourceType::ts().with_module(true),
    )
    .with_options(parse_opts)
    .parse();
    if !ret.diagnostics.is_empty() {
        ret = oxc::parser::Parser::new(
            &allocator,
            js_code,
            oxc::span::SourceType::ts().with_module(false),
        )
        .with_options(parse_opts)
        .parse();
        if !ret.diagnostics.is_empty() {
            return js_code.to_string();
        }
    }

    struct AccessorCollector<'s> {
        src: &'s str,
        counter: usize,
        edits: Vec<(usize, usize, String)>,
    }

    impl<'a> Visit<'a> for AccessorCollector<'_> {
        fn visit_class(&mut self, cls: &Class<'a>) {
            walk::walk_class(self, cls);
        }

        fn visit_accessor_property(&mut self, acc: &AccessorProperty<'a>) {
            if acc.r#type.is_abstract() {
                self.edits.push((
                    acc.span.start as usize,
                    acc.span.end as usize,
                    String::new(),
                ));
                return;
            }
            let id = self.counter;
            self.counter += 1;
            let priv_field = format!("#__slice_acc_{id}");
            let static_kw = if acc.r#static { "static " } else { "" };
            let init_rhs = match &acc.value {
                Some(expr) => {
                    let s = expr.span().start as usize;
                    let e = expr.span().end as usize;
                    format!(" = {}", &self.src[s..e])
                }
                None => String::new(),
            };
            let key_src = {
                let ks = acc.key.span().start as usize;
                let ke = acc.key.span().end as usize;
                if acc.key.is_computed() {
                    format!("[{}]", &self.src[ks..ke])
                } else if matches!(acc.key, PropertyKey::PrivateIdentifier(_)) {
                    let raw = &self.src[ks..ke];
                    // Private accessor `#x`: use a distinct backing slot `#__slice_acc_N`
                    raw.to_string()
                } else {
                    self.src[ks..ke].to_string()
                }
            };
            let replacement = format!(
                "{static_kw}{priv_field}{init_rhs}; {static_kw}get {key_src}() {{ return this.{priv_field}; }} {static_kw}set {key_src}(__v) {{ this.{priv_field} = __v; }}"
            );
            self.edits
                .push((acc.span.start as usize, acc.span.end as usize, replacement));
        }
    }

    let mut collector = AccessorCollector {
        src: js_code,
        counter: 0,
        edits: Vec::new(),
    };
    collector.visit_program(&ret.program);
    if collector.edits.is_empty() {
        return js_code.to_string();
    }
    collector.edits.sort_by_key(|e| e.0);
    slice_with_edits(js_code, 0, js_code.len(), &collector.edits)
}

/// Top-level AST signals for deciding whether standalone JS requires ESM/CJS lowering or
/// a `__SLICE_RC` default-export handler envelope (#295).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct TopLevelModuleSignals {
    pub has_builtin_import: bool,
    pub has_esm_syntax: bool,
    pub has_esm_default_export: bool,
    pub has_top_level_cjs_module_exports: bool,
    pub has_top_level_default_export_marker: bool,
    pub has_top_level_await: bool,
}

fn binding_pattern_declares_ident(pat: &oxc::ast::ast::BindingPattern<'_>, target: &str) -> bool {
    match pat {
        oxc::ast::ast::BindingPattern::BindingIdentifier(id) => id.name.as_str() == target,
        oxc::ast::ast::BindingPattern::ObjectPattern(obj) => {
            obj.properties
                .iter()
                .any(|p| binding_pattern_declares_ident(&p.value, target))
                || obj
                    .rest
                    .as_ref()
                    .is_some_and(|r| binding_pattern_declares_ident(&r.argument, target))
        }
        oxc::ast::ast::BindingPattern::ArrayPattern(arr) => {
            arr.elements
                .iter()
                .filter_map(|e| e.as_binding_pattern())
                .any(|e| binding_pattern_declares_ident(e, target))
                || arr
                    .rest
                    .as_ref()
                    .is_some_and(|r| binding_pattern_declares_ident(&r.argument, target))
        }
        oxc::ast::ast::BindingPattern::AssignmentPattern(ap) => {
            binding_pattern_declares_ident(&ap.left, target)
        }
    }
}

fn stmts_declare_ident(stmts: &[oxc::ast::ast::Statement<'_>], target: &str) -> bool {
    for stmt in stmts {
        match stmt {
            oxc::ast::ast::Statement::VariableDeclaration(vd) => {
                if vd
                    .declarations
                    .iter()
                    .any(|d| binding_pattern_declares_ident(&d.id, target))
                {
                    return true;
                }
            }
            oxc::ast::ast::Statement::FunctionDeclaration(f) => {
                if f.id.as_ref().is_some_and(|id| id.name.as_str() == target) {
                    return true;
                }
            }
            oxc::ast::ast::Statement::ClassDeclaration(c)
                if c.id.as_ref().is_some_and(|id| id.name.as_str() == target) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn params_declare_ident(params: &oxc::ast::ast::FormalParameters<'_>, target: &str) -> bool {
    params
        .items
        .iter()
        .any(|p| binding_pattern_declares_ident(&p.pattern, target))
        || params
            .rest
            .as_ref()
            .is_some_and(|r| binding_pattern_declares_ident(&r.rest.argument, target))
}

struct TopLevelModuleVisitor {
    signals: TopLevelModuleSignals,
    fn_depth: usize,
    exports_shadow_depth: usize,
    module_shadow_depth: usize,
}

impl TopLevelModuleVisitor {
    #[inline]
    fn is_exports_free(&self) -> bool {
        self.exports_shadow_depth == 0
    }

    #[inline]
    fn is_module_free(&self) -> bool {
        self.module_shadow_depth == 0
    }
}

impl<'a> Visit<'a> for TopLevelModuleVisitor {
    fn visit_statement(&mut self, stmt: &oxc::ast::ast::Statement<'a>) {
        if self.fn_depth == 0 {
            match stmt {
                oxc::ast::ast::Statement::ImportDeclaration(imp) => {
                    self.signals.has_esm_syntax = true;
                    if let Some(spec) = imp.source.value.as_str()
                        && (is_builtin_module(spec) || is_jsx_runtime_builtin(spec))
                    {
                        self.signals.has_builtin_import = true;
                    }
                    return;
                }
                oxc::ast::ast::Statement::ExportDefaultDeclaration(_) => {
                    self.signals.has_esm_syntax = true;
                    self.signals.has_esm_default_export = true;
                    self.signals.has_top_level_default_export_marker = true;
                }
                oxc::ast::ast::Statement::ExportNamedDeclaration(named) => {
                    self.signals.has_esm_syntax = true;
                    if !named.export_kind.is_type()
                        && named
                            .specifiers
                            .iter()
                            .any(|s| !s.export_kind.is_type() && s.exported.name() == "default")
                    {
                        self.signals.has_esm_default_export = true;
                        self.signals.has_top_level_default_export_marker = true;
                    }
                }
                oxc::ast::ast::Statement::ExportFromDeclaration(exp_from) => {
                    self.signals.has_esm_syntax = true;
                    if !exp_from.export_kind.is_type()
                        && exp_from
                            .specifiers
                            .iter()
                            .any(|s| !s.export_kind.is_type() && s.exported.name() == "default")
                    {
                        self.signals.has_esm_default_export = true;
                        self.signals.has_top_level_default_export_marker = true;
                    }
                }
                oxc::ast::ast::Statement::ExportDeclaration(_)
                | oxc::ast::ast::Statement::ExportAllDeclaration(_) => {
                    self.signals.has_esm_syntax = true;
                }
                _ => {}
            }
        }
        walk::walk_statement(self, stmt);
    }

    fn visit_function(
        &mut self,
        func: &oxc::ast::ast::Function<'a>,
        flags: oxc::syntax::scope::ScopeFlags,
    ) {
        let shadows_exports = params_declare_ident(&func.params, "exports")
            || func
                .body
                .as_ref()
                .is_some_and(|b| stmts_declare_ident(&b.statements, "exports"));
        let shadows_module = params_declare_ident(&func.params, "module")
            || func
                .body
                .as_ref()
                .is_some_and(|b| stmts_declare_ident(&b.statements, "module"));
        self.fn_depth += 1;
        if shadows_exports {
            self.exports_shadow_depth += 1;
        }
        if shadows_module {
            self.module_shadow_depth += 1;
        }
        walk::walk_function(self, func, flags);
        if shadows_exports {
            self.exports_shadow_depth -= 1;
        }
        if shadows_module {
            self.module_shadow_depth -= 1;
        }
        self.fn_depth -= 1;
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc::ast::ast::ArrowFunctionExpression<'a>,
    ) {
        let body_declares = |target: &str| match &arrow.body {
            oxc::ast::ast::ArrowFunctionBody::FunctionBody(b) => {
                stmts_declare_ident(&b.statements, target)
            }
            _ => false,
        };
        let shadows_exports =
            params_declare_ident(&arrow.params, "exports") || body_declares("exports");
        let shadows_module =
            params_declare_ident(&arrow.params, "module") || body_declares("module");
        self.fn_depth += 1;
        if shadows_exports {
            self.exports_shadow_depth += 1;
        }
        if shadows_module {
            self.module_shadow_depth += 1;
        }
        walk::walk_arrow_function_expression(self, arrow);
        if shadows_exports {
            self.exports_shadow_depth -= 1;
        }
        if shadows_module {
            self.module_shadow_depth -= 1;
        }
        self.fn_depth -= 1;
    }

    fn visit_await_expression(&mut self, expr: &oxc::ast::ast::AwaitExpression<'a>) {
        if self.fn_depth == 0 {
            self.signals.has_top_level_await = true;
        }
        walk::walk_await_expression(self, expr);
    }

    fn visit_import_expression(&mut self, expr: &oxc::ast::ast::ImportExpression<'a>) {
        self.signals.has_esm_syntax = true;
        walk::walk_import_expression(self, expr);
    }

    fn visit_static_member_expression(&mut self, expr: &oxc::ast::ast::StaticMemberExpression<'a>) {
        if let oxc::ast::ast::Expression::Identifier(obj) = &expr.object
            && obj.name.as_str() == "module"
            && expr.property.name.as_str() == "exports"
            && self.is_module_free()
        {
            self.signals.has_top_level_cjs_module_exports = true;
        }
        walk::walk_static_member_expression(self, expr);
    }

    fn visit_assignment_expression(&mut self, expr: &oxc::ast::ast::AssignmentExpression<'a>) {
        if self.is_exports_free()
            && let oxc::ast::ast::AssignmentTarget::StaticMemberExpression(mem) = &expr.left
            && let oxc::ast::ast::Expression::Identifier(obj) = &mem.object
            && obj.name.as_str() == "exports"
            && mem.property.name.as_str() == "default"
        {
            self.signals.has_top_level_default_export_marker = true;
            self.signals.has_top_level_cjs_module_exports = true;
        }
        walk::walk_assignment_expression(self, expr);
    }

    fn visit_call_expression(&mut self, expr: &oxc::ast::ast::CallExpression<'a>) {
        if self.is_exports_free()
            && let oxc::ast::ast::Expression::StaticMemberExpression(callee) = &expr.callee
            && let oxc::ast::ast::Expression::Identifier(obj) = &callee.object
            && obj.name.as_str() == "Object"
            && callee.property.name.as_str() == "defineProperty"
            && expr.arguments.len() >= 2
            && let Some(oxc::ast::ast::Expression::Identifier(arg0)) =
                expr.arguments[0].as_expression()
            && arg0.name.as_str() == "exports"
            && let Some(oxc::ast::ast::Expression::StringLiteral(arg1)) =
                expr.arguments[1].as_expression()
            && arg1.value.as_str() == Some("default")
        {
            self.signals.has_top_level_default_export_marker = true;
            self.signals.has_top_level_cjs_module_exports = true;
        }
        walk::walk_call_expression(self, expr);
    }
}

/// Inspects `js_code` with a fast `memchr` pre-filter followed by a top-level Oxc AST walk
/// so shadowed nested `exports`/`module` bindings (such as IIFE bundles) and string/comment
/// occurrences never trigger module lowering or handler wrapping (#295).
pub(crate) fn inspect_top_level_module_signals(js_code: &str) -> TopLevelModuleSignals {
    let bytes = js_code.as_bytes();
    if memchr::memmem::find(bytes, b"var __slice_modules =").is_some() {
        return TopLevelModuleSignals::default();
    }
    let may_have_signal = contains_ident_token(bytes, b"import")
        || contains_ident_token(bytes, b"export")
        || memchr::memmem::find(bytes, b"module.exports").is_some()
        || memchr::memmem::find(bytes, b"exports.default").is_some()
        || memchr::memmem::find(bytes, b"Object.defineProperty").is_some();
    if !may_have_signal {
        return TopLevelModuleSignals::default();
    }

    let allocator = oxc::allocator::Allocator::default();
    let parse_opts = default_oxc_parse_options();
    let ret = oxc::parser::Parser::new(
        &allocator,
        js_code,
        oxc::span::SourceType::ts().with_module(true),
    )
    .with_options(parse_opts)
    .parse();

    let top_shadows_exports = stmts_declare_ident(&ret.program.body, "exports");
    let top_shadows_module = stmts_declare_ident(&ret.program.body, "module");
    let mut visitor = TopLevelModuleVisitor {
        signals: TopLevelModuleSignals::default(),
        fn_depth: 0,
        exports_shadow_depth: usize::from(top_shadows_exports),
        module_shadow_depth: usize::from(top_shadows_module),
    };
    visitor.visit_program(&ret.program);
    visitor.signals
}

/// Checks whether a standalone (non-bundled) JS module contains a top-level `export default`,
/// unbound CJS `module.exports`, or an ESM `import` targeting a built-in runtime module.
pub(crate) fn has_standalone_builtin_import_or_cjs_export(js_code: &str) -> bool {
    let sig = inspect_top_level_module_signals(js_code);
    sig.has_builtin_import || sig.has_esm_default_export || sig.has_top_level_cjs_module_exports
}

/// Fast pre-check returning `true` when `js_code` is not already a bundled `__slice_modules`
/// envelope and contains an `import`, `export`, `module.exports`, or `require(` token that
/// may need unbundled ESM/CJS lowering for Tier-1 `Boa` execution.
#[inline]
pub fn needs_unbundled_esm_lowering(js_code: &str) -> bool {
    let bytes = js_code.as_bytes();
    if memchr::memmem::find(bytes, b"var __slice_modules =").is_some() {
        return false;
    }
    contains_ident_token(bytes, b"import")
        || contains_ident_token(bytes, b"export")
        || memchr::memmem::find(bytes, b"module.exports").is_some()
        || memchr::memmem::find(bytes, b"require(").is_some()
}

/// Wraps an already-lowered standalone CommonJS body into either a `__SLICE_RC` default-export
/// envelope or a `globalThis.__slice_cas_exports` / `exports` preamble, rewriting any unshadowed
/// `require(...)` calls via `rewrite_require_fn`.
pub(crate) fn finalize_standalone_cjs_envelope(
    cjs: &str,
    wrap_exports_preamble: bool,
    wrap_as_default_handler: bool,
    rewrite_require_fn: fn(&str) -> String,
) -> String {
    if wrap_as_default_handler && has_esm_default_export_marker(cjs) {
        let rc_key = compute_slice_rc_hex_key(cjs);
        let direct_body = rewrite_require_fn(cjs);
        return format!(
            "var __slice_modules = {{}};//__SLICE_RC:{rc_key}\nif (typeof globalThis.__slice_cas_exports === \"object\" && globalThis.__slice_cas_exports !== null) {{\nvar exports = globalThis.__slice_cas_exports, module = globalThis.__slice_cas_module;\n{direct_body}\n}} else {{\nvar __rc = globalThis.__slice_rc || (globalThis.__slice_rc = Object.create(null));\nvar __run = __rc[\"{rc_key}\"];\nif (!__run) {{\nvar __h = null;\n__run = __rc[\"{rc_key}\"] = function() {{\nif (!__h) {{\nvar exports = {{}}, module = {{ exports: exports }};\n{direct_body}\n__h = exports.__esModule ? exports.default : module.exports;\n}}\nif (__h) globalThis.__slice_dispatch_fetch(__h);\n}};\n}}\n__run();\n}}\n"
        );
    }
    let rewritten = rewrite_require_fn(cjs);
    if wrap_exports_preamble && memchr::memmem::find(rewritten.as_bytes(), b"exports").is_some() {
        format!(
            "var exports = (typeof globalThis.__slice_cas_exports === \"object\" && globalThis.__slice_cas_exports !== null) ? globalThis.__slice_cas_exports : {{}}, module = (typeof globalThis.__slice_cas_module === \"object\" && globalThis.__slice_cas_module !== null) ? globalThis.__slice_cas_module : {{ exports: exports }};\n{rewritten}"
        )
    } else {
        rewritten
    }
}

/// Lowers any unbundled ESM `import` / `export` statements into CommonJS (`__slice_cjs_require` +
/// `exports` / `module.exports`) with zero host filesystem `stat()` syscalls so Tier-1 `Boa` can
/// execute both standalone `export const` scripts and multi-blob `MappedCasArchive` modules.
pub fn lower_unbundled_esm_for_boa(
    js_code: &str,
    rewrite_require_fn: fn(&str) -> String,
) -> String {
    let bytes = js_code.as_bytes();
    if memchr::memmem::find(bytes, b"var __slice_modules =").is_some() {
        return js_code.to_string();
    }
    let sig = inspect_top_level_module_signals(js_code);
    if !sig.has_esm_syntax && !sig.has_top_level_cjs_module_exports {
        return if memchr::memmem::find(bytes, b"require(").is_some() {
            rewrite_require_fn(js_code)
        } else {
            js_code.to_string()
        };
    }

    let mut dummy_deps = Vec::new();
    let cjs = if sig.has_esm_syntax {
        transform_module_to_cjs(js_code, Path::new(VIRTUAL_NO_FS_DIR), None, &mut dummy_deps)
    } else {
        js_code.to_string()
    };
    let had_esm_transform = cjs != js_code;
    let wrap_as_default_handler =
        sig.has_top_level_default_export_marker && !sig.has_top_level_await;
    finalize_standalone_cjs_envelope(
        &cjs,
        had_esm_transform || sig.has_top_level_cjs_module_exports,
        wrap_as_default_handler,
        rewrite_require_fn,
    )
}
