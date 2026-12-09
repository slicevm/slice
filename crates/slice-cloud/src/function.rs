//! Cloud function contract (`export default`), local isolate execution (`fn invoke --local`),
//! and Oxc AST TypeScript input JSON Schema inference (`fn schema`) (#274).

use crate::cli::{CloudError, ExitCode, OutputMode, parse_flag_value};
use crate::manifest::{CloudFunctionConfig, CloudManifest};
use oxc::allocator::Allocator;
use oxc::ast::ast::{
    Declaration, ExportDefaultDeclarationKind, Expression, Statement, TSInterfaceDeclaration,
    TSLiteral, TSSignature, TSTupleElement, TSType, TSTypeName,
};
use oxc::parser::Parser;
use oxc::span::{GetSpan, SourceType};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use slice_cas::{bundle_function_entry_to_source, is_contract_export_default_line};
use slice_engine::{SandboxEvalOptions, SliceIsolate};
use slice_sandbox::CapabilityToken;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Result of executing a cloud function locally with the Slice Cloud function contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalFunctionResult {
    pub ok: bool,
    pub result: Option<Value>,
    pub error: Option<String>,
    pub logs: Vec<String>,
    pub duration_ms: f64,
    pub fuel_used: u64,
    pub memory_used_bytes: usize,
}

/// Applies the exact Slice Cloud function contract rewrite:
/// finds the single line whose first non-blank token is `export default` (followed by a
/// non-identifier character) and replaces `export default` with `const __slice_default =`
/// while preserving leading indentation and line numbers.
pub fn rewrite_cloud_function_export(source: &str) -> Result<String, CloudError> {
    let mut match_count = 0usize;
    let mut out = String::with_capacity(source.len() + 32);

    for line in source.split_inclusive('\n') {
        if is_contract_export_default_line(line) {
            match_count += 1;
            if match_count > 1 {
                return Err(CloudError::validation(
                    "cloud function must contain exactly one top-level 'export default' line (found multiple)",
                ));
            }
            let leading_len = line.len() - line.trim_start().len();
            let indent = &line[..leading_len];
            let after_export = line[leading_len..].strip_prefix("export").unwrap();
            let after_ws = after_export.trim_start();
            let rest = after_ws.strip_prefix("default").unwrap();
            out.push_str(indent);
            out.push_str("const __slice_default =");
            out.push_str(rest);
        } else {
            out.push_str(line);
        }
    }

    if match_count == 0 {
        return Err(CloudError::validation(
            "cloud function must contain exactly one top-level 'export default' line (found none)",
        ));
    }

    Ok(out)
}

/// Executes a cloud function source (TS or bundled JS) locally inside a fresh pure-compute
/// `SliceIsolate` honoring the function's manifest limits and `allow_net` hosts.
pub fn invoke_function_local(
    source: &str,
    fn_name: &str,
    version: u64,
    input_json: &str,
    cfg: &CloudFunctionConfig,
) -> Result<LocalFunctionResult, CloudError> {
    // Validate input JSON upfront so malformed input fails cleanly with exit 7.
    let parsed_input: Value = serde_json::from_str(input_json)
        .map_err(|e| CloudError::validation(format!("invalid --input JSON: {}", e)))?;
    let normalized_input = serde_json::to_string(&parsed_input)
        .map_err(|e| CloudError::validation(format!("failed to serialize input JSON: {}", e)))?;

    let rewritten = rewrite_cloud_function_export(source)?;
    let ctx_json = json!({
        "function": fn_name,
        "version": version,
        "requestId": format!("local_{}", crate::credentials::now_unix_secs()),
    })
    .to_string();

    let input_lit = serde_json::to_string(&normalized_input).unwrap();
    let ctx_lit = serde_json::to_string(&ctx_json).unwrap();

    let wrapper = format!(
        "(async () => {{\ntry {{\n{}\nconst __slice_res = await __slice_default(JSON.parse({}), JSON.parse({}));\nconsole.log('__SLICE_FN_OUT__:' + JSON.stringify(__slice_res === undefined ? null : __slice_res));\n}} catch (__e) {{\nconsole.log('__SLICE_FN_ERR__:' + String(__e && __e.stack ? __e.stack : __e));\n}}\n}})();\n",
        rewritten, input_lit, ctx_lit
    );

    let mut caps = CapabilityToken::pure_compute();
    for host in cfg.effective_allow_net() {
        caps = caps.with_net_host(host.clone());
    }

    let fuel = cfg.effective_fuel();
    let memory_bytes = cfg.effective_memory_kb().saturating_mul(1024);
    let timeout_ms = cfg.effective_timeout_ms();

    let mut isolate = SliceIsolate::spawn(
        format!("cloud-local-{}", fn_name),
        1,
        caps,
        fuel,
        memory_bytes,
    );
    isolate.set_wall_clock_limit_ms(Some(timeout_ms));

    let opts = SandboxEvalOptions {
        fuel: Some(fuel),
        memory_bytes: Some(memory_bytes),
        timeout_ms: Some(timeout_ms),
        allow_net: cfg.effective_allow_net().to_vec(),
        ..Default::default()
    };

    let started = Instant::now();
    let outcome = isolate.eval_sandbox(&wrapper, opts);
    let duration_ms = started.elapsed().as_secs_f64() * 1000.0;

    let mut user_logs = Vec::with_capacity(outcome.stdout.len());
    let mut fn_out: Option<String> = None;
    let mut fn_err: Option<String> = None;
    for line in outcome.stdout {
        if let Some(rest) = line.strip_prefix("__SLICE_FN_OUT__:") {
            fn_out = Some(rest.to_string());
        } else if let Some(rest) = line.strip_prefix("__SLICE_FN_ERR__:") {
            fn_err = Some(rest.to_string());
        } else {
            user_logs.push(line);
        }
    }

    if !outcome.ok {
        let err_msg = outcome
            .error
            .or(outcome.violation)
            .unwrap_or_else(|| "function execution failed".to_string());
        Ok(LocalFunctionResult {
            ok: false,
            result: None,
            error: Some(err_msg),
            logs: user_logs,
            duration_ms,
            fuel_used: outcome.fuel_used,
            memory_used_bytes: outcome.memory_used_bytes,
        })
    } else if let Some(err_msg) = fn_err {
        Ok(LocalFunctionResult {
            ok: false,
            result: None,
            error: Some(err_msg),
            logs: user_logs,
            duration_ms,
            fuel_used: outcome.fuel_used,
            memory_used_bytes: outcome.memory_used_bytes,
        })
    } else {
        let result_val = fn_out
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
            .unwrap_or(Value::Null);
        Ok(LocalFunctionResult {
            ok: true,
            result: Some(result_val),
            error: None,
            logs: user_logs,
            duration_ms,
            fuel_used: outcome.fuel_used,
            memory_used_bytes: outcome.memory_used_bytes,
        })
    }
}

