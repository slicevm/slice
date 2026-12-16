//! Top-Level `await` Detector and ECMA-262 Completion-Preserving Script Wrappers
//! (`has_top_level_await`, `wrap_top_level_await_script`, `wrap_top_level_return_script`).

use oxc::ast::ast::{
    AssignmentTarget, ChainElement, Declaration, Expression, ForStatementInit, ObjectPropertyKind,
    Program, Statement,
};
use oxc::span::GetSpan;

/// Parses `code` as a TypeScript/JavaScript module (with `allow_return_outside_function`),
/// falling back to script mode when non-module syntax (such as `with`) is present.
fn parse_ts_module_or_script<'a>(
    allocator: &'a oxc::allocator::Allocator,
    code: &'a str,
) -> Option<Program<'a>> {
    let parse_opts = oxc::parser::ParseOptions {
        allow_return_outside_function: true,
        ..Default::default()
    };
    let parsed_mod = oxc::parser::Parser::new(
        allocator,
        code,
        oxc::span::SourceType::ts().with_module(true),
    )
    .with_options(parse_opts)
    .parse();
    if parsed_mod.diagnostics.is_empty() {
        return Some(parsed_mod.program);
    }
    let parsed_script = oxc::parser::Parser::new(
        allocator,
        code,
        oxc::span::SourceType::ts().with_module(false),
    )
    .with_options(parse_opts)
    .parse();
    if parsed_script.diagnostics.is_empty() {
        Some(parsed_script.program)
    } else {
        None
    }
}

fn assign_target_has_tla(target: &AssignmentTarget<'_>) -> bool {
    match target {
        AssignmentTarget::ComputedMemberExpression(m) => {
            expr_has_tla(&m.object) || expr_has_tla(&m.expression)
        }
        AssignmentTarget::StaticMemberExpression(m) => expr_has_tla(&m.object),
        AssignmentTarget::TSAsExpression(ts) => expr_has_tla(&ts.expression),
        AssignmentTarget::TSSatisfiesExpression(ts) => expr_has_tla(&ts.expression),
        AssignmentTarget::TSNonNullExpression(ts) => expr_has_tla(&ts.expression),
        AssignmentTarget::TSTypeAssertion(ts) => expr_has_tla(&ts.expression),
        _ => false,
    }
}

