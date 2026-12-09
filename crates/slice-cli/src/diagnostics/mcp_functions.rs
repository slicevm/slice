//! Local MCP parity for `[cloud.functions.*]` and `[cloud.mcp.*]` (`slice mcp --functions`, #277).

use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use slice_cas::bundle_function_entry_to_source;
use slice_cloud::function::{infer_input_schema_from_source, invoke_function_local};
use slice_cloud::manifest::{CloudFunctionConfig, CloudManifest};
use slice_engine::SliceIsolate;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub(crate) struct LocalMcpTool {
    pub tool_name: String,
    pub fn_name: String,
    pub description: String,
    pub read_only: bool,
    pub destructive: bool,
    pub input_schema: Option<Value>,
    pub cfg: CloudFunctionConfig,
    pub entry_path: PathBuf,
    pub bundled_source: String,
    pub last_mtime: Option<SystemTime>,
}

/// Registry of local cloud functions exposed as MCP tools.
pub(crate) struct LocalMcpFunctionsRegistry {
    manifest_path: PathBuf,
    server_name: Option<String>,
    pub tools: BTreeMap<String, LocalMcpTool>,
    pub functions_only: bool,
    pub watch: bool,
    manifest_mtime: Option<SystemTime>,
}

impl LocalMcpFunctionsRegistry {
    pub(crate) fn load(
        manifest_path: &Path,
        server_name: Option<&str>,
        functions_only: bool,
        watch: bool,
    ) -> Result<Self> {
        let mut reg = Self {
            manifest_path: manifest_path.to_path_buf(),
            server_name: server_name.map(str::to_string),
            tools: BTreeMap::new(),
            functions_only,
            watch,
            manifest_mtime: file_mtime(manifest_path),
        };
        reg.rebuild_tools()?;
        Ok(reg)
    }

    /// Checks manifest and entry file timestamps and rebuilds tools if anything changed.
    /// Returns `Ok(true)` when the tool list or any bundle was updated.
    pub(crate) fn reload_if_changed(&mut self) -> Result<bool> {
        let cur_manifest_mtime = file_mtime(&self.manifest_path);
        let mut changed = cur_manifest_mtime != self.manifest_mtime;
        if !changed {
            for tool in self.tools.values() {
                if file_mtime(&tool.entry_path) != tool.last_mtime {
                    changed = true;
                    break;
                }
            }
        }
        if changed {
            self.manifest_mtime = cur_manifest_mtime;
            self.rebuild_tools()?;
        }
        Ok(changed)
    }

    fn rebuild_tools(&mut self) -> Result<()> {
        let manifest = CloudManifest::from_file(&self.manifest_path).map_err(|e| {
            anyhow::anyhow!("failed to parse '{}': {}", self.manifest_path.display(), e)
        })?;
        let base_dir = self
            .manifest_path
            .parent()
            .unwrap_or_else(|| Path::new("."));

        let mut new_tools = BTreeMap::new();

        if let Some(srv_name) = &self.server_name {
            let srv = manifest.mcp_servers.get(srv_name).ok_or_else(|| {
                anyhow::anyhow!(
                    "MCP server '{}' not declared under [cloud.mcp.*] in '{}'",
                    srv_name,
                    self.manifest_path.display()
                )
            })?;
            for (tool_name, tool_cfg) in &srv.tools {
                let fn_cfg = manifest.functions.get(&tool_cfg.function).ok_or_else(|| {
                    anyhow::anyhow!(
                        "tool '{}' references undeclared function '{}'",
                        tool_name,
                        tool_cfg.function
                    )
                })?;
                let entry_path = base_dir.join(&fn_cfg.entry);
                let raw = fs::read_to_string(&entry_path).map_err(|e| {
                    anyhow::anyhow!("failed to read '{}': {}", entry_path.display(), e)
                })?;
                let schema = infer_input_schema_from_source(&raw).map_err(|e| {
                    anyhow::anyhow!("schema inference failed for '{}': {}", tool_name, e)
                })?;
                let bundled = bundle_function_entry_to_source(&entry_path)?;
                let desc = tool_cfg
                    .description
                    .clone()
                    .or_else(|| fn_cfg.description.clone())
                    .unwrap_or_else(|| {
                        format!("Run local Slice Cloud function '{}'", tool_cfg.function)
                    });

                new_tools.insert(
                    tool_name.clone(),
                    LocalMcpTool {
                        tool_name: tool_name.clone(),
                        fn_name: tool_cfg.function.clone(),
                        description: desc,
                        read_only: tool_cfg.read_only,
                        destructive: tool_cfg.destructive,
                        input_schema: schema,
                        cfg: fn_cfg.clone(),
                        last_mtime: file_mtime(&entry_path),
                        entry_path,
                        bundled_source: bundled,
                    },
                );
            }
        } else {
            if manifest.functions.is_empty() {
                bail!(
                    "no [cloud.functions.*] declared in '{}'",
                    self.manifest_path.display()
                );
            }
            for (fn_name, fn_cfg) in &manifest.functions {
                let entry_path = base_dir.join(&fn_cfg.entry);
                let raw = fs::read_to_string(&entry_path).map_err(|e| {
                    anyhow::anyhow!("failed to read '{}': {}", entry_path.display(), e)
                })?;
                let schema = infer_input_schema_from_source(&raw).map_err(|e| {
                    anyhow::anyhow!("schema inference failed for '{}': {}", fn_name, e)
                })?;
                let bundled = bundle_function_entry_to_source(&entry_path)?;
                let desc = fn_cfg
                    .description
                    .clone()
                    .unwrap_or_else(|| format!("Run local Slice Cloud function '{}'", fn_name));

                new_tools.insert(
                    fn_name.clone(),
                    LocalMcpTool {
                        tool_name: fn_name.clone(),
                        fn_name: fn_name.clone(),
                        description: desc,
                        read_only: false,
                        destructive: false,
                        input_schema: schema,
                        cfg: fn_cfg.clone(),
                        last_mtime: file_mtime(&entry_path),
                        entry_path,
                        bundled_source: bundled,
                    },
                );
            }
        }

        self.tools = new_tools;
        Ok(())
    }

