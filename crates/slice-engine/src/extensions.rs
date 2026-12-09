//! Capability-Gated Host Extensions (`Slice.ext.<name>.<method>`) for Rust Embedders (`#229`).
//!
//! Host applications register [`SliceExtension`] implementations once at startup inside an
//! [`ExtensionRegistry`] (shared cheaply via `Arc` across isolates with zero per-boot JS overhead).
//! Guest code can reach an extension only when explicitly granted via
//! `CapabilityToken::with_extension("<name>")` or method-scoped `with_extension("<name>.<method>")`.
//!
//! Note on checkpoints: host extension calls are external side effects outside the in-memory VFS
//! and `Slice.kv`; `Slice.restore()` does not undo them. Extensions that must not run inside
//! checkpointed regions can set `.with_allow_in_checkpoint(false)` on their [`ExtMethod`] specs.

use rustc_hash::FxHashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Value crossing the host-extension boundary (always copied; no host objects or handles enter the realm).
#[derive(Debug, Clone, PartialEq)]
pub enum ExtValue {
    Json(serde_json::Value),
    Bytes(Vec<u8>),
}

impl ExtValue {
    /// Approximate serialized byte size used for argument/result limit and fuel/memory accounting.
    #[inline]
    pub fn approx_byte_len(&self) -> usize {
        match self {
            Self::Bytes(b) => b.len(),
            Self::Json(v) => serde_json::to_vec(v).map(|buf| buf.len()).unwrap_or(0),
        }
    }
}

/// Error returned by a host extension method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtError {
    Message(String),
    Denied(String),
    Cancelled,
    InvalidArgument(String),
    ResultTooLarge { actual: usize, limit: usize },
}

impl std::fmt::Display for ExtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message(msg) => f.write_str(msg),
            Self::Denied(target) => {
                write!(
                    f,
                    "OCap Violation: lacks extension authority for '{target}'"
                )
            }
            Self::Cancelled => f.write_str("Extension call cancelled"),
            Self::InvalidArgument(msg) => write!(f, "Invalid extension argument: {msg}"),
            Self::ResultTooLarge { actual, limit } => {
                write!(
                    f,
                    "Extension result exceeds maximum size ({actual} > {limit} bytes)"
                )
            }
        }
    }
}

impl std::error::Error for ExtError {}

/// Result returned by synchronous and asynchronous host extension calls.
pub type ExtResult = Result<ExtValue, ExtError>;

/// Boxed future returned by asynchronous host extension methods.
pub type ExtFuture = Pin<Box<dyn Future<Output = ExtResult> + Send + 'static>>;

/// Static descriptor for a single method exposed by a [`SliceExtension`].
#[derive(Debug, Clone, Copy)]
pub struct ExtMethod {
    pub name: &'static str,
    pub is_async: bool,
    pub max_arg_bytes: usize,
    pub max_result_bytes: usize,
    pub base_fuel_cost: u64,
    pub fuel_per_byte: u64,
    pub deterministic: bool,
    pub allow_in_checkpoint: bool,
}

impl ExtMethod {
    /// Creates a synchronous method descriptor with safe default bounds (`256 KiB` arg, `1 MiB` result,
    /// `500` base fuel + `1` fuel/byte, non-deterministic, allowed in checkpointed regions).
    pub const fn sync(name: &'static str) -> Self {
        Self {
            name,
            is_async: false,
            max_arg_bytes: 256 * 1024,
            max_result_bytes: 1024 * 1024,
            base_fuel_cost: 500,
            fuel_per_byte: 1,
            deterministic: false,
            allow_in_checkpoint: true,
        }
    }