fn expr_has_tla(expr: &Expression<'_>) -> bool {
    match expr {
        Expression::AwaitExpression(_) => true,
        Expression::CallExpression(c) => {
            expr_has_tla(&c.callee)
                || c.arguments
                    .iter()
                    .any(|a| a.as_expression().is_some_and(expr_has_tla))
        }
        Expression::NewExpression(n) => {
            expr_has_tla(&n.callee)
                || n.arguments
                    .iter()
                    .any(|a| a.as_expression().is_some_and(expr_has_tla))
        }
        Expression::StaticMemberExpression(m) => expr_has_tla(&m.object),
        Expression::ComputedMemberExpression(m) => {
            expr_has_tla(&m.object) || expr_has_tla(&m.expression)
        }
        Expression::ChainExpression(ch) => match &ch.expression {
            ChainElement::CallExpression(c) => {
                expr_has_tla(&c.callee)
                    || c.arguments
                        .iter()
                        .any(|a| a.as_expression().is_some_and(expr_has_tla))
            }
            ChainElement::StaticMemberExpression(m) => expr_has_tla(&m.object),
            ChainElement::ComputedMemberExpression(m) => {
                expr_has_tla(&m.object) || expr_has_tla(&m.expression)
            }
            ChainElement::TSNonNullExpression(ts) => expr_has_tla(&ts.expression),
            ChainElement::PrivateFieldExpression(p) => expr_has_tla(&p.object),
        },
        Expression::TaggedTemplateExpression(t) => {
            expr_has_tla(&t.tag) || t.quasi.expressions.iter().any(expr_has_tla)
        }
        Expression::ImportExpression(imp) => expr_has_tla(&imp.source),
        Expression::BinaryExpression(b) => expr_has_tla(&b.left) || expr_has_tla(&b.right),
        Expression::LogicalExpression(l) => expr_has_tla(&l.left) || expr_has_tla(&l.right),
        Expression::UnaryExpression(u) => expr_has_tla(&u.argument),
        Expression::ConditionalExpression(c) => {
            expr_has_tla(&c.test) || expr_has_tla(&c.consequent) || expr_has_tla(&c.alternate)
        }
        Expression::AssignmentExpression(a) => {
            assign_target_has_tla(&a.left) || expr_has_tla(&a.right)
        }
        Expression::SequenceExpression(s) => s.expressions.iter().any(expr_has_tla),
        Expression::ParenthesizedExpression(p) => expr_has_tla(&p.expression),
        Expression::ArrayExpression(arr) => arr.elements.iter().any(|el| {
            if let Some(e) = el.as_expression() {
                expr_has_tla(e)
            } else if let oxc::ast::ast::ArrayExpressionElement::SpreadElement(sp) = el {
                expr_has_tla(&sp.argument)
            } else {
                false
            }
        }),
        Expression::ObjectExpression(obj) => obj.properties.iter().any(|prop| match prop {
            ObjectPropertyKind::ObjectProperty(p) => {
                (p.key.is_computed() && p.key.as_expression().is_some_and(expr_has_tla))
                    || expr_has_tla(&p.value)
            }
            ObjectPropertyKind::MethodProperty(m) => {
                m.key.is_computed() && m.key.as_expression().is_some_and(expr_has_tla)
            }
            ObjectPropertyKind::SpreadProperty(sp) => expr_has_tla(&sp.argument),
        }),
        Expression::TemplateLiteral(t) => t.expressions.iter().any(expr_has_tla),
        Expression::TSAsExpression(ts) => expr_has_tla(&ts.expression),
        Expression::TSSatisfiesExpression(ts) => expr_has_tla(&ts.expression),
        Expression::TSTypeAssertion(ts) => expr_has_tla(&ts.expression),
        Expression::TSNonNullExpression(ts) => expr_has_tla(&ts.expression),
        Expression::TSInstantiationExpression(ts) => expr_has_tla(&ts.expression),
        _ => false,
    }
}

fn stmt_has_tla(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::VariableDeclaration(vd) => vd
            .declarations
            .iter()
            .any(|d| d.init.as_ref().is_some_and(expr_has_tla)),
        Statement::ExpressionStatement(es) => expr_has_tla(&es.expression),
        Statement::BlockStatement(bs) => bs.body.iter().any(stmt_has_tla),
        Statement::IfStatement(ifs) => {
            expr_has_tla(&ifs.test)
                || stmt_has_tla(&ifs.consequent)
                || ifs.alternate.as_ref().is_some_and(stmt_has_tla)
        }
        Statement::ForOfStatement(fo) => {
            fo.r#await || expr_has_tla(&fo.right) || stmt_has_tla(&fo.body)
        }
        Statement::ForStatement(fs) => {
            let init_tla = fs.init.as_ref().is_some_and(|i| match i {
                ForStatementInit::VariableDeclaration(vd) => vd
                    .declarations
                    .iter()
                    .any(|d| d.init.as_ref().is_some_and(expr_has_tla)),
                _ => i.as_expression().is_some_and(expr_has_tla),
            });
            init_tla
                || fs.test.as_ref().is_some_and(expr_has_tla)
                || fs.update.as_ref().is_some_and(expr_has_tla)
                || stmt_has_tla(&fs.body)
        }
        Statement::WhileStatement(ws) => expr_has_tla(&ws.test) || stmt_has_tla(&ws.body),
        Statement::TryStatement(ts) => {
            ts.block.body.iter().any(stmt_has_tla)
                || ts
                    .handler
                    .as_ref()
                    .is_some_and(|h| h.body.body.iter().any(stmt_has_tla))
                || ts
                    .finalizer
                    .as_ref()
                    .is_some_and(|f| f.body.iter().any(stmt_has_tla))
        }
        Statement::ReturnStatement(rs) => rs.argument.as_ref().is_some_and(expr_has_tla),
        Statement::ThrowStatement(ts) => expr_has_tla(&ts.argument),
        Statement::DoWhileStatement(dw) => expr_has_tla(&dw.test) || stmt_has_tla(&dw.body),
        Statement::ForInStatement(fi) => expr_has_tla(&fi.right) || stmt_has_tla(&fi.body),
        Statement::SwitchStatement(sw) => {
            expr_has_tla(&sw.discriminant)
                || sw.cases.iter().any(|c| {
                    c.test.as_ref().is_some_and(expr_has_tla)
                        || c.consequent.iter().any(stmt_has_tla)
                })
        }
        Statement::LabeledStatement(ls) => stmt_has_tla(&ls.body),
        Statement::WithStatement(ws) => expr_has_tla(&ws.object) || stmt_has_tla(&ws.body),
        Statement::ExportDefaultDeclaration(exp) => {
            exp.declaration.as_expression().is_some_and(expr_has_tla)
        }
        Statement::ExportDeclaration(exp) => match &exp.declaration {
            Declaration::VariableDeclaration(vd) => vd
                .declarations
                .iter()
                .any(|d| d.init.as_ref().is_some_and(expr_has_tla)),
            _ => false,
        },
        _ => false,
    }
}