    /// Returns MCP `tools/list` descriptors for every registered local cloud function tool.
    pub(crate) fn mcp_tool_descriptors(&self) -> Vec<Value> {
        self.tools
            .values()
            .map(|t| {
                let mut obj = Map::new();
                obj.insert("name".to_string(), json!(t.tool_name));
                obj.insert("description".to_string(), json!(t.description));
                obj.insert(
                    "inputSchema".to_string(),
                    t.input_schema
                        .clone()
                        .unwrap_or_else(|| json!({ "type": "object" })),
                );
                if t.read_only || t.destructive {
                    obj.insert(
                        "annotations".to_string(),
                        json!({
                            "readOnlyHint": t.read_only,
                            "destructiveHint": t.destructive,
                        }),
                    );
                }
                Value::Object(obj)
            })
            .collect()
    }

    /// Invokes a registered local cloud function tool in a fresh isolated `SliceIsolate`,
    /// validating input against the inferred schema and attenuating limits by the CLI grants.
    pub(crate) fn call_tool(
        &self,
        tool_name: &str,
        arguments: &Value,
        cli_isolate: &SliceIsolate,
    ) -> Option<Value> {
        let tool = self.tools.get(tool_name)?;

        if let Some(schema) = &tool.input_schema
            && let Err(msg) = validate_input_against_schema(arguments, schema)
        {
            return Some(json!({
                "content": [{
                    "type": "text",
                    "text": format!("Input schema validation failed: {}", msg)
                }],
                "isError": true
            }));
        }

        // Attenuate function manifest limits by the CLI session ceilings (never widen).
        let cli_fuel = cli_isolate.compartment.fuel_limit;
        let cli_mem_kb = (cli_isolate.compartment.memory_limit_bytes / 1024).max(1);
        let cli_timeout = cli_isolate.max_wall_clock_ms.unwrap_or(u64::MAX);
        let cli_net = &cli_isolate.compartment.capabilities.allowed_net_hosts;

        let mut attenuated = tool.cfg.clone();
        let eff_fuel = attenuated.effective_fuel();
        attenuated.fuel = Some(if cli_fuel > 0 {
            eff_fuel.min(cli_fuel)
        } else {
            eff_fuel
        });
        attenuated.memory_kb = Some(attenuated.effective_memory_kb().min(cli_mem_kb));
        attenuated.timeout_ms = Some(attenuated.effective_timeout_ms().min(cli_timeout));
        let filtered_net: Vec<String> = attenuated
            .effective_allow_net()
            .iter()
            .filter(|host| cli_net.contains(*host) || cli_net.contains("*"))
            .cloned()
            .collect();
        attenuated.allow_net = Some(filtered_net);

        let input_json = serde_json::to_string(arguments).unwrap_or_else(|_| "{}".to_string());
        match invoke_function_local(
            &tool.bundled_source,
            &tool.fn_name,
            0,
            &input_json,
            &attenuated,
        ) {
            Ok(res) if res.ok => {
                let text = serde_json::to_string(&res.result.unwrap_or(Value::Null))
                    .unwrap_or_else(|_| "null".to_string());
                Some(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                }))
            }
            Ok(res) => {
                let err_text = res
                    .error
                    .unwrap_or_else(|| "function execution failed".to_string());
                Some(json!({
                    "content": [{ "type": "text", "text": err_text }],
                    "isError": true
                }))
            }
            Err(err) => Some(json!({
                "content": [{ "type": "text", "text": err.to_string() }],
                "isError": true
            })),
        }
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