    /// Creates an asynchronous method descriptor (returns a JS `Promise` in the guest).
    pub const fn r#async(name: &'static str) -> Self {
        Self {
            name,
            is_async: true,
            max_arg_bytes: 256 * 1024,
            max_result_bytes: 1024 * 1024,
            base_fuel_cost: 500,
            fuel_per_byte: 1,
            deterministic: false,
            allow_in_checkpoint: true,
        }
    }

    pub const fn with_max_arg_bytes(mut self, bytes: usize) -> Self {
        self.max_arg_bytes = bytes;
        self
    }

    pub const fn with_max_result_bytes(mut self, bytes: usize) -> Self {
        self.max_result_bytes = bytes;
        self
    }

    pub const fn with_fuel(mut self, base_fuel_cost: u64, fuel_per_byte: u64) -> Self {
        self.base_fuel_cost = base_fuel_cost;
        self.fuel_per_byte = fuel_per_byte;
        self
    }

    pub const fn with_deterministic(mut self, deterministic: bool) -> Self {
        self.deterministic = deterministic;
        self
    }

    pub const fn with_allow_in_checkpoint(mut self, allow: bool) -> Self {
        self.allow_in_checkpoint = allow;
        self
    }
}

/// Execution context passed to every [`SliceExtension`] invocation.
#[derive(Debug, Clone)]
pub struct ExtCallCtx {
    pub tenant_id: String,
    pub remaining_ms: Option<u64>,
    pub cancel: Arc<AtomicBool>,
}

impl ExtCallCtx {
    /// Returns `true` if the host interrupt handle or wall-clock deadline has cancelled this call.
    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
}

/// Host-implemented extension reachable in guest JS as `Slice.ext.<name>.<method>(arg)`.
pub trait SliceExtension: Send + Sync + 'static {
    /// Namespace name under `Slice.ext` (for example `"store"`, `"fn"`, `"telemetry"`).
    fn name(&self) -> &'static str;

    /// Static list of methods exposed by this extension.
    fn methods(&self) -> &'static [ExtMethod];

    /// Dynamic method descriptor lookup (defaults to searching [`Self::methods`]).
    /// Allows dynamic registries such as [`HostToolSet`] to register runtime tool names
    /// without leaking `'static` strings.
    fn lookup_method(&self, name: &str) -> Option<ExtMethod> {
        self.methods().iter().find(|m| m.name == name).copied()
    }

    /// Dynamic method name listing for `__slice_ext_list_methods` (defaults to [`Self::methods`]).
    fn list_method_names(&self) -> Vec<String> {
        self.methods().iter().map(|m| m.name.to_string()).collect()
    }

    /// Synchronous method handler (invoked when `ExtMethod::is_async == false`).
    fn call(&self, ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtResult {
        let _ = (ctx, method, arg);
        Err(ExtError::Message(
            "synchronous extension call not implemented".to_string(),
        ))
    }

    /// Asynchronous method handler (invoked when `ExtMethod::is_async == true`).
    /// Defaults to wrapping `self.call(...)` in a ready future.
    fn call_async(&self, ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtFuture {
        let res = self.call(ctx, method, arg);
        Box::pin(async move { res })
    }
}

/// Immutable, cheaply-cloneable (`Arc`) registry of host extensions shared across isolates.
#[derive(Clone, Default)]
pub struct ExtensionRegistry {
    extensions: Arc<FxHashMap<String, Arc<dyn SliceExtension>>>,
}

impl std::fmt::Debug for ExtensionRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.extensions.keys().map(String::as_str).collect();
        f.debug_struct("ExtensionRegistry")
            .field("extensions", &names)
            .finish()
    }
}

impl ExtensionRegistry {
    /// Creates an empty extension registry.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a new registry with `ext` registered under `ext.name()`.
    pub fn with(mut self, ext: Arc<dyn SliceExtension>) -> Self {
        self.register(ext);
        self
    }

    /// Inserts or replaces an extension in this registry (copy-on-write if already shared).
    pub fn register(&mut self, ext: Arc<dyn SliceExtension>) {
        let name = ext.name().trim();
        if name.is_empty() || name.contains('.') || name == "*" {
            return;
        }
        Arc::make_mut(&mut self.extensions).insert(name.to_string(), ext);
    }