/// Infers the JSON Schema for a cloud function's first parameter using the Oxc TypeScript AST.
///
/// Returns `Ok(None)` when the first parameter has no type annotation, is typed as `any`/`unknown`/
/// unsupported top-level type, or exceeds the 16 KB serialized schema limit.
pub fn infer_input_schema_from_source(source: &str) -> Result<Option<Value>, CloudError> {
    let allocator = Allocator::default();
    let source_type = SourceType::ts();
    let ret = Parser::new(&allocator, source, source_type).parse();
    let has_export_default = ret
        .program
        .body
        .iter()
        .any(|s| matches!(s, Statement::ExportDefaultDeclaration(_)));
    if !ret.diagnostics.is_empty() && !has_export_default {
        return Ok(None);
    }
    if !ret.diagnostics.is_empty() {
        return Err(CloudError::validation(format!(
            "TypeScript parse error while inferring input schema: {}",
            ret.diagnostics[0]
        )));
    }

    let mut ctx = SchemaInferCtx {
        source,
        type_aliases: HashMap::new(),
        interfaces: HashMap::new(),
        fn_decls: HashMap::new(),
        var_inits: HashMap::new(),
    };

    for stmt in &ret.program.body {
        match stmt {
            Statement::TSTypeAliasDeclaration(ta) => {
                ctx.type_aliases
                    .insert(ta.id.name.as_str(), &ta.type_annotation);
            }
            Statement::TSInterfaceDeclaration(iface) => {
                ctx.interfaces.insert(iface.id.name.as_str(), iface);
            }
            Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    ctx.fn_decls.insert(id.name.as_str(), f);
                }
            }
            Statement::VariableDeclaration(vd) => {
                for decl in &vd.declarations {
                    if let oxc::ast::ast::BindingPattern::BindingIdentifier(id) = &decl.id
                        && let Some(init) = &decl.init
                    {
                        ctx.var_inits.insert(id.name.as_str(), init);
                    }
                }
            }
            Statement::ExportDeclaration(en) => match &en.declaration {
                Declaration::TSTypeAliasDeclaration(ta) => {
                    ctx.type_aliases
                        .insert(ta.id.name.as_str(), &ta.type_annotation);
                }
                Declaration::TSInterfaceDeclaration(iface) => {
                    ctx.interfaces.insert(iface.id.name.as_str(), iface);
                }
                Declaration::FunctionDeclaration(f) => {
                    if let Some(id) = &f.id {
                        ctx.fn_decls.insert(id.name.as_str(), f);
                    }
                }
                Declaration::VariableDeclaration(vd) => {
                    for d in &vd.declarations {
                        if let oxc::ast::ast::BindingPattern::BindingIdentifier(id) = &d.id
                            && let Some(init) = &d.init
                        {
                            ctx.var_inits.insert(id.name.as_str(), init);
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    let first_param_type = ret.program.body.iter().find_map(|stmt| {
        let Statement::ExportDefaultDeclaration(ed) = stmt else {
            return None;
        };
        match &ed.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(f) => f
                .params
                .items
                .first()
                .and_then(|p| p.type_annotation.as_deref()),
            ExportDefaultDeclarationKind::ArrowFunctionExpression(a) => a
                .params
                .items
                .first()
                .and_then(|p| p.type_annotation.as_deref()),
            ExportDefaultDeclarationKind::FunctionExpression(f) => f
                .params
                .items
                .first()
                .and_then(|p| p.type_annotation.as_deref()),
            ExportDefaultDeclarationKind::Identifier(id) => {
                let name = id.name.as_str();
                if let Some(f) = ctx.fn_decls.get(name) {
                    return f
                        .params
                        .items
                        .first()
                        .and_then(|p| p.type_annotation.as_deref());
                }
                if let Some(expr) = ctx.var_inits.get(name) {
                    return match expr.without_parentheses() {
                        Expression::ArrowFunctionExpression(a) => a
                            .params
                            .items
                            .first()
                            .and_then(|p| p.type_annotation.as_deref()),
                        Expression::FunctionExpression(f) => f
                            .params
                            .items
                            .first()
                            .and_then(|p| p.type_annotation.as_deref()),
                        _ => None,
                    };
                }
                None
            }
            _ => None,
        }
    });

    let Some(type_ann) = first_param_type else {
        return Ok(None);
    };
    if is_top_level_unsupported(&type_ann.type_annotation) {
        return Ok(None);
    }

    let mut visiting = HashSet::new();
    let schema = ctx.ts_type_to_schema(&type_ann.type_annotation, &mut visiting, 0);
    if schema.as_object().is_some_and(Map::is_empty) {
        return Ok(None);
    }
    if serde_json::to_string(&schema)
        .map(|s| s.len() > 16_384)
        .unwrap_or(true)
    {
        return Ok(None);
    }
    Ok(Some(schema))
}

const MAX_SCHEMA_DEPTH: usize = 32;

fn is_top_level_unsupported(ty: &TSType<'_>) -> bool {
    match ty {
        TSType::TSParenthesizedType(p) => is_top_level_unsupported(&p.type_annotation),
        TSType::TSAnyKeyword(_)
        | TSType::TSUnknownKeyword(_)
        | TSType::TSConditionalType(_)
        | TSType::TSFunctionType(_)
        | TSType::TSTypeQuery(_)
        | TSType::TSVoidKeyword(_)
        | TSType::TSUndefinedKeyword(_)
        | TSType::TSNeverKeyword(_) => true,
        TSType::TSTypeOperatorType(op) => {
            op.operator != oxc::ast::ast::TSTypeOperatorOperator::Readonly
                || is_top_level_unsupported(&op.type_annotation)
        }
        _ => false,
    }
}

fn json_number_from_f64(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n >= (i64::MIN as f64) && n <= (i64::MAX as f64) {
        Value::Number(serde_json::Number::from(n as i64))
    } else {
        json!(n)
    }
}

fn is_undefined_or_void(ty: &TSType<'_>) -> bool {
    match ty {
        TSType::TSParenthesizedType(p) => is_undefined_or_void(&p.type_annotation),
        TSType::TSUndefinedKeyword(_) | TSType::TSVoidKeyword(_) => true,
        _ => false,
    }
}

fn is_any_or_unknown(ty: &TSType<'_>) -> bool {
    match ty {
        TSType::TSParenthesizedType(p) => is_any_or_unknown(&p.type_annotation),
        TSType::TSAnyKeyword(_) | TSType::TSUnknownKeyword(_) => true,
        _ => false,
    }
}

fn type_contains_undefined_or_void(ty: &TSType<'_>) -> bool {
    match ty {
        TSType::TSParenthesizedType(p) => type_contains_undefined_or_void(&p.type_annotation),
        TSType::TSUndefinedKeyword(_) | TSType::TSVoidKeyword(_) => true,
        TSType::TSUnionType(u) => u.types.iter().any(is_undefined_or_void),
        _ => false,
    }
}

fn extract_literal_string_keys<'a>(
    ty: &'a TSType<'a>,
    ctx: &SchemaInferCtx<'a>,
) -> Option<Vec<String>> {
    match ty {
        TSType::TSParenthesizedType(p) => extract_literal_string_keys(&p.type_annotation, ctx),
        TSType::TSLiteralType(lit) => match &lit.literal {
            TSLiteral::StringLiteral(s) => Some(vec![s.value.as_str()?.to_string()]),
            _ => None,
        },
        TSType::TSUnionType(u) => {
            let mut keys = Vec::new();
            for t in &u.types {
                keys.extend(extract_literal_string_keys(t, ctx)?);
            }
            if keys.is_empty() { None } else { Some(keys) }
        }
        TSType::TSTypeReference(tr) => {
            let TSTypeName::IdentifierReference(id) = &tr.type_name else {
                return None;
            };
            let alias = ctx.type_aliases.get(id.name.as_str())?;
            extract_literal_string_keys(alias, ctx)
        }
        _ => None,
    }
}

struct SchemaInferCtx<'a> {
    source: &'a str,
    type_aliases: HashMap<&'a str, &'a TSType<'a>>,
    interfaces: HashMap<&'a str, &'a TSInterfaceDeclaration<'a>>,
    fn_decls: HashMap<&'a str, &'a oxc::ast::ast::Function<'a>>,
    var_inits: HashMap<&'a str, &'a Expression<'a>>,
}

impl<'a> SchemaInferCtx<'a> {
    fn ts_type_to_schema(
        &self,
        ty: &'a TSType<'a>,
        visiting: &mut HashSet<&'a str>,
        depth: usize,
    ) -> Value {
        if depth > MAX_SCHEMA_DEPTH {
            return json!({});
        }
        match ty {
            TSType::TSStringKeyword(_) => json!({ "type": "string" }),
            TSType::TSNumberKeyword(_) => json!({ "type": "number" }),
            TSType::TSBigIntKeyword(_) => json!({ "type": "integer" }),
            TSType::TSBooleanKeyword(_) => json!({ "type": "boolean" }),
            TSType::TSNullKeyword(_) => json!({ "type": "null" }),
            TSType::TSObjectKeyword(_) => json!({ "type": "object" }),
            TSType::TSAnyKeyword(_)
            | TSType::TSUnknownKeyword(_)
            | TSType::TSVoidKeyword(_)
            | TSType::TSUndefinedKeyword(_) => json!({}),
            TSType::TSParenthesizedType(p) => {
                self.ts_type_to_schema(&p.type_annotation, visiting, depth + 1)
            }
            TSType::TSTypeOperatorType(op)
                if op.operator == oxc::ast::ast::TSTypeOperatorOperator::Readonly =>
            {
                self.ts_type_to_schema(&op.type_annotation, visiting, depth + 1)
            }
            TSType::TSLiteralType(lit) => match &lit.literal {
                TSLiteral::StringLiteral(s) => {
                    json!({ "type": "string", "const": s.value.as_str() })
                }
                TSLiteral::NumericLiteral(n) => {
                    json!({ "type": "number", "const": json_number_from_f64(n.value) })
                }
                TSLiteral::BooleanLiteral(b) => {
                    json!({ "type": "boolean", "const": b.value })
                }
                TSLiteral::UnaryExpression(u) => {
                    if let Expression::NumericLiteral(n) = &u.argument {
                        let v = match u.operator {
                            oxc::ast::ast::UnaryOperator::UnaryNegation => -n.value,
                            _ => n.value,
                        };
                        json!({ "type": "number", "const": json_number_from_f64(v) })
                    } else {
                        json!({})
                    }
                }
                _ => json!({}),
            },
            TSType::TSArrayType(arr) => {
                let item = self.ts_type_to_schema(&arr.element_type, visiting, depth + 1);
                json!({ "type": "array", "items": item })
            }
            TSType::TSTupleType(tup) => {
                let prefix: Vec<Value> = tup
                    .element_types
                    .iter()
                    .map(|el| match el {
                        TSTupleElement::TSNamedTupleMember(named) => {
                            match named.element_type.as_ts_type() {
                                Some(t) => self.ts_type_to_schema(t, visiting, depth + 1),
                                None => json!({}),
                            }
                        }
                        TSTupleElement::TSOptionalType(opt) => {
                            self.ts_type_to_schema(&opt.type_annotation, visiting, depth + 1)
                        }
                        other => match other.as_ts_type() {
                            Some(t) => self.ts_type_to_schema(t, visiting, depth + 1),
                            None => json!({}),
                        },
                    })
                    .collect();
                let len = prefix.len();
                json!({
                    "type": "array",
                    "prefixItems": prefix,
                    "minItems": len,
                    "maxItems": len,
                })
            }
            TSType::TSTypeLiteral(lit) => {
                self.signatures_to_object_schema(&lit.members, visiting, depth + 1)
            }
            TSType::TSUnionType(u) => self.union_to_schema(&u.types, visiting, depth + 1),
            TSType::TSIntersectionType(inter) => {
                let mut schemas = Vec::with_capacity(inter.types.len());
                let mut merged_props = Map::new();
                let mut merged_req: Vec<String> = Vec::new();
                let mut all_objects = !inter.types.is_empty();
                for t in &inter.types {
                    let s = self.ts_type_to_schema(t, visiting, depth + 1);
                    if s.get("type").and_then(Value::as_str) == Some("object") {
                        if let Some(props) = s.get("properties").and_then(Value::as_object) {
                            for (k, v) in props {
                                merged_props.insert(k.clone(), v.clone());
                            }
                        }
                        if let Some(reqs) = s.get("required").and_then(Value::as_array) {
                            for r in reqs {
                                if let Some(rs) = r.as_str()
                                    && !merged_req.iter().any(|x| x == rs)
                                {
                                    merged_req.push(rs.to_string());
                                }
                            }
                        }
                    } else {
                        all_objects = false;
                    }
                    schemas.push(s);
                }
                if all_objects {
                    let mut obj = Map::new();
                    obj.insert("type".to_string(), json!("object"));
                    obj.insert("properties".to_string(), Value::Object(merged_props));
                    if !merged_req.is_empty() {
                        obj.insert("required".to_string(), json!(merged_req));
                    }
                    Value::Object(obj)
                } else if !schemas.is_empty() {
                    json!({ "allOf": schemas })
                } else {
                    json!({})
                }
            }
            TSType::TSTypeReference(tr) => {
                let TSTypeName::IdentifierReference(id) = &tr.type_name else {
                    return json!({});
                };
                let name = id.name.as_str();
                match name {
                    "Date" => json!({ "type": "string", "format": "date-time" }),
                    "Array" | "ReadonlyArray" => {
                        let item = tr
                            .type_arguments
                            .as_ref()
                            .and_then(|args| args.params.first())
                            .map(|t| self.ts_type_to_schema(t, visiting, depth + 1))
                            .unwrap_or_else(|| json!({}));
                        json!({ "type": "array", "items": item })
                    }
                    "Record" => {
                        let key_ty = tr
                            .type_arguments
                            .as_ref()
                            .and_then(|args| args.params.first());
                        let val_schema = tr
                            .type_arguments
                            .as_ref()
                            .and_then(|args| args.params.get(1))
                            .map(|t| self.ts_type_to_schema(t, visiting, depth + 1))
                            .unwrap_or_else(|| json!({}));
                        if let Some(kt) = key_ty
                            && let Some(keys) = extract_literal_string_keys(kt, self)
                        {
                            let mut props = Map::new();
                            let mut req = Vec::with_capacity(keys.len());
                            for k in keys {
                                props.insert(k.clone(), val_schema.clone());
                                req.push(k);
                            }
                            return json!({
                                "type": "object",
                                "properties": props,
                                "required": req,
                            });
                        }
                        json!({ "type": "object", "additionalProperties": val_schema })
                    }
                    "Partial" => {
                        let mut inner = tr
                            .type_arguments
                            .as_ref()
                            .and_then(|args| args.params.first())
                            .map(|t| self.ts_type_to_schema(t, visiting, depth + 1))
                            .unwrap_or_else(|| json!({}));
                        if let Some(obj) = inner.as_object_mut() {
                            obj.remove("required");
                        }
                        inner
                    }
                    "Required" => {
                        let mut inner = tr
                            .type_arguments
                            .as_ref()
                            .and_then(|args| args.params.first())
                            .map(|t| self.ts_type_to_schema(t, visiting, depth + 1))
                            .unwrap_or_else(|| json!({}));
                        if let Some(obj) = inner.as_object_mut()
                            && let Some(props) = obj.get("properties").and_then(Value::as_object)
                        {
                            let req: Vec<Value> =
                                props.keys().map(|k| Value::String(k.clone())).collect();
                            if !req.is_empty() {
                                obj.insert("required".to_string(), Value::Array(req));
                            }
                        }
                        inner
                    }
                    "Readonly" => tr
                        .type_arguments
                        .as_ref()
                        .and_then(|args| args.params.first())
                        .map(|t| self.ts_type_to_schema(t, visiting, depth + 1))
                        .unwrap_or_else(|| json!({})),
                    _ => {
                        if !visiting.insert(name) {
                            return json!({});
                        }
                        let res = if let Some(alias_ty) = self.type_aliases.get(name) {
                            self.ts_type_to_schema(alias_ty, visiting, depth + 1)
                        } else if let Some(iface) = self.interfaces.get(name) {
                            self.interface_to_object_schema(iface, visiting, depth + 1)
                        } else {
                            json!({})
                        };
                        visiting.remove(name);
                        res
                    }
                }
            }
            _ => json!({}),
        }
    }

    fn union_to_schema(
        &self,
        types: &'a [TSType<'a>],
        visiting: &mut HashSet<&'a str>,
        depth: usize,
    ) -> Value {
        if types.iter().any(is_any_or_unknown) {
            return json!({});
        }
        // Strip `undefined` / `void` members (optionality is handled on properties).
        let filtered: Vec<&'a TSType<'a>> =
            types.iter().filter(|t| !is_undefined_or_void(t)).collect();
        if filtered.is_empty() {
            return json!({});
        }
        if filtered.len() == 1 {
            return self.ts_type_to_schema(filtered[0], visiting, depth + 1);
        }

        let has_null = filtered
            .iter()
            .any(|t| matches!(t, TSType::TSNullKeyword(_)));
        let non_null: Vec<&'a TSType<'a>> = filtered
            .iter()
            .copied()
            .filter(|t| !matches!(t, TSType::TSNullKeyword(_)))
            .collect();

        // Check if all non-null members are literals of a single kind (string / number / boolean).
        let mut lit_kind: Option<&'static str> = None;
        let mut all_same_lit = !non_null.is_empty();
        let mut enum_vals: Vec<Value> = Vec::new();
        for t in &filtered {
            match t {
                TSType::TSNullKeyword(_) => {
                    enum_vals.push(Value::Null);
                }
                TSType::TSLiteralType(lit) => match &lit.literal {
                    TSLiteral::StringLiteral(s) => {
                        if lit_kind.is_some_and(|k| k != "string") {
                            all_same_lit = false;
                        }
                        lit_kind = Some("string");
                        enum_vals.push(Value::String(
                            s.value.as_str().unwrap_or_default().to_string(),
                        ));
                    }
                    TSLiteral::NumericLiteral(n) => {
                        if lit_kind.is_some_and(|k| k != "number") {
                            all_same_lit = false;
                        }
                        lit_kind = Some("number");
                        enum_vals.push(json_number_from_f64(n.value));
                    }
                    TSLiteral::BooleanLiteral(b) => {
                        if lit_kind.is_some_and(|k| k != "boolean") {
                            all_same_lit = false;
                        }
                        lit_kind = Some("boolean");
                        enum_vals.push(Value::Bool(b.value));
                    }
                    _ => all_same_lit = false,
                },
                _ => all_same_lit = false,
            }
        }

        if all_same_lit && let Some(kind) = lit_kind {
            if kind == "boolean"
                && !has_null
                && enum_vals.contains(&Value::Bool(true))
                && enum_vals.contains(&Value::Bool(false))
            {
                return json!({ "type": "boolean" });
            }
            let type_val = if has_null {
                json!([kind, "null"])
            } else {
                json!(kind)
            };
            return json!({ "type": type_val, "enum": enum_vals });
        }

        // `T | null` where `T` has a single scalar `type` string (e.g., string, number, Date).
        if has_null && non_null.len() == 1 {
            let mut inner = self.ts_type_to_schema(non_null[0], visiting, depth + 1);
            if let Some(obj) = inner.as_object_mut()
                && let Some(t_str) = obj.get("type").and_then(Value::as_str).map(str::to_string)
            {
                obj.insert("type".to_string(), json!([t_str, "null"]));
                return inner;
            }
        }

        let variants: Vec<Value> = filtered
            .iter()
            .map(|t| self.ts_type_to_schema(t, visiting, depth + 1))
            .collect();
        if variants
            .iter()
            .any(|v| v.as_object().is_some_and(Map::is_empty))
        {
            return json!({});
        }
        json!({ "anyOf": variants })
    }

    fn interface_to_object_schema(
        &self,
        iface: &'a TSInterfaceDeclaration<'a>,
        visiting: &mut HashSet<&'a str>,
        depth: usize,
    ) -> Value {
        let mut props = Map::new();
        let mut required: Vec<String> = Vec::new();
        let mut additional_props: Option<Value> = None;

        for heritage in &iface.extends {
            if let TSTypeName::IdentifierReference(id) = &heritage.type_name {
                let parent_name = id.name.as_str();
                if visiting.insert(parent_name) {
                    let parent_schema = if let Some(parent_iface) = self.interfaces.get(parent_name)
                    {
                        self.interface_to_object_schema(parent_iface, visiting, depth + 1)
                    } else if let Some(parent_alias) = self.type_aliases.get(parent_name) {
                        self.ts_type_to_schema(parent_alias, visiting, depth + 1)
                    } else {
                        json!({})
                    };
                    visiting.remove(parent_name);
                    if let Some(p_props) =
                        parent_schema.get("properties").and_then(Value::as_object)
                    {
                        for (k, v) in p_props {
                            props.insert(k.clone(), v.clone());
                        }
                    }
                    if let Some(p_req) = parent_schema.get("required").and_then(Value::as_array) {
                        for r in p_req {
                            if let Some(rs) = r.as_str()
                                && !required.iter().any(|x| x == rs)
                            {
                                required.push(rs.to_string());
                            }
                        }
                    }
                    if let Some(ap) = parent_schema.get("additionalProperties") {
                        additional_props = Some(ap.clone());
                    }
                }
            }
        }

        let own = self.signatures_to_object_schema(&iface.body.body, visiting, depth + 1);
        if let Some(own_props) = own.get("properties").and_then(Value::as_object) {
            for (k, v) in own_props {
                props.insert(k.clone(), v.clone());
            }
        }
        if let Some(own_req) = own.get("required").and_then(Value::as_array) {
            for r in own_req {
                if let Some(rs) = r.as_str()
                    && !required.iter().any(|x| x == rs)
                {
                    required.push(rs.to_string());
                }
            }
        }
        if let Some(ap) = own.get("additionalProperties") {
            additional_props = Some(ap.clone());
        }

        let mut out = Map::new();
        out.insert("type".to_string(), json!("object"));
        out.insert("properties".to_string(), Value::Object(props));
        if !required.is_empty() {
            out.insert("required".to_string(), json!(required));
        }
        if let Some(ap) = additional_props {
            out.insert("additionalProperties".to_string(), ap);
        }
        Value::Object(out)
    }

    fn signatures_to_object_schema(
        &self,
        members: &'a [TSSignature<'a>],
        visiting: &mut HashSet<&'a str>,
        depth: usize,
    ) -> Value {
        let mut props = Map::new();
        let mut required = Vec::new();
        let mut additional_props: Option<Value> = None;

        for sig in members {
            match sig {
                TSSignature::TSPropertySignature(ps) => {
                    let Some(prop_name) = ps.key.name() else {
                        continue;
                    };
                    let implicit_optional = ps
                        .type_annotation
                        .as_ref()
                        .is_some_and(|ta| type_contains_undefined_or_void(&ta.type_annotation));
                    let mut prop_schema = ps
                        .type_annotation
                        .as_ref()
                        .map(|ta| self.ts_type_to_schema(&ta.type_annotation, visiting, depth + 1))
                        .unwrap_or_else(|| json!({}));
                    if let Some(doc) = extract_leading_jsdoc(self.source, ps.span().start as usize)
                        && let Some(obj) = prop_schema.as_object_mut()
                    {
                        obj.insert("description".to_string(), json!(doc));
                    }
                    let key_str = prop_name.display().to_string();
                    if !ps.optional && !implicit_optional {
                        required.push(key_str.clone());
                    }
                    props.insert(key_str, prop_schema);
                }
                TSSignature::TSIndexSignature(isig) => {
                    additional_props = Some(self.ts_type_to_schema(
                        &isig.type_annotation.type_annotation,
                        visiting,
                        depth + 1,
                    ));
                }
                _ => {}
            }
        }

        let mut out = Map::new();
        out.insert("type".to_string(), json!("object"));
        out.insert("properties".to_string(), Value::Object(props));
        if !required.is_empty() {
            out.insert("required".to_string(), json!(required));
        }
        if let Some(ap) = additional_props {
            out.insert("additionalProperties".to_string(), ap);
        }
        Value::Object(out)
    }
}