/// Detects via Oxc AST whether `code` contains any top-level `await` expression or `for await`
/// loop outside nested function/method scopes.
#[inline]
pub fn has_top_level_await(code: &str) -> bool {
    if memchr::memmem::find(code.as_bytes(), b"await").is_none() {
        return false;
    }
    let allocator = oxc::allocator::Allocator::default();
    let Some(program) = parse_ts_module_or_script(&allocator, code) else {
        return false;
    };
    program.body.iter().any(stmt_has_tla)
}

/// Returns `true` if `program` contains any top-level `return` statement outside nested
/// functions, arrows, methods, or class bodies (including inside top-level `if`/`try`/`for`/block
/// control-flow statements).
#[inline]
pub fn program_has_top_level_return(program: &Program<'_>) -> bool {
    fn stmt_has_top_level_return(stmt: &Statement<'_>) -> bool {
        match stmt {
            Statement::ReturnStatement(_) => true,
            Statement::BlockStatement(bs) => bs.body.iter().any(stmt_has_top_level_return),
            Statement::IfStatement(ifs) => {
                stmt_has_top_level_return(&ifs.consequent)
                    || ifs
                        .alternate
                        .as_ref()
                        .is_some_and(stmt_has_top_level_return)
            }
            Statement::ForStatement(fs) => stmt_has_top_level_return(&fs.body),
            Statement::ForInStatement(fi) => stmt_has_top_level_return(&fi.body),
            Statement::ForOfStatement(fo) => stmt_has_top_level_return(&fo.body),
            Statement::WhileStatement(ws) => stmt_has_top_level_return(&ws.body),
            Statement::DoWhileStatement(dw) => stmt_has_top_level_return(&dw.body),
            Statement::SwitchStatement(sw) => sw
                .cases
                .iter()
                .any(|c| c.consequent.iter().any(stmt_has_top_level_return)),
            Statement::TryStatement(ts) => {
                ts.block.body.iter().any(stmt_has_top_level_return)
                    || ts
                        .handler
                        .as_ref()
                        .is_some_and(|h| h.body.body.iter().any(stmt_has_top_level_return))
                    || ts
                        .finalizer
                        .as_ref()
                        .is_some_and(|f| f.body.iter().any(stmt_has_top_level_return))
            }
            Statement::LabeledStatement(ls) => stmt_has_top_level_return(&ls.body),
            Statement::WithStatement(ws) => stmt_has_top_level_return(&ws.body),
            _ => false,
        }
    }

    program.body.iter().any(stmt_has_top_level_return)
}

#[inline]
fn is_empty_completion_stmt(stmt: &Statement<'_>) -> bool {
    matches!(
        stmt,
        Statement::EmptyStatement(_)
            | Statement::VariableDeclaration(_)
            | Statement::FunctionDeclaration(_)
            | Statement::ClassDeclaration(_)
            | Statement::DebuggerStatement(_)
            | Statement::ImportDeclaration(_)
            | Statement::ExportAllDeclaration(_)
            | Statement::ExportDefaultDeclaration(_)
            | Statement::ExportNamedDeclaration(_)
            | Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_)
            | Statement::TSEnumDeclaration(_)
            | Statement::TSImportEqualsDeclaration(_)
            | Statement::TSExportAssignment(_)
            | Statement::TSNamespaceExportDeclaration(_)
    )
}