    /// Looks up a registered extension by namespace name.
    #[inline]
    pub fn get(&self, name: &str) -> Option<&Arc<dyn SliceExtension>> {
        self.extensions.get(name)
    }

    /// Returns the number of registered extensions.
    #[inline]
    pub fn len(&self) -> usize {
        self.extensions.len()
    }

    /// Returns `true` if no extensions are registered.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.extensions.is_empty()
    }
}

/// Thin synchronous byte-slice host extension bridge for 32-bit MCU and embedded wrappers (`#144`).
///
/// Keeps upstream `slice` completely agnostic of hardware peripherals (GPIO, SPI/I2C, Wi-Fi, BLE)
/// while letting embedded hosts expose OCap-gated peripheral ops via [`HostExtensionAdapter`].
pub trait SliceHostExtension: Send + Sync + 'static {
    fn invoke(
        &self,
        target: &str,
        op: u32,
        input: &[u8],
        output: &mut Vec<u8>,
    ) -> Result<u32, String>;
}

const HOST_EXT_ADAPTER_METHODS: &[ExtMethod] = &[ExtMethod::sync("invoke")];

/// Adapts any [`SliceHostExtension`] into a capability-gated [`SliceExtension`] registered under
/// `Slice.ext.<namespace>.invoke({ target, op, data })` or binary `Slice.ext.<namespace>.invoke(u8)`.
pub struct HostExtensionAdapter<H: SliceHostExtension> {
    namespace: &'static str,
    inner: H,
}

impl<H: SliceHostExtension> HostExtensionAdapter<H> {
    pub const fn new(namespace: &'static str, inner: H) -> Self {
        Self { namespace, inner }
    }
}

impl<H: SliceHostExtension> SliceExtension for HostExtensionAdapter<H> {
    fn name(&self) -> &'static str {
        self.namespace
    }

    fn methods(&self) -> &'static [ExtMethod] {
        HOST_EXT_ADAPTER_METHODS
    }

    fn call(&self, _ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtResult {
        if method != "invoke" {
            return Err(ExtError::Denied(format!("{}.{method}", self.namespace)));
        }
        let mut output = Vec::new();
        match arg {
            ExtValue::Bytes(raw) => {
                // Binary framing: first 4 bytes LE op code (or 0 if shorter), rest is payload.
                let (op, payload) = if raw.len() >= 4 {
                    (
                        u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]),
                        &raw[4..],
                    )
                } else {
                    (0u32, raw.as_slice())
                };
                self.inner
                    .invoke(self.namespace, op, payload, &mut output)
                    .map_err(ExtError::Message)?;
                Ok(ExtValue::Bytes(output))
            }
            ExtValue::Json(v) => {
                let target = v
                    .get("target")
                    .and_then(|t| t.as_str())
                    .unwrap_or(self.namespace);
                let op = v.get("op").and_then(|o| o.as_u64()).unwrap_or(0) as u32;
                let input_bytes: Vec<u8> = match v.get("data") {
                    Some(serde_json::Value::String(s)) => s.as_bytes().to_vec(),
                    Some(serde_json::Value::Array(arr)) => arr
                        .iter()
                        .filter_map(|x| x.as_u64().map(|n| n as u8))
                        .collect(),
                    _ => Vec::new(),
                };
                let status = self
                    .inner
                    .invoke(target, op, &input_bytes, &mut output)
                    .map_err(ExtError::Message)?;
                Ok(ExtValue::Json(serde_json::json!({
                    "status": status,
                    "bytes": output,
                })))
            }
        }
    }
}

/// Extension namespace used by [`HostToolSet`] (`Slice.ext.tools.<name>` and top-level `<name>`).
pub const HOST_TOOLS_EXTENSION_NAME: &str = "tools";