/// Extracts a `/** ... */` JSDoc comment immediately preceding `offset` in `source` (capped at 500 chars).
fn extract_leading_jsdoc(source: &str, offset: usize) -> Option<String> {
    let prefix = source.get(..offset)?.trim_end();
    if !prefix.ends_with("*/") {
        return None;
    }
    let start = prefix.rfind("/**")?;
    // Ensure there isn't a closing `*/` between `start` and the final `*/`.
    let inner = &prefix[start + 3..prefix.len() - 2];
    if inner.contains("*/") {
        return None;
    }
    let cleaned: Vec<&str> = inner
        .lines()
        .map(|l| l.trim().trim_start_matches('*').trim())
        .filter(|l| !l.is_empty() && !l.starts_with('@'))
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        let joined = cleaned.join(" ");
        let capped: String = joined.chars().take(500).collect();
        Some(capped)
    }
}

/// Resolves `<name-or-file>` to `(function_name, source_path, CloudFunctionConfig)`.
pub fn resolve_function_target(
    name_or_file: &str,
    manifest_path: Option<&Path>,
) -> Result<(String, PathBuf, CloudFunctionConfig), CloudError> {
    let candidate = PathBuf::from(name_or_file);
    if candidate.is_file() {
        let name = candidate
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("function")
            .to_string();
        return Ok((name, candidate, CloudFunctionConfig::default()));
    }

    let mpath = manifest_path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("slice.toml"));
    let manifest = CloudManifest::from_file(&mpath)?;
    let cfg = manifest
        .functions
        .get(name_or_file)
        .cloned()
        .ok_or_else(|| {
            CloudError::validation(format!(
                "function '{}' not found in '{}' (and no file exists at '{}')",
                name_or_file,
                mpath.display(),
                name_or_file
            ))
        })?;
    let base_dir = mpath.parent().unwrap_or_else(|| Path::new("."));
    let entry_path = base_dir.join(&cfg.entry);
    Ok((name_or_file.to_string(), entry_path, cfg))
}

