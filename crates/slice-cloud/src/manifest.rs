//! Strict `[cloud*]` section parser for `slice.toml` (`CloudManifest`) (#273).
//!
//! Runtime commands (`slice run`, `serve`, `pack`, `test`) keep ignoring `[cloud*]` sections
//! in `slice-sandbox`. Cloud commands parse `[cloud*]` strictly here: unknown keys, duplicate
//! tables/keys, wrong types, and out-of-range values fail with `file:line` diagnostics and exit 7.

use crate::cli::CloudError;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Declarative Slice Cloud configuration parsed from `[cloud*]` sections in `slice.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CloudManifest {
    pub account: Option<String>,
    pub functions: BTreeMap<String, CloudFunctionConfig>,
    pub mcp_servers: BTreeMap<String, CloudMcpServerConfig>,
    #[serde(default)]
    pub secrets: BTreeMap<String, CloudSecretConfig>,
}

/// `[cloud.secrets.<NAME>]` metadata entry (hosts and mode only; never stores secret values).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CloudSecretConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// Default local-execution settings used when `[cloud.functions.<name>]` omits a key
/// (never injected into remote deploy specs; remote deploys omit unset keys so the
/// Slice Cloud service applies plan defaults on create or preserves existing values on update).
pub const DEFAULT_LOCAL_MEMORY_KB: usize = 16_384;
pub const DEFAULT_LOCAL_FUEL: u64 = 25_000_000;
pub const DEFAULT_LOCAL_TIMEOUT_MS: u64 = 5_000;

/// Maximum UTF-8 byte length of a schedule JSON `input` string (16 KB).
pub const MAX_SCHEDULE_INPUT_BYTES: usize = 16 * 1024;
/// Maximum length of a cron expression (100 chars).
pub const MAX_SCHEDULE_CRON_LEN: usize = 100;

/// Single cron schedule entry declared under `[cloud.functions.<name>]` (`schedules = [...]`)
/// or `[cloud.functions.<name>.schedules.<label>]` (#341).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CloudScheduleConfig {
    pub cron: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_after: Option<u32>,
}

/// `[cloud.functions.<name>]` entry.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CloudFunctionConfig {
    pub entry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_kb: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuel: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_in_flight: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_net: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedules: Option<Vec<CloudScheduleConfig>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_inputs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smoke_input: Option<String>,
}

impl CloudFunctionConfig {
    pub fn effective_memory_kb(&self) -> usize {
        self.memory_kb.unwrap_or(DEFAULT_LOCAL_MEMORY_KB)
    }

    pub fn effective_fuel(&self) -> u64 {
        self.fuel.unwrap_or(DEFAULT_LOCAL_FUEL)
    }

    pub fn effective_timeout_ms(&self) -> u64 {
        self.timeout_ms.unwrap_or(DEFAULT_LOCAL_TIMEOUT_MS)
    }

    pub fn effective_allow_net(&self) -> &[String] {
        self.allow_net.as_deref().unwrap_or(&[])
    }

    /// Serializes only explicitly configured function settings for remote plan/apply/deploy
    /// payloads, omitting unset keys so Slice Cloud applies plan defaults or preserves live values.
    pub fn to_settings_json(&self) -> serde_json::Value {
        let mut settings = serde_json::Map::new();
        if let Some(v) = self.memory_kb {
            settings.insert("memoryKb".to_string(), json!(v));
        }
        if let Some(v) = self.fuel {
            settings.insert("fuel".to_string(), json!(v));
        }
        if let Some(v) = self.timeout_ms {
            settings.insert("timeoutMs".to_string(), json!(v));
        }
        if let Some(v) = self.max_in_flight {
            settings.insert("maxInFlight".to_string(), json!(v));
        }
        if let Some(v) = &self.allow_net {
            settings.insert("allowNet".to_string(), json!(v));
        }
        if let Some(v) = &self.secrets {
            settings.insert("secrets".to_string(), json!(v));
        }
        if let Some(v) = self.log_inputs {
            settings.insert("logInputs".to_string(), json!(v));
        }
        serde_json::Value::Object(settings)
    }
}

/// `[cloud.mcp.<name>]` entry.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CloudMcpServerConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_code: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_run_cap: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_inputs: Option<bool>,
    pub tools: BTreeMap<String, CloudMcpToolConfig>,
}

/// `[cloud.mcp.<server>.tools.<tool>]` entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CloudMcpToolConfig {
    pub function: String,
    pub description: Option<String>,
    pub version: Option<u64>,
    pub read_only: bool,
    pub destructive: bool,
    pub rate_per_min: Option<u32>,
}

impl CloudMcpToolConfig {
    fn default_for(tool_name: &str) -> Self {
        Self {
            function: tool_name.to_string(),
            description: None,
            version: None,
            read_only: false,
            destructive: false,
            rate_per_min: None,
        }
    }
}

impl CloudManifest {
    /// Loads and strictly parses `[cloud*]` sections from `path` (typically `slice.toml`).
    pub fn from_file(path: &Path) -> Result<Self, CloudError> {
        let src = fs::read_to_string(path).map_err(|e| {
            CloudError::validation(format!("failed to read '{}': {}", path.display(), e))
        })?;
        let label = path.display().to_string();
        Self::parse_str(&src, &label)
    }

    /// Strictly parses `[cloud*]` sections from a TOML string, ignoring non-cloud sections.
    pub fn parse_str(src: &str, file_label: &str) -> Result<Self, CloudError> {
        let mut manifest = CloudManifest::default();
        let mut active_section: Option<CloudSection> = None;
        let mut seen_sections: BTreeSet<String> = BTreeSet::new();
        let mut seen_keys: BTreeSet<(String, String)> = BTreeSet::new();
        let mut current_section_key = String::new();
        let mut fn_inline_schedules: BTreeSet<String> = BTreeSet::new();
        let mut fn_section_schedules: BTreeMap<String, Vec<(String, CloudScheduleConfig, usize)>> =
            BTreeMap::new();

        let lines: Vec<&str> = src.lines().collect();
        let mut idx = 0usize;

        while idx < lines.len() {
            let line_no = idx + 1;
            let raw = strip_inline_comment(lines[idx]).trim();
            idx += 1;

            if raw.is_empty() {
                continue;
            }

            // Table header `[...]`
            if raw.starts_with('[') && !raw.starts_with("[[") && raw.ends_with(']') {
                let inner = raw[1..raw.len() - 1].trim();
                let segs = parse_table_segments(inner, file_label, line_no)?;
                if segs.first().map(String::as_str) != Some("cloud") {
                    active_section = None;
                    current_section_key.clear();
                    continue;
                }

                let canonical = segs.join(".");
                if !seen_sections.insert(canonical.clone()) {
                    return Err(CloudError::validation(format!(
                        "{}:{}: duplicate table '[{}]'",
                        file_label, line_no, inner
                    )));
                }
                current_section_key = canonical;

                active_section = Some(match segs.len() {
                    1 => CloudSection::Root,
                    3 if segs[1] == "functions" => {
                        validate_slug_name(&segs[2], "function", file_label, line_no)?;
                        manifest.functions.entry(segs[2].clone()).or_default();
                        CloudSection::Function(segs[2].clone())
                    }
                    5 if segs[1] == "functions" && segs[3] == "schedules" => {
                        validate_slug_name(&segs[2], "function", file_label, line_no)?;
                        validate_server_name(&segs[4], file_label, line_no)?;
                        manifest.functions.entry(segs[2].clone()).or_default();
                        let entries = fn_section_schedules.entry(segs[2].clone()).or_default();
                        let sched_idx = entries.len();
                        entries.push((segs[4].clone(), CloudScheduleConfig::default(), line_no));
                        CloudSection::FunctionSchedule(segs[2].clone(), sched_idx)
                    }
                    3 if segs[1] == "mcp" => {
                        validate_server_name(&segs[2], file_label, line_no)?;
                        manifest.mcp_servers.entry(segs[2].clone()).or_default();
                        CloudSection::McpServer(segs[2].clone())
                    }
                    3 if segs[1] == "secrets" => {
                        crate::secrets::validate_secret_name(&segs[2]).map_err(|e| {
                            CloudError::validation(format!(
                                "{}:{}: {}",
                                file_label, line_no, e.message
                            ))
                        })?;
                        manifest.secrets.entry(segs[2].clone()).or_default();
                        CloudSection::Secret(segs[2].clone())
                    }
                    5 if segs[1] == "mcp" && segs[3] == "tools" => {
                        validate_server_name(&segs[2], file_label, line_no)?;
                        validate_slug_name(&segs[4], "tool", file_label, line_no)?;
                        let srv = manifest.mcp_servers.entry(segs[2].clone()).or_default();
                        srv.tools
                            .entry(segs[4].clone())
                            .or_insert_with(|| CloudMcpToolConfig::default_for(&segs[4]));
                        CloudSection::McpTool(segs[2].clone(), segs[4].clone())
                    }
                    _ => {
                        return Err(CloudError::validation(format!(
                            "{}:{}: unsupported cloud table '[{}]'",
                            file_label, line_no, inner
                        )));
                    }
                });
                continue;
            }

            let Some(section) = active_section.as_ref() else {
                continue;
            };

            // Join multi-line array assignments
            let mut joined = raw.to_string();
            let mut depth = bracket_delta_outside_quotes(&joined);
            while depth > 0 && idx < lines.len() {
                let next_clean = strip_inline_comment(lines[idx]).trim();
                idx += 1;
                if !next_clean.is_empty() {
                    joined.push(' ');
                    joined.push_str(next_clean);
                    depth += bracket_delta_outside_quotes(next_clean);
                }
            }
            if depth != 0 {
                return Err(CloudError::validation(format!(
                    "{}:{}: unclosed '[' in array literal",
                    file_label, line_no
                )));
            }

            let Some((raw_key, raw_val)) = joined.split_once('=') else {
                return Err(CloudError::validation(format!(
                    "{}:{}: expected 'key = value' inside '[{}]'",
                    file_label, line_no, current_section_key
                )));
            };
            let key = raw_key.trim();
            let val = raw_val.trim();

            if !seen_keys.insert((current_section_key.clone(), key.to_string())) {
                return Err(CloudError::validation(format!(
                    "{}:{}: duplicate key '{}' in '[{}]'",
                    file_label, line_no, key, current_section_key
                )));
            }

            match section {
                CloudSection::Root => match key {
                    "account" => {
                        let s = parse_string(val, file_label, line_no)?;
                        if s.is_empty() {
                            return Err(CloudError::validation(format!(
                                "{}:{}: 'account' must not be empty",
                                file_label, line_no
                            )));
                        }
                        manifest.account = Some(s);
                    }
                    _ => {
                        return Err(CloudError::validation(format!(
                            "{}:{}: unknown key '{}' in [cloud]",
                            file_label, line_no, key
                        )));
                    }
                },
                CloudSection::Function(fn_name) => {
                    let f = manifest.functions.get_mut(fn_name).unwrap();
                    match key {
                        "entry" => f.entry = parse_string(val, file_label, line_no)?,
                        "description" => {
                            f.description = Some(parse_string(val, file_label, line_no)?)
                        }
                        "memory_kb" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if !(256..=1_048_576).contains(&n) {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'memory_kb' ({}) out of range (256..=1048576)",
                                    file_label, line_no, n
                                )));
                            }
                            f.memory_kb = Some(n as usize);
                        }
                        "fuel" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if !(1_000..=10_000_000_000).contains(&n) {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'fuel' ({}) out of range (1000..=10000000000)",
                                    file_label, line_no, n
                                )));
                            }
                            f.fuel = Some(n);
                        }
                        "timeout_ms" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if !(50..=300_000).contains(&n) {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'timeout_ms' ({}) out of range (50..=300000)",
                                    file_label, line_no, n
                                )));
                            }
                            f.timeout_ms = Some(n);
                        }
                        "max_in_flight" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if !(1..=1024).contains(&n) {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'max_in_flight' ({}) out of range (1..=1024)",
                                    file_label, line_no, n
                                )));
                            }
                            f.max_in_flight = Some(n as u32);
                        }
                        "allow_net" => {
                            f.allow_net = Some(parse_string_array(val, file_label, line_no)?);
                        }
                        "secrets" => {
                            let names = parse_string_array(val, file_label, line_no)?;
                            for sname in &names {
                                crate::secrets::validate_secret_name(sname).map_err(|e| {
                                    CloudError::validation(format!(
                                        "{}:{}: {}",
                                        file_label, line_no, e.message
                                    ))
                                })?;
                            }
                            f.secrets = Some(names);
                        }
                        "schedules" => {
                            let crons = parse_string_array(val, file_label, line_no)?;
                            let mut parsed_scheds = Vec::with_capacity(crons.len());
                            for c in crons {
                                validate_cron_string(&c, file_label, line_no)?;
                                parsed_scheds.push(CloudScheduleConfig {
                                    cron: c,
                                    input: None,
                                    pause_after: None,
                                });
                            }
                            fn_inline_schedules.insert(fn_name.clone());
                            f.schedules = Some(parsed_scheds);
                        }
                        "log_inputs" => f.log_inputs = Some(parse_bool(val, file_label, line_no)?),
                        "smoke_input" => {
                            f.smoke_input = Some(parse_string(val, file_label, line_no)?)
                        }
                        _ => {
                            return Err(CloudError::validation(format!(
                                "{}:{}: unknown key '{}' in [cloud.functions.{}]",
                                file_label, line_no, key, fn_name
                            )));
                        }
                    }
                }
                CloudSection::FunctionSchedule(fn_name, sched_idx) => {
                    let entries = fn_section_schedules.get_mut(fn_name).unwrap();
                    let (label, sched, _) = &mut entries[*sched_idx];
                    match key {
                        "cron" => {
                            let c = parse_string(val, file_label, line_no)?;
                            validate_cron_string(&c, file_label, line_no)?;
                            sched.cron = c;
                        }
                        "input" => {
                            let raw_json = parse_string(val, file_label, line_no)?;
                            if raw_json.len() > MAX_SCHEDULE_INPUT_BYTES {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: schedule 'input' exceeds maximum size of {} bytes",
                                    file_label, line_no, MAX_SCHEDULE_INPUT_BYTES
                                )));
                            }
                            let parsed: serde_json::Value = serde_json::from_str(&raw_json)
                                .map_err(|e| {
                                    CloudError::validation(format!(
                                        "{}:{}: invalid JSON in schedule 'input': {}",
                                        file_label, line_no, e
                                    ))
                                })?;
                            sched.input = Some(parsed);
                        }
                        "pause_after" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if n > 100 {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'pause_after' ({}) out of range (0..=100)",
                                    file_label, line_no, n
                                )));
                            }
                            sched.pause_after = Some(n as u32);
                        }
                        _ => {
                            return Err(CloudError::validation(format!(
                                "{}:{}: unknown key '{}' in [cloud.functions.{}.schedules.{}]",
                                file_label, line_no, key, fn_name, label
                            )));
                        }
                    }
                }
                CloudSection::Secret(secret_name) => {
                    let sec = manifest.secrets.get_mut(secret_name).unwrap();
                    match key {
                        "hosts" => {
                            let hosts = parse_string_array(val, file_label, line_no)?;
                            crate::secrets::validate_secret_hosts(&hosts).map_err(|e| {
                                CloudError::validation(format!(
                                    "{}:{}: {}",
                                    file_label, line_no, e.message
                                ))
                            })?;
                            sec.hosts = Some(hosts);
                        }
                        "mode" => {
                            let raw_mode = parse_string(val, file_label, line_no)?;
                            let valid_mode = crate::secrets::validate_secret_mode(&raw_mode)
                                .map_err(|e| {
                                    CloudError::validation(format!(
                                        "{}:{}: {}",
                                        file_label, line_no, e.message
                                    ))
                                })?;
                            sec.mode = Some(valid_mode.to_string());
                        }
                        "value" => {
                            return Err(CloudError::validation(format!(
                                "{}:{}: secret values must never be stored in slice.toml; run 'slice cloud secrets set {}' instead",
                                file_label, line_no, secret_name
                            )));
                        }
                        _ => {
                            return Err(CloudError::validation(format!(
                                "{}:{}: unknown key '{}' in [cloud.secrets.{}] (only 'hosts' and 'mode' are allowed)",
                                file_label, line_no, key, secret_name
                            )));
                        }
                    }
                }
                CloudSection::McpServer(srv_name) => {
                    let s = manifest.mcp_servers.get_mut(srv_name).unwrap();
                    match key {
                        "description" => {
                            s.description = Some(parse_string(val, file_label, line_no)?)
                        }
                        "code_mode" => s.code_mode = Some(parse_bool(val, file_label, line_no)?),
                        "run_code" => s.run_code = Some(parse_bool(val, file_label, line_no)?),
                        "daily_run_cap" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if n == 0 || n > 10_000_000 {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'daily_run_cap' ({}) out of range (1..=10000000)",
                                    file_label, line_no, n
                                )));
                            }
                            s.daily_run_cap = Some(n);
                        }
                        "log_inputs" => s.log_inputs = Some(parse_bool(val, file_label, line_no)?),
                        _ => {
                            return Err(CloudError::validation(format!(
                                "{}:{}: unknown key '{}' in [cloud.mcp.{}]",
                                file_label, line_no, key, srv_name
                            )));
                        }
                    }
                }
                CloudSection::McpTool(srv_name, tool_name) => {
                    let t = manifest
                        .mcp_servers
                        .get_mut(srv_name)
                        .unwrap()
                        .tools
                        .get_mut(tool_name)
                        .unwrap();
                    match key {
                        "function" => {
                            let fn_ref = parse_string(val, file_label, line_no)?;
                            validate_slug_name(&fn_ref, "function", file_label, line_no)?;
                            t.function = fn_ref;
                        }
                        "description" => {
                            t.description = Some(parse_string(val, file_label, line_no)?)
                        }
                        "version" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if n == 0 {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'version' must be >= 1",
                                    file_label, line_no
                                )));
                            }
                            t.version = Some(n);
                        }
                        "read_only" => t.read_only = parse_bool(val, file_label, line_no)?,
                        "destructive" => t.destructive = parse_bool(val, file_label, line_no)?,
                        "rate_per_min" => {
                            let n = parse_u64(val, file_label, line_no)?;
                            if !(1..=100_000).contains(&n) {
                                return Err(CloudError::validation(format!(
                                    "{}:{}: 'rate_per_min' ({}) out of range (1..=100000)",
                                    file_label, line_no, n
                                )));
                            }
                            t.rate_per_min = Some(n as u32);
                        }
                        _ => {
                            return Err(CloudError::validation(format!(
                                "{}:{}: unknown key '{}' in [cloud.mcp.{}.tools.{}]",
                                file_label, line_no, key, srv_name, tool_name
                            )));
                        }
                    }
                }
            }
        }

        // Cross-field validation: schedule forms must not conflict, and every schedule section must have `cron`.
        for (fn_name, entries) in fn_section_schedules {
            if fn_inline_schedules.contains(&fn_name) {
                return Err(CloudError::validation(format!(
                    "{}: function '{}' cannot use both inline 'schedules = [...]' and '[cloud.functions.{}.schedules.*]' sections",
                    file_label, fn_name, fn_name
                )));
            }
            let mut out = Vec::with_capacity(entries.len());
            for (label, cfg, decl_line) in entries {
                if cfg.cron.trim().is_empty() {
                    return Err(CloudError::validation(format!(
                        "{}:{}: [cloud.functions.{}.schedules.{}] is missing required key 'cron'",
                        file_label, decl_line, fn_name, label
                    )));
                }
                out.push(cfg);
            }
            if let Some(f) = manifest.functions.get_mut(&fn_name) {
                f.schedules = Some(out);
            }
        }

        // Cross-field validation: every function must specify a non-empty `entry`.
        for (name, f) in &manifest.functions {
            if f.entry.trim().is_empty() {
                return Err(CloudError::validation(format!(
                    "{}: [cloud.functions.{}] is missing required key 'entry'",
                    file_label, name
                )));
            }
        }

        Ok(manifest)
    }

    /// Serializes this manifest into the canonical JSON spec consumed by `/v1/manage/plan`
    /// and `/v1/manage/apply` (#275, #276, #294).
    pub fn to_spec(&self, bundle_digests: &BTreeMap<String, String>) -> serde_json::Value {
        self.to_spec_with_schemas(bundle_digests, &BTreeMap::new())
    }

    /// Serializes this manifest with inferred per-function JSON Schemas into the canonical
    /// `/v1/manage/plan` and `/v1/manage/apply` spec (#294).
    pub fn to_spec_with_schemas(
        &self,
        bundle_digests: &BTreeMap<String, String>,
        schemas: &BTreeMap<String, Option<serde_json::Value>>,
    ) -> serde_json::Value {
        let mut fns_map = serde_json::Map::new();
        for (name, f) in &self.functions {
            let mut obj = serde_json::Map::new();
            if let Some(digest) = bundle_digests.get(name) {
                obj.insert("bundleDigest".to_string(), json!(digest));
            }
            if let Some(desc) = &f.description {
                obj.insert("description".to_string(), json!(desc));
            }
            let schema_val = schemas
                .get(name)
                .and_then(|s| s.clone())
                .unwrap_or(serde_json::Value::Null);
            obj.insert("schema".to_string(), schema_val);
            obj.insert("settings".to_string(), f.to_settings_json());
            if let Some(schedules) = &f.schedules {
                let arr: Vec<serde_json::Value> = schedules
                    .iter()
                    .map(|s| {
                        let mut m = serde_json::Map::new();
                        m.insert("cron".to_string(), json!(s.cron));
                        if let Some(ref inp) = s.input {
                            m.insert("input".to_string(), inp.clone());
                        }
                        if let Some(pa) = s.pause_after {
                            m.insert("pauseAfter".to_string(), json!(pa));
                        }
                        serde_json::Value::Object(m)
                    })
                    .collect();
                obj.insert("schedules".to_string(), serde_json::Value::Array(arr));
            }
            fns_map.insert(name.clone(), serde_json::Value::Object(obj));
        }

        let mut mcp_map = serde_json::Map::new();
        for (srv_name, s) in &self.mcp_servers {
            let mut tools_map = serde_json::Map::new();
            for (tool_name, t) in &s.tools {
                let mut t_obj = serde_json::Map::new();
                t_obj.insert("function".to_string(), json!(t.function));
                if let Some(desc) = &t.description {
                    t_obj.insert("description".to_string(), json!(desc));
                }
                if let Some(v) = t.version {
                    t_obj.insert("version".to_string(), json!(v));
                }
                t_obj.insert("readOnly".to_string(), json!(t.read_only));
                t_obj.insert("destructive".to_string(), json!(t.destructive));
                if let Some(rpm) = t.rate_per_min {
                    t_obj.insert("ratePerMin".to_string(), json!(rpm));
                }
                tools_map.insert(tool_name.clone(), serde_json::Value::Object(t_obj));
            }

            let mut s_obj = serde_json::Map::new();
            if let Some(desc) = &s.description {
                s_obj.insert("description".to_string(), json!(desc));
            }
            if let Some(v) = s.code_mode {
                s_obj.insert("codeMode".to_string(), json!(v));
            }
            if let Some(v) = s.run_code {
                s_obj.insert("runCode".to_string(), json!(v));
            }
            if let Some(v) = s.daily_run_cap {
                s_obj.insert("dailyRunCap".to_string(), json!(v));
            }
            if let Some(v) = s.log_inputs {
                s_obj.insert("logInputs".to_string(), json!(v));
            }
            s_obj.insert("tools".to_string(), serde_json::Value::Object(tools_map));
            mcp_map.insert(srv_name.clone(), serde_json::Value::Object(s_obj));
        }

        json!({
            "account": self.account,
            "functions": fns_map,
            "mcpServers": mcp_map,
        })
    }
}

enum CloudSection {
    Root,
    Function(String),
    FunctionSchedule(String, usize),
    Secret(String),
    McpServer(String),
    McpTool(String, String),
}

fn validate_cron_string(cron: &str, file_label: &str, line_no: usize) -> Result<(), CloudError> {
    let trimmed = cron.trim();
    if trimmed.is_empty() {
        return Err(CloudError::validation(format!(
            "{}:{}: schedule 'cron' must not be empty",
            file_label, line_no
        )));
    }
    if trimmed.len() > MAX_SCHEDULE_CRON_LEN {
        return Err(CloudError::validation(format!(
            "{}:{}: schedule 'cron' exceeds maximum length of {} characters",
            file_label, line_no, MAX_SCHEDULE_CRON_LEN
        )));
    }
    Ok(())
}

fn validate_slug_name(
    name: &str,
    kind: &str,
    file_label: &str,
    line_no: usize,
) -> Result<(), CloudError> {
    let bytes = name.as_bytes();
    let ok = !bytes.is_empty()
        && bytes.len() <= 63
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !ok {
        return Err(CloudError::validation(format!(
            "{}:{}: invalid {} name '{}' (must match ^[a-z][a-z0-9_-]{{0,62}}$)",
            file_label, line_no, kind, name
        )));
    }
    Ok(())
}

fn validate_server_name(name: &str, file_label: &str, line_no: usize) -> Result<(), CloudError> {
    let bytes = name.as_bytes();
    let ok = !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..].iter().all(|&b| {
            b.is_ascii_alphanumeric() || b == b' ' || b == b'.' || b == b'_' || b == b'-'
        });
    if !ok {
        return Err(CloudError::validation(format!(
            "{}:{}: invalid MCP server name '{}' (must match ^[A-Za-z0-9][A-Za-z0-9 ._-]{{0,63}}$)",
            file_label, line_no, name
        )));
    }
    Ok(())
}

/// Parses dotted TOML table segments with support for quoted segments like `cloud.mcp."Support desk"`.
fn parse_table_segments(
    inner: &str,
    file_label: &str,
    line_no: usize,
) -> Result<Vec<String>, CloudError> {
    let mut segs = Vec::new();
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '"' || chars[i] == '\'' {
            let quote = chars[i];
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < chars.len() {
                if quote == '"' && chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    s.push(chars[i]);
                    i += 1;
                    continue;
                }
                if chars[i] == quote {
                    closed = true;
                    i += 1;
                    break;
                }
                s.push(chars[i]);
                i += 1;
            }
            if !closed {
                return Err(CloudError::validation(format!(
                    "{}:{}: unclosed quote in table header '[{}]'",
                    file_label, line_no, inner
                )));
            }
            segs.push(s);
        } else {
            let start = i;
            while i < chars.len() && chars[i] != '.' && !chars[i].is_ascii_whitespace() {
                i += 1;
            }
            let seg: String = chars[start..i].iter().collect();
            if seg.is_empty() {
                return Err(CloudError::validation(format!(
                    "{}:{}: empty segment in table header '[{}]'",
                    file_label, line_no, inner
                )));
            }
            segs.push(seg);
        }

        while i < chars.len() && chars[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < chars.len() {
            if chars[i] == '.' {
                i += 1;
            } else {
                return Err(CloudError::validation(format!(
                    "{}:{}: unexpected character '{}' in table header '[{}]'",
                    file_label, line_no, chars[i], inner
                )));
            }
        }
    }
    Ok(segs)
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    for (idx, ch) in line.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if in_double && ch == '\\' {
            escape = true;
            continue;
        }
        if !in_single && ch == '"' {
            in_double = !in_double;
        } else if !in_double && ch == '\'' {
            in_single = !in_single;
        } else if !in_single && !in_double && ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn bracket_delta_outside_quotes(line: &str) -> i32 {
    let mut delta = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    for ch in line.chars() {
        if escape {
            escape = false;
            continue;
        }
        if in_double && ch == '\\' {
            escape = true;
            continue;
        }
        if !in_single && ch == '"' {
            in_double = !in_double;
        } else if !in_double && ch == '\'' {
            in_single = !in_single;
        } else if !in_single && !in_double {
            if ch == '[' {
                delta += 1;
            } else if ch == ']' {
                delta -= 1;
            }
        }
    }
    delta
}

fn parse_string(val: &str, file_label: &str, line_no: usize) -> Result<String, CloudError> {
    if let Some(inner) = val.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else {
                out.push(c);
            }
        }
        return Ok(out);
    }
    if let Some(inner) = val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Ok(inner.to_string());
    }
    Err(CloudError::validation(format!(
        "{}:{}: expected quoted string, got '{}'",
        file_label, line_no, val
    )))
}

fn parse_bool(val: &str, file_label: &str, line_no: usize) -> Result<bool, CloudError> {
    match val {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(CloudError::validation(format!(
            "{}:{}: expected boolean ('true' or 'false'), got '{}'",
            file_label, line_no, val
        ))),
    }
}

fn parse_u64(val: &str, file_label: &str, line_no: usize) -> Result<u64, CloudError> {
    let cleaned: String = val.chars().filter(|&c| c != '_').collect();
    cleaned.parse::<u64>().map_err(|_| {
        CloudError::validation(format!(
            "{}:{}: expected non-negative integer, got '{}'",
            file_label, line_no, val
        ))
    })
}

fn parse_string_array(
    val: &str,
    file_label: &str,
    line_no: usize,
) -> Result<Vec<String>, CloudError> {
    let Some(inner) = val.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Err(CloudError::validation(format!(
            "{}:{}: expected string array '[...]', got '{}'",
            file_label, line_no, val
        )));
    };
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    for ch in trimmed.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        if in_double && ch == '\\' {
            cur.push(ch);
            escape = true;
            continue;
        }
        if !in_single && ch == '"' {
            in_double = !in_double;
            cur.push(ch);
        } else if !in_double && ch == '\'' {
            in_single = !in_single;
            cur.push(ch);
        } else if !in_single && !in_double && ch == ',' {
            let item = cur.trim();
            if !item.is_empty() {
                items.push(parse_string(item, file_label, line_no)?);
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    let last = cur.trim();
    if !last.is_empty() {
        items.push(parse_string(last, file_label, line_no)?);
    }
    Ok(items)
}