/// Returns `true` if `name` is a safe ASCII ECMAScript identifier that can be bound directly onto
/// `globalThis` for AI Code Mode host tools or typed `inputs` without shadowing JS keywords or
/// core runtime globals.
pub fn is_valid_code_mode_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_' || first == b'$') {
        return false;
    }
    if !bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
    {
        return false;
    }
    !matches!(
        name,
        "await"
            | "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "import"
            | "in"
            | "instanceof"
            | "let"
            | "new"
            | "null"
            | "return"
            | "static"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typeof"
            | "undefined"
            | "var"
            | "void"
            | "while"
            | "with"
            | "yield"
            | "eval"
            | "arguments"
            | "globalThis"
            | "Slice"
            | "Object"
            | "Function"
            | "Array"
            | "Promise"
            | "Error"
            | "Reflect"
            | "Proxy"
            | "JSON"
            | "Math"
            | "console"
            | "process"
            | "Buffer"
    )
}

/// Resource and policy configuration for a single JSON host tool registered in [`HostToolSet`].
#[derive(Debug, Clone, Copy)]
pub struct HostToolConfig {
    pub max_arg_bytes: usize,
    pub max_result_bytes: usize,
    pub base_fuel_cost: u64,
    pub fuel_per_byte: u64,
    pub deterministic: bool,
    pub allow_in_checkpoint: bool,
}

impl Default for HostToolConfig {
    fn default() -> Self {
        Self {
            max_arg_bytes: 256 * 1024,
            max_result_bytes: 1024 * 1024,
            base_fuel_cost: 500,
            fuel_per_byte: 1,
            deterministic: false,
            allow_in_checkpoint: true,
        }
    }
}

impl HostToolConfig {
    pub const fn new() -> Self {
        Self {
            max_arg_bytes: 256 * 1024,
            max_result_bytes: 1024 * 1024,
            base_fuel_cost: 500,
            fuel_per_byte: 1,
            deterministic: false,
            allow_in_checkpoint: true,
        }
    }

    pub const fn with_max_arg_bytes(mut self, bytes: usize) -> Self {
        self.max_arg_bytes = bytes;
        self
    }

    pub const fn with_max_result_bytes(mut self, bytes: usize) -> Self {
        self.max_result_bytes = bytes;
        self
    }

    pub const fn with_fuel(mut self, base_fuel_cost: u64, fuel_per_byte: u64) -> Self {
        self.base_fuel_cost = base_fuel_cost;
        self.fuel_per_byte = fuel_per_byte;
        self
    }

    pub const fn with_deterministic(mut self, deterministic: bool) -> Self {
        self.deterministic = deterministic;
        self
    }

    pub const fn with_allow_in_checkpoint(mut self, allow: bool) -> Self {
        self.allow_in_checkpoint = allow;
        self
    }

    #[inline]
    fn to_ext_method(self, is_async: bool) -> ExtMethod {
        ExtMethod {
            name: "",
            is_async,
            max_arg_bytes: self.max_arg_bytes,
            max_result_bytes: self.max_result_bytes,
            base_fuel_cost: self.base_fuel_cost,
            fuel_per_byte: self.fuel_per_byte,
            deterministic: self.deterministic,
            allow_in_checkpoint: self.allow_in_checkpoint,
        }
    }
}

/// Synchronous JSON-in/JSON-out host callback handler.
pub type SyncHostToolFn = Arc<
    dyn Fn(&ExtCallCtx, serde_json::Value) -> Result<serde_json::Value, ExtError>
        + Send
        + Sync
        + 'static,
>;

/// Asynchronous JSON-in/JSON-out host callback handler.
pub type AsyncHostToolFn = Arc<
    dyn Fn(
            &ExtCallCtx,
            serde_json::Value,
        )
            -> Pin<Box<dyn Future<Output = Result<serde_json::Value, ExtError>> + Send + 'static>>
        + Send
        + Sync
        + 'static,