/// Entrypoint for `slice cloud fn schema <name-or-file> [--manifest path] [--json]`.
pub fn cmd_fn_schema(args: &[String], mode: &OutputMode) -> Result<(), CloudError> {
    let mut target: Option<String> = None;
    let mut manifest_path: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        if let Some(m) = parse_flag_value(args, &mut i, "--manifest")? {
            manifest_path = Some(PathBuf::from(m));
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud fn schema'",
                args[i]
            )));
        } else if target.is_none() {
            target = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud fn schema'",
                args[i]
            )));
        }
        i += 1;
    }

    let target = target.ok_or_else(|| {
        CloudError::usage("usage: slice cloud fn schema <name-or-file> [--manifest path] [--json]")
    })?;
    let (fn_name, entry_path, _) = resolve_function_target(&target, manifest_path.as_deref())?;
    let src = fs::read_to_string(&entry_path).map_err(|e| {
        CloudError::validation(format!("failed to read '{}': {}", entry_path.display(), e))
    })?;
    let schema = infer_input_schema_from_source(&src)?;

    if mode.json {
        mode.write_json(&json!({
            "function": fn_name,
            "entry": entry_path.display().to_string(),
            "schema": schema,
        }))?;
    } else {
        match schema {
            Some(s) => println!("{}", serde_json::to_string_pretty(&s).unwrap()),
            None => println!("null"),
        }
    }
    Ok(())
}