fn choose_hygienic_cv_name(code: &str) -> String {
    if !code.contains("__slice_cv") {
        return "__slice_cv".to_string();
    }
    let mut idx = 0usize;
    loop {
        let candidate = format!("__slice_cv_{idx}");
        if !code.contains(&candidate) {
            return candidate;
        }
        idx += 1;
    }
}

/// Collects `(start, end, replacement)` byte-span edits that capture the ECMA-262 completion value
/// of `stmt` into `cv_var`, preserving control flow (`break`/`continue`/`return`/`throw`/labels)
/// and respecting `finally` non-override (ECMA-262 14.15.3).
fn collect_completion_edits(
    stmt: &Statement<'_>,
    cv_var: &str,
    code: &str,
    in_label_chain: bool,
    edits: &mut Vec<(usize, usize, String)>,
) {
    match stmt {
        Statement::ExpressionStatement(es) => {
            let sp = es.expression.span();
            let s = sp.start as usize;
            let e = sp.end as usize;
            if s <= e && e <= code.len() {
                edits.push((s, s, format!("({cv_var} = (")));
                edits.push((e, e, "))".to_string()));
            }
        }
        Statement::BlockStatement(bs) => {
            for inner in &bs.body {
                collect_completion_edits(inner, cv_var, code, false, edits);
            }
        }
        Statement::IfStatement(ifs) => {
            if !in_label_chain {
                let s = ifs.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            collect_completion_edits(&ifs.consequent, cv_var, code, false, edits);
            if let Some(alt) = &ifs.alternate {
                collect_completion_edits(alt, cv_var, code, false, edits);
            }
        }
        Statement::TryStatement(ts) => {
            if !in_label_chain {
                let s = ts.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            for inner in &ts.block.body {
                collect_completion_edits(inner, cv_var, code, false, edits);
            }
            if let Some(handler) = &ts.handler {
                for inner in &handler.body.body {
                    collect_completion_edits(inner, cv_var, code, false, edits);
                }
            }
            // Per ECMA-262 14.15.3, normal completion of `finally` never overrides `try`/`catch`.
        }
        Statement::ForStatement(fs) => {
            if !in_label_chain {
                let s = fs.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            collect_completion_edits(&fs.body, cv_var, code, false, edits);
        }
        Statement::ForInStatement(fi) => {
            if !in_label_chain {
                let s = fi.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            collect_completion_edits(&fi.body, cv_var, code, false, edits);
        }
        Statement::ForOfStatement(fo) => {
            if !in_label_chain {
                let s = fo.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            collect_completion_edits(&fo.body, cv_var, code, false, edits);
        }
        Statement::WhileStatement(ws) => {
            if !in_label_chain {
                let s = ws.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            collect_completion_edits(&ws.body, cv_var, code, false, edits);
        }
        Statement::DoWhileStatement(dw) => {
            if !in_label_chain {
                let s = dw.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            collect_completion_edits(&dw.body, cv_var, code, false, edits);
        }
        Statement::SwitchStatement(sw) => {
            if !in_label_chain {
                let s = sw.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            for case in &sw.cases {
                for inner in &case.consequent {
                    collect_completion_edits(inner, cv_var, code, false, edits);
                }
            }
        }
        Statement::LabeledStatement(ls) => {
            if !in_label_chain {
                let s = ls.span.start as usize;
                edits.push((s, s, format!("{cv_var} = void 0; ")));
            }
            collect_completion_edits(&ls.body, cv_var, code, true, edits);
        }
        Statement::WithStatement(ws) => {
            collect_completion_edits(&ws.body, cv_var, code, false, edits);
        }
        _ => {}
    }
}

fn apply_completion_edits(code: &str, mut edits: Vec<(usize, usize, String)>) -> String {
    edits.sort_by_key(|(s, e, _)| (*s, *e));
    let extra: usize = edits.iter().map(|(_, _, r)| r.len()).sum();
    let mut out = String::with_capacity(code.len() + extra);
    let mut cursor = 0usize;
    for (start, end, repl) in edits {
        if start < cursor || end > code.len() || start > end {
            continue;
        }
        out.push_str(&code[cursor..start]);
        out.push_str(&repl);
        cursor = end;
    }
    out.push_str(&code[cursor..]);
    out
}

/// Wraps `code` inside `prefix ... suffix` while preserving the ECMA-262 completion value of the
/// script (#239):
/// - Zero-overhead fast path when the final top-level statement is an `ExpressionStatement`
///   (`return <expr>` directly, no extra local variable).
/// - Single-pass O(N) Oxc AST completion rewrite (`var __slice_cv; ... return __slice_cv;`) when
///   the final value-producing statement is a compound statement (`try/catch`, `if/else`, loops,
///   `switch`, blocks, labels, `with`) or followed by trailing empty-completion declarations.
fn wrap_script_with_completion(
    code: &str,
    program: &Program<'_>,
    prefix: &str,
    suffix: &str,
) -> String {
    wrap_script_with_completion_and_epilogue(code, program, prefix, "", suffix)
}

fn collect_binding_pattern_names(pat: &oxc::ast::ast::BindingPattern<'_>, out: &mut Vec<String>) {
    use oxc::ast::ast::BindingPattern;
    match pat {
        BindingPattern::BindingIdentifier(id) => {
            let name = id.name.as_str();
            if !name.is_empty() && !out.iter().any(|existing| existing == name) {
                out.push(name.to_string());
            }
        }
        BindingPattern::ObjectPattern(obj) => {
            for prop in &obj.properties {
                collect_binding_pattern_names(&prop.value, out);
            }
            if let Some(rest) = &obj.rest {
                collect_binding_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for elem in arr.elements.iter().filter_map(|e| e.as_binding_pattern()) {
                collect_binding_pattern_names(elem, out);
            }
            if let Some(rest) = &arr.rest {
                collect_binding_pattern_names(&rest.argument, out);
            }
        }
        BindingPattern::AssignmentPattern(assign) => {
            collect_binding_pattern_names(&assign.left, out);
        }
    }
}

fn collect_top_level_binding_names(program: &Program<'_>) -> Vec<String> {
    let mut names = Vec::new();
    for stmt in &program.body {
        match stmt {
            Statement::VariableDeclaration(decl) => {
                for d in &decl.declarations {
                    collect_binding_pattern_names(&d.id, &mut names);
                }
            }
            Statement::FunctionDeclaration(func) => {
                if let Some(id) = &func.id {
                    let name = id.name.as_str();
                    if !name.is_empty() && !names.iter().any(|existing| existing == name) {
                        names.push(name.to_string());
                    }
                }
            }
            Statement::ClassDeclaration(cls) => {
                if let Some(id) = &cls.id {
                    let name = id.name.as_str();
                    if !name.is_empty() && !names.iter().any(|existing| existing == name) {
                        names.push(name.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    names
}

fn wrap_script_with_completion_and_epilogue(
    code: &str,
    program: &Program<'_>,
    prefix: &str,
    epilogue: &str,
    suffix: &str,
) -> String {
    // Fast path: final top-level statement is an ExpressionStatement -> direct `return <expr>`.
    if epilogue.is_empty()
        && let Some(Statement::ExpressionStatement(es)) = program.body.last()
    {
        let start = es.span.start as usize;
        let end = es.span.end as usize;
        if start <= end && end <= code.len() {
            let mut out = String::with_capacity(code.len() + prefix.len() + suffix.len() + 16);
            out.push_str(prefix);
            out.push_str(&code[..start]);
            out.push_str("return ");
            out.push_str(&code[start..end]);
            out.push_str(&code[end..]);
            out.push_str(suffix);
            return out;
        }
    }

    // Find the last non-empty-completion statement at top level.
    let tail_stmt = program
        .body
        .iter()
        .rev()
        .find(|s| !is_empty_completion_stmt(s));

    let Some(target_stmt) = tail_stmt else {
        let mut out =
            String::with_capacity(code.len() + prefix.len() + epilogue.len() + suffix.len() + 2);
        out.push_str(prefix);
        out.push_str(code);
        if !epilogue.is_empty() {
            out.push('\n');
            out.push_str(epilogue);
        }
        out.push_str(suffix);
        return out;
    };

    let cv_var = choose_hygienic_cv_name(code);
    let mut edits = Vec::new();
    collect_completion_edits(target_stmt, &cv_var, code, false, &mut edits);
    if edits.is_empty() {
        let mut out =
            String::with_capacity(code.len() + prefix.len() + epilogue.len() + suffix.len() + 2);
        out.push_str(prefix);
        out.push_str(code);
        if !epilogue.is_empty() {
            out.push('\n');
            out.push_str(epilogue);
        }
        out.push_str(suffix);
        return out;
    }

    let rewritten = apply_completion_edits(code, edits);
    let mut out =
        String::with_capacity(rewritten.len() + prefix.len() + epilogue.len() + suffix.len() + 48);
    out.push_str(prefix);
    out.push_str("var ");
    out.push_str(&cv_var);
    out.push_str(";\n");
    out.push_str(&rewritten);
    if !epilogue.is_empty() {
        out.push('\n');
        out.push_str(epilogue);
    }
    out.push_str("\nreturn ");
    out.push_str(&cv_var);
    out.push(';');
    out.push_str(suffix);
    out
}

/// When `code` contains a top-level `return` statement outside nested functions (without top-level
/// `await`), wraps it in a synchronous IIFE `(function() { ... })()` while preserving the script's
/// fallthrough completion value so Tier-1 Boa matches Tier-0 and CJS modules.
pub fn wrap_top_level_return_script(code: &str) -> Option<String> {
    memchr::memmem::find(code.as_bytes(), b"return")?;
    let allocator = oxc::allocator::Allocator::default();
    let program = parse_ts_module_or_script(&allocator, code)?;
    if !program_has_top_level_return(&program) {
        return None;
    }
    Some(wrap_script_with_completion(
        code,
        &program,
        "(function() {\n",
        "\n})()\n",
    ))
}

/// When `code` contains a top-level `await`, wraps it into an async IIFE that preserves
/// the ECMA-262 completion value of the script (returning it via `globalThis.__slice_tla_v` /
/// `globalThis.__slice_tla_st`) so `boa_engine` can evaluate top-level `await` in
/// `Slice.evalSandbox`, `slice mcp` `slice_eval_ts`, and single-file scripts.
pub fn wrap_top_level_await_script(code: &str) -> Option<String> {
    memchr::memmem::find(code.as_bytes(), b"await")?;
    let allocator = oxc::allocator::Allocator::default();
    let program = parse_ts_module_or_script(&allocator, code)?;
    if !program.body.iter().any(stmt_has_tla) {
        return None;
    }
    Some(wrap_script_with_completion(
        code,
        &program,
        "globalThis.__slice_tla_st = 0;\nglobalThis.__slice_tla_v = undefined;\n(async function() {\n",
        "\n})().then(function(__v) { globalThis.__slice_tla_st = 1; globalThis.__slice_tla_v = __v; }, function(__e) { globalThis.__slice_tla_st = 2; globalThis.__slice_tla_v = __e; });\n",
    ))
}

/// Like [`wrap_top_level_await_script`], but also persists top-level `const`/`let`/`var`/`function`/`class`
/// declarations onto `globalThis` so subsequent `SliceSession::eval_step` turns can reference bindings
/// created inside a top-level `await` step (`#308`).
pub fn wrap_session_top_level_await_script(code: &str) -> Option<String> {
    memchr::memmem::find(code.as_bytes(), b"await")?;
    let allocator = oxc::allocator::Allocator::default();
    let program = parse_ts_module_or_script(&allocator, code)?;
    if !program.body.iter().any(stmt_has_tla) {
        return None;
    }
    let names = collect_top_level_binding_names(&program);
    let mut epilogue = String::new();
    for name in &names {
        epilogue.push_str("globalThis.");
        epilogue.push_str(name);
        epilogue.push_str(" = ");
        epilogue.push_str(name);
        epilogue.push_str(";\n");
    }
    Some(wrap_script_with_completion_and_epilogue(
        code,
        &program,
        "globalThis.__slice_tla_st = 0;\nglobalThis.__slice_tla_v = undefined;\n(async function() {\n",
        &epilogue,
        "\n})().then(function(__v) { globalThis.__slice_tla_st = 1; globalThis.__slice_tla_v = __v; }, function(__e) { globalThis.__slice_tla_st = 2; globalThis.__slice_tla_v = __e; });\n",
    ))
}