/// Validates a JSON value against a JSON Schema subset emitted by `infer_input_schema_from_source`.
pub(crate) fn validate_input_against_schema(val: &Value, schema: &Value) -> Result<(), String> {
    let Some(obj) = schema.as_object() else {
        return Ok(());
    };
    if obj.is_empty() {
        return Ok(());
    }

    if let Some(enum_vals) = obj.get("enum").and_then(Value::as_array) {
        if !enum_vals.iter().any(|e| e == val) {
            return Err(format!("value {} is not one of allowed enum values", val));
        }
        return Ok(());
    }

    if let Some(any_of) = obj.get("anyOf").and_then(Value::as_array) {
        if any_of
            .iter()
            .any(|sub| validate_input_against_schema(val, sub).is_ok())
        {
            return Ok(());
        }
        return Err(format!(
            "value {} did not match any allowed union variant",
            val
        ));
    }

    if let Some(ty) = obj.get("type").and_then(Value::as_str) {
        match ty {
            "string" if !val.is_string() => return Err(format!("expected string, got {}", val)),
            "number" if !val.is_number() => return Err(format!("expected number, got {}", val)),
            "boolean" if !val.is_boolean() => return Err(format!("expected boolean, got {}", val)),
            "null" if !val.is_null() => return Err(format!("expected null, got {}", val)),
            "array" => {
                let Some(arr) = val.as_array() else {
                    return Err(format!("expected array, got {}", val));
                };
                if let Some(min) = obj.get("minItems").and_then(Value::as_u64)
                    && (arr.len() as u64) < min
                {
                    return Err(format!(
                        "expected at least {} items, got {}",
                        min,
                        arr.len()
                    ));
                }
                if let Some(max) = obj.get("maxItems").and_then(Value::as_u64)
                    && (arr.len() as u64) > max
                {
                    return Err(format!("expected at most {} items, got {}", max, arr.len()));
                }
                if let Some(prefix) = obj.get("prefixItems").and_then(Value::as_array) {
                    for (idx, sub_schema) in prefix.iter().enumerate() {
                        if let Some(item) = arr.get(idx) {
                            validate_input_against_schema(item, sub_schema)
                                .map_err(|e| format!("[{}]: {}", idx, e))?;
                        }
                    }
                } else if let Some(item_schema) = obj.get("items") {
                    for (idx, item) in arr.iter().enumerate() {
                        validate_input_against_schema(item, item_schema)
                            .map_err(|e| format!("[{}]: {}", idx, e))?;
                    }
                }
            }
            "object" => {
                let Some(map) = val.as_object() else {
                    return Err(format!("expected object, got {}", val));
                };
                if let Some(req) = obj.get("required").and_then(Value::as_array) {
                    for key_val in req {
                        if let Some(k) = key_val.as_str()
                            && !map.contains_key(k)
                        {
                            return Err(format!("missing required property '{}'", k));
                        }
                    }
                }
                if let Some(props) = obj.get("properties").and_then(Value::as_object) {
                    for (k, prop_schema) in props {
                        if let Some(v) = map.get(k) {
                            validate_input_against_schema(v, prop_schema)
                                .map_err(|e| format!("property '{}': {}", k, e))?;
                        }
                    }
                }
                if let Some(add_schema) = obj.get("additionalProperties")
                    && add_schema.is_object()
                {
                    let known = obj.get("properties").and_then(Value::as_object);
                    for (k, v) in map {
                        if known.is_none_or(|p| !p.contains_key(k)) {
                            validate_input_against_schema(v, add_schema)
                                .map_err(|e| format!("property '{}': {}", k, e))?;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    Ok(())
}