/// Entrypoint for `slice cloud fn invoke <name-or-file> --local [--input '<json>' | --input-file f]`.
pub fn cmd_fn_invoke_local(args: &[String], mode: &OutputMode) -> Result<(), CloudError> {
    let mut target: Option<String> = None;
    let mut input_json: Option<String> = None;
    let mut input_file: Option<PathBuf> = None;
    let mut manifest_path: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        if args[i] == "--local" {
            // already in local mode
        } else if let Some(v) = parse_flag_value(args, &mut i, "--input")? {
            input_json = Some(v);
        } else if let Some(v) = parse_flag_value(args, &mut i, "--input-file")? {
            input_file = Some(PathBuf::from(v));
        } else if let Some(v) = parse_flag_value(args, &mut i, "--manifest")? {
            manifest_path = Some(PathBuf::from(v));
        } else if args[i].starts_with('-') {
            return Err(CloudError::usage(format!(
                "unknown flag '{}' for 'slice cloud fn invoke --local'",
                args[i]
            )));
        } else if target.is_none() {
            target = Some(args[i].clone());
        } else {
            return Err(CloudError::usage(format!(
                "unexpected positional argument '{}' for 'slice cloud fn invoke --local'",
                args[i]
            )));
        }
        i += 1;
    }

    let target = target.ok_or_else(|| {
        CloudError::usage(
            "usage: slice cloud fn invoke <name-or-file> --local [--input '<json>' | --input-file f.json]",
        )
    })?;
    let raw_input = match (input_json, input_file) {
        (Some(_), Some(_)) => {
            return Err(CloudError::usage(
                "specify either --input or --input-file, not both",
            ));
        }
        (Some(s), None) => s,
        (None, Some(p)) => fs::read_to_string(&p).map_err(|e| {
            CloudError::validation(format!(
                "failed to read --input-file '{}': {}",
                p.display(),
                e
            ))
        })?,
        (None, None) => "{}".to_string(),
    };

    let (fn_name, entry_path, cfg) = resolve_function_target(&target, manifest_path.as_deref())?;
    let bundled = bundle_function_entry_to_source(&entry_path)
        .map_err(|e| CloudError::validation(format!("bundle error: {}", e)))?;

    let outcome = invoke_function_local(&bundled, &fn_name, 0, &raw_input, &cfg)?;

    if mode.json {
        mode.write_json(&serde_json::to_value(&outcome).unwrap())?;
    } else {
        for line in &outcome.logs {
            eprintln!("[log] {}", line);
        }
        if outcome.ok {
            println!(
                "{}",
                serde_json::to_string_pretty(&outcome.result.clone().unwrap_or(Value::Null))
                    .unwrap()
            );
            eprintln!(
                "ok ({:.2} ms, fuel: {}, mem: {} B)",
                outcome.duration_ms, outcome.fuel_used, outcome.memory_used_bytes
            );
        } else {
            return Err(CloudError::new(
                "function_error",
                outcome
                    .error
                    .unwrap_or_else(|| "function execution failed".to_string()),
                ExitCode::Unexpected,
            ));
        }
    }

    if !outcome.ok {
        return Err(CloudError::new(
            "function_error",
            outcome
                .error
                .unwrap_or_else(|| "function execution failed".to_string()),
            ExitCode::Unexpected,
        ));
    }
    Ok(())
}