>;

#[derive(Clone)]
enum HostToolEntry {
    Sync {
        config: HostToolConfig,
        handler: SyncHostToolFn,
    },
    Async {
        config: HostToolConfig,
        handler: AsyncHostToolFn,
    },
}

/// High-level ergonomic registry of JSON-in/JSON-out host tool callbacks for AI Code Mode (`#307`).
///
/// Built directly on top of [`SliceExtension`] under the `"tools"` namespace:
/// - Guest code can call registered functions directly as top-level globals (e.g.
///   `lookupOrder({ id: 42 })` or `await fetchCustomer({ id: 7 })`) or via
///   `Slice.ext.tools.<name>(arg)`.
/// - Every invocation passes through Slice's deny-by-default OCap gate (`with_extension("tools")`
///   or `with_extension("tools.<name>")`), deterministic fuel + memory accounting, wall-clock
///   cancellation, and Ring 4 Egress DLP scanning.
#[derive(Clone, Default)]
pub struct HostToolSet {
    tools: FxHashMap<String, HostToolEntry>,
}

impl std::fmt::Debug for HostToolSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut names: Vec<&str> = self.tools.keys().map(String::as_str).collect();
        names.sort_unstable();
        f.debug_struct("HostToolSet")
            .field("tools", &names)
            .finish()
    }
}

impl HostToolSet {
    /// Creates an empty host tool set.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a synchronous JSON host tool with default [`HostToolConfig`] bounds.
    pub fn tool<F>(mut self, name: impl Into<String>, handler: F) -> Self
    where
        F: Fn(&ExtCallCtx, serde_json::Value) -> Result<serde_json::Value, ExtError>
            + Send
            + Sync
            + 'static,
    {
        self.register_tool(name, HostToolConfig::default(), handler);
        self
    }

    /// Registers a synchronous JSON host tool with explicit [`HostToolConfig`] bounds.
    pub fn tool_with_config<F>(
        mut self,
        name: impl Into<String>,
        config: HostToolConfig,
        handler: F,
    ) -> Self
    where
        F: Fn(&ExtCallCtx, serde_json::Value) -> Result<serde_json::Value, ExtError>
            + Send
            + Sync
            + 'static,
    {
        self.register_tool(name, config, handler);
        self
    }

    /// Registers an asynchronous JSON host tool (returns a JS `Promise` in the guest).
    pub fn async_tool<F, Fut>(mut self, name: impl Into<String>, handler: F) -> Self
    where
        F: Fn(&ExtCallCtx, serde_json::Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<serde_json::Value, ExtError>> + Send + 'static,
    {
        self.register_async_tool(name, HostToolConfig::default(), handler);
        self
    }

    /// Registers an asynchronous JSON host tool with explicit [`HostToolConfig`] bounds.
    pub fn async_tool_with_config<F, Fut>(
        mut self,
        name: impl Into<String>,
        config: HostToolConfig,
        handler: F,
    ) -> Self
    where
        F: Fn(&ExtCallCtx, serde_json::Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<serde_json::Value, ExtError>> + Send + 'static,
    {
        self.register_async_tool(name, config, handler);
        self
    }

    /// Inserts or replaces a synchronous JSON host tool in place.
    pub fn register_tool<F>(&mut self, name: impl Into<String>, config: HostToolConfig, handler: F)
    where
        F: Fn(&ExtCallCtx, serde_json::Value) -> Result<serde_json::Value, ExtError>
            + Send
            + Sync
            + 'static,
    {
        let key = name.into();
        if !is_valid_code_mode_identifier(&key) {
            return;
        }
        self.tools.insert(
            key,
            HostToolEntry::Sync {
                config,
                handler: Arc::new(handler),
            },
        );
    }

    /// Inserts or replaces an asynchronous JSON host tool in place.
    pub fn register_async_tool<F, Fut>(
        &mut self,
        name: impl Into<String>,
        config: HostToolConfig,
        handler: F,
    ) where
        F: Fn(&ExtCallCtx, serde_json::Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<serde_json::Value, ExtError>> + Send + 'static,
    {
        let key = name.into();
        if !is_valid_code_mode_identifier(&key) {
            return;
        }
        let wrapped: AsyncHostToolFn = Arc::new(move |ctx, arg| Box::pin(handler(ctx, arg)));
        self.tools.insert(
            key,
            HostToolEntry::Async {
                config,
                handler: wrapped,
            },
        );
    }

    /// Returns a sorted list of registered tool names.
    pub fn tool_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.tools.keys().cloned().collect();
        names.sort_unstable();
        names
    }

    /// Returns `true` if a tool with `name` is registered.
    #[inline]
    pub fn contains(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    /// Returns the number of registered tools.
    #[inline]
    pub fn len(&self) -> usize {
        self.tools.len()
    }

    /// Returns `true` if no tools are registered.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// Consumes this tool set into an [`ExtensionRegistry`] registered under `"tools"`.
    pub fn into_registry(self) -> ExtensionRegistry {
        ExtensionRegistry::new().with(Arc::new(self))
    }
}

fn ext_value_into_json(arg: ExtValue) -> Result<serde_json::Value, ExtError> {
    match arg {
        ExtValue::Json(v) => Ok(v),
        ExtValue::Bytes(bytes) => Ok(serde_json::Value::Array(
            bytes.into_iter().map(serde_json::Value::from).collect(),
        )),
    }
}

impl SliceExtension for HostToolSet {
    fn name(&self) -> &'static str {
        HOST_TOOLS_EXTENSION_NAME
    }

    fn methods(&self) -> &'static [ExtMethod] {
        &[]
    }

    fn lookup_method(&self, name: &str) -> Option<ExtMethod> {
        self.tools.get(name).map(|entry| match entry {
            HostToolEntry::Sync { config, .. } => config.to_ext_method(false),
            HostToolEntry::Async { config, .. } => config.to_ext_method(true),
        })
    }

    fn list_method_names(&self) -> Vec<String> {
        self.tool_names()
    }

    fn call(&self, ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtResult {
        let Some(entry) = self.tools.get(method) else {
            return Err(ExtError::Denied(format!(
                "{HOST_TOOLS_EXTENSION_NAME}.{method}"
            )));
        };
        let json_arg = ext_value_into_json(arg)?;
        match entry {
            HostToolEntry::Sync { handler, .. } => {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handler(ctx, json_arg)
                }));
                match outcome {
                    Ok(Ok(val)) => Ok(ExtValue::Json(val)),
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err(ExtError::Message("host tool execution failed".to_string())),
                }
            }
            HostToolEntry::Async { .. } => Err(ExtError::Message(format!(
                "tool '{method}' is asynchronous and must be awaited"
            ))),
        }
    }

    fn call_async(&self, ctx: &ExtCallCtx, method: &str, arg: ExtValue) -> ExtFuture {
        let Some(entry) = self.tools.get(method) else {
            let target = format!("{HOST_TOOLS_EXTENSION_NAME}.{method}");
            return Box::pin(async move { Err(ExtError::Denied(target)) });
        };
        let json_arg = match ext_value_into_json(arg) {
            Ok(v) => v,
            Err(e) => return Box::pin(async move { Err(e) }),
        };
        match entry {
            HostToolEntry::Async { handler, .. } => {
                let fut = handler(ctx, json_arg);
                Box::pin(async move { fut.await.map(ExtValue::Json) })
            }
            HostToolEntry::Sync { handler, .. } => {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    handler(ctx, json_arg)
                }));
                let res = match outcome {
                    Ok(Ok(val)) => Ok(ExtValue::Json(val)),
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err(ExtError::Message("host tool execution failed".to_string())),
                };
                Box::pin(async move { res })
            }
        }
    }
}
