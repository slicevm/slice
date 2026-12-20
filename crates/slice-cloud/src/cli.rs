//! Shared CLI conventions, argument parsing, TTY/color/JSON output, and exit codes for `slice cloud`.

use serde_json::json;
use std::env;
use std::io::{IsTerminal, Write};

/// Documented exit codes shared across every `slice cloud` subcommand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ExitCode {
    /// Operation succeeded.
    Ok = 0,
    /// Unexpected internal error or CLI version upgrade required (HTTP 426).
    Unexpected = 1,
    /// Usage error, unknown flag, or confirmation required in non-interactive mode.
    UsageOrConfirm = 2,
    /// Not logged in, invalid/expired token, missing scope, or account mismatch.
    Auth = 3,
    /// Conflict (stale function version or stale deploy plan).
    Conflict = 4,
    /// Service unavailable or network error after retries.
    Network = 5,
    /// Plan limit or quota exceeded (e.g. HTTP 413 bundle cap or plan limit).
    Quota = 6,
    /// Local validation failed (bundle, manifest, or schema error).
    Validation = 7,
}

impl ExitCode {
    #[inline]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Structured error returned by `slice cloud` commands with a stable machine-readable code
/// and documented process exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudError {
    pub code: String,
    pub message: String,
    pub exit_code: ExitCode,
    pub request_id: Option<String>,
    pub applied: Option<Vec<serde_json::Value>>,
    pub http_status: Option<u16>,
}

impl CloudError {
    pub fn new(code: impl Into<String>, message: impl Into<String>, exit_code: ExitCode) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            exit_code,
            request_id: None,
            applied: None,
            http_status: None,
        }
    }

    pub fn with_request_id(mut self, request_id: Option<String>) -> Self {
        self.request_id = request_id;
        self
    }

    pub fn with_applied(mut self, applied: Option<Vec<serde_json::Value>>) -> Self {
        self.applied = applied;
        self
    }

    pub fn with_http_status(mut self, status: Option<u16>) -> Self {
        self.http_status = status;
        self
    }

    pub fn usage(message: impl Into<String>) -> Self {
        Self::new("usage_error", message, ExitCode::UsageOrConfirm)
    }

    pub fn confirmation_required(action: &str, flag: &str) -> Self {
        Self::new(
            "confirmation_required",
            format!(
                "refusing to {} without confirmation in non-interactive mode; pass {} to confirm",
                action, flag
            ),
            ExitCode::UsageOrConfirm,
        )
    }

    pub fn auth(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(code, message, ExitCode::Auth)
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new("validation_error", message, ExitCode::Validation)
    }

    pub fn formatted_message(&self) -> String {
        match &self.request_id {
            Some(rid) if !rid.is_empty() => format!("{} (request_id: {})", self.message, rid),
            _ => self.message.clone(),
        }
    }

    /// Stable JSON error envelope for `--json` mode: `{"error":{"code":"...","message":"..."}}`.
    pub fn to_json_value(&self) -> serde_json::Value {
        let msg = self.formatted_message();
        let mut root = serde_json::Map::new();
        root.insert(
            "error".to_string(),
            json!({
                "code": self.code,
                "message": msg,
            }),
        );
        if let Some(applied) = &self.applied {
            root.insert(
                "applied".to_string(),
                serde_json::Value::Array(applied.clone()),
            );
        }
        serde_json::Value::Object(root)
    }
}

impl std::fmt::Display for CloudError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.formatted_message())
    }
}

impl std::error::Error for CloudError {}

/// Output, interactivity, and color configuration derived from flags and TTY state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputMode {
    pub json: bool,
    pub yes: bool,
    pub non_interactive: bool,
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    pub stderr_tty: bool,
    pub color: bool,
}

impl OutputMode {
    pub fn detect(json: bool, yes: bool, non_interactive: bool) -> Self {
        let stdin_tty = std::io::stdin().is_terminal();
        let stdout_tty = std::io::stdout().is_terminal();
        let stderr_tty = std::io::stderr().is_terminal();
        let no_color = env::var_os("NO_COLOR").is_some();
        Self::from_parts(
            json,
            yes,
            non_interactive,
            stdin_tty,
            stdout_tty,
            stderr_tty,
            no_color,
        )
    }

    pub fn from_parts(
        json: bool,
        yes: bool,
        non_interactive: bool,
        stdin_tty: bool,
        stdout_tty: bool,
        stderr_tty: bool,
        no_color: bool,
    ) -> Self {
        Self {
            json,
            yes,
            non_interactive,
            stdin_tty,
            stdout_tty,
            stderr_tty,
            color: stderr_tty && !no_color,
        }
    }

    /// Returns `true` only when both stdin and stderr are TTYs and neither `--yes` nor
    /// `--non-interactive` was specified.
    #[inline]
    pub const fn is_interactive(&self) -> bool {
        self.stdin_tty && self.stderr_tty && !self.yes && !self.non_interactive
    }

    /// Guard for destructive actions. Returns `Ok(true)` if `--yes` was passed, `Ok(false)` if
    /// interactive prompting is permitted, or `Err(ExitCode::UsageOrConfirm)` when non-interactive.
    pub fn check_destructive_confirmation(&self, action: &str) -> Result<bool, CloudError> {
        if self.yes {
            return Ok(true);
        }
        if !self.is_interactive() {
            return Err(CloudError::confirmation_required(action, "--yes"));
        }
        Ok(false)
    }

    /// Emits a single JSON document to stdout.
    pub fn write_json(&self, value: &serde_json::Value) -> Result<(), CloudError> {
        let mut out = std::io::stdout().lock();
        serde_json::to_writer(&mut out, value).map_err(|e| {
            CloudError::new("json_encode_error", e.to_string(), ExitCode::Unexpected)
        })?;
        let _ = writeln!(out);
        Ok(())
    }

    /// Emits a structured error: JSON document on stdout when `--json` is active, otherwise
    /// human-readable diagnostic on stderr.
    pub fn emit_error(&self, err: &CloudError) {
        if self.json {
            let _ = self.write_json(&err.to_json_value());
        } else if self.color {
            eprintln!(
                "\x1b[31merror[{}]\x1b[0m: {}",
                err.code,
                err.formatted_message()
            );
        } else {
            eprintln!("error[{}]: {}", err.code, err.formatted_message());
        }
    }
}

/// Global flags parsed across `slice cloud` subcommands.
#[derive(Debug, Clone, Default)]
pub struct GlobalCloudFlags {
    pub json: bool,
    pub yes: bool,
    pub non_interactive: bool,
    pub profile: Option<String>,
    pub help: bool,
}

/// Helper to consume a flag value in either `--flag=value` or `--flag value` form.
pub fn parse_flag_value(
    args: &[String],
    idx: &mut usize,
    flag_name: &str,
) -> Result<Option<String>, CloudError> {
    let arg = &args[*idx];
    if let Some(rest) = arg.strip_prefix(flag_name) {
        if let Some(val) = rest.strip_prefix('=') {
            return Ok(Some(val.to_string()));
        }
        if rest.is_empty() {
            if *idx + 1 >= args.len() {
                return Err(CloudError::usage(format!(
                    "flag '{}' requires a value",
                    flag_name
                )));
            }
            *idx += 1;
            return Ok(Some(args[*idx].clone()));
        }
    }
    Ok(None)
}

/// Parses common flags (`--json`, `--yes`, `--non-interactive`, `--profile`, `--help`/`-h`)
/// and returns the remaining positional/subcommand-specific arguments.
pub fn extract_common_flags(
    args: &[String],
) -> Result<(GlobalCloudFlags, Vec<String>), CloudError> {
    let mut flags = GlobalCloudFlags::default();
    let mut rest = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            rest.extend_from_slice(&args[i + 1..]);
            break;
        }
        match a {
            "--json" => flags.json = true,
            "--yes" | "-y" => flags.yes = true,
            "--non-interactive" => flags.non_interactive = true,
            "--help" | "-h" => flags.help = true,
            _ => {
                if let Some(p) = parse_flag_value(args, &mut i, "--profile")? {
                    if p.is_empty() {
                        return Err(CloudError::usage(
                            "--profile requires a non-empty profile name",
                        ));
                    }
                    flags.profile = Some(p);
                } else {
                    rest.push(args[i].clone());
                }
            }
        }
        i += 1;
    }
    Ok((flags, rest))
}

/// Prints the top-level `slice cloud help` reference to stdout.
pub fn print_cloud_help() {
    println!("Slice Cloud CLI (slicevm.com)");
    println!();
    println!("Usage: slice cloud <command> [options]");
    println!();
    println!("Commands:");
    println!(
        "  signup [--device] [--no-browser]          Create a Slice Cloud account in the browser"
    );
    println!("  login [--device] [--no-browser] [--force] Sign in via browser PKCE or device code");
    println!(
        "  logout [--all]                            Revoke session and remove local credentials"
    );
    println!(
        "  whoami                                    Show active account, plan, profile, and limits"
    );
    println!("  plan [name] [--prune]                     Preview changes without applying them");
    println!(
        "  deploy [name] [--dry-run] [--yes]         Bundle, verify, and publish functions/MCP servers"
    );
    println!(
        "  secrets <list|set|delete>                 Manage encrypted host-scoped cloud secrets"
    );
    println!(
        "  schedules <list|preview>                  List function schedules or preview a cron expression"
    );
    println!("  fn <list|show|versions|rollback|invoke|runs|schema>");
    println!(
        "                                            Manage, inspect, and invoke cloud functions"
    );
    println!("  mcp <list|show|create|update|delete|proxy>");
    println!(
        "                                            Manage hosted MCP servers or run stdio proxy"
    );
    println!("  keys <list|create|revoke>                 Manage scoped Slice Cloud API keys");
    println!(
        "  help [command]                            Show help for slice cloud or a subcommand"
    );
    println!();
    println!("Global Flags:");
    println!("  --json                  Emit a single machine-readable JSON document on stdout");
    println!("  --yes, -y               Confirm destructive actions without prompting");
    println!(
        "  --non-interactive       Disable interactive prompts (fail with exit 2 if confirmation needed)"
    );
    println!("  --profile <name>        Use a named credential profile (overrides SLICE_PROFILE)");
    println!("  -h, --help              Show help text");
    println!();
    println!("Environment Variables:");
    println!("  SLICE_API_KEY           Deploy/invoke API key (bypasses credential store)");
    println!("  SLICE_API_URL           Control-plane base URL (default: https://api.slicevm.com)");
    println!("  SLICE_CONFIG_DIR        Override config/credentials directory");
    println!("  SLICE_PROFILE           Default credential profile name");
    println!(
        "  SLICE_TRACE=cloud       Log redacted control-plane HTTP method/URL/status/timing/request-id"
    );
    println!("  HTTPS_PROXY / NO_PROXY  Outbound HTTPS proxy configuration");
    println!("  SSL_CERT_FILE           Additional PEM CA bundle for corporate TLS inspection");
    println!("  NO_COLOR                Disable ANSI colors on stderr");
    println!();
    println!("Exit Codes:");
    println!(
        "  0 ok | 1 unexpected/upgrade | 2 usage/confirm | 3 auth | 4 conflict | 5 network | 6 quota | 7 validation"
    );
}

fn print_subcommand_help(cmd: &str) -> Result<(), CloudError> {
    match cmd {
        "signup" | "login" | "logout" | "whoami" | "plan" | "deploy" | "fn" | "mcp" | "keys"
        | "secrets" | "schedules" => {
            println!("Usage: slice cloud {} [options]", cmd);
            println!();
            print_cloud_help();
            Ok(())
        }
        other => Err(CloudError::usage(format!(
            "unknown slice cloud subcommand '{}'; run 'slice cloud help' for available commands",
            other
        ))),
    }
}

/// Entrypoint invoked by `slice-cli` for `slice cloud <args...>`.
/// Returns the documented exit code (`0..7`).
pub fn main(args: &[String]) -> i32 {
    if args.is_empty() {
        print_cloud_help();
        return ExitCode::Ok.as_i32();
    }

    let (flags, rest) = match extract_common_flags(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            let mode = OutputMode::detect(args.iter().any(|a| a == "--json"), false, false);
            mode.emit_error(&err);
            return err.exit_code.as_i32();
        }
    };

    let mode = OutputMode::detect(flags.json, flags.yes, flags.non_interactive);

    if rest.is_empty() {
        if flags.help {
            print_cloud_help();
            return ExitCode::Ok.as_i32();
        }
        let err = CloudError::usage("missing slice cloud subcommand; run 'slice cloud help'");
        mode.emit_error(&err);
        return err.exit_code.as_i32();
    }

    let subcmd = rest[0].as_str();
    if subcmd == "help" {
        if let Some(target) = rest.get(1) {
            if let Err(err) = print_subcommand_help(target) {
                mode.emit_error(&err);
                return err.exit_code.as_i32();
            }
            return ExitCode::Ok.as_i32();
        }
        print_cloud_help();
        return ExitCode::Ok.as_i32();
    }

    if flags.help {
        if let Err(err) = print_subcommand_help(subcmd) {
            mode.emit_error(&err);
            return err.exit_code.as_i32();
        }
        return ExitCode::Ok.as_i32();
    }

    let res: Result<(), CloudError> = match subcmd {
        "signup" => crate::auth::cmd_login_or_signup(&rest[1..], &flags, &mode, true),
        "login" => crate::auth::cmd_login_or_signup(&rest[1..], &flags, &mode, false),
        "logout" => crate::auth::cmd_logout(&rest[1..], &flags, &mode),
        "whoami" => crate::auth::cmd_whoami(&rest[1..], &flags, &mode),
        "plan" => crate::deploy::cmd_plan(&rest[1..], &flags, &mode),
        "deploy" => crate::deploy::cmd_deploy(&rest[1..], &flags, &mode),
        "fn" => crate::deploy::cmd_fn(&rest[1..], &flags, &mode),
        "mcp" => crate::mcp::cmd_mcp(&rest[1..], &flags, &mode),
        "keys" => crate::keys::cmd_keys(&rest[1..], &flags, &mode),
        "secrets" => crate::secrets::cmd_secrets(&rest[1..], &flags, &mode),
        "schedules" => crate::schedules::cmd_schedules(&rest[1..], &flags, &mode),
        other => Err(CloudError::usage(format!(
            "unknown slice cloud subcommand '{}'; run 'slice cloud help' for available commands",
            other
        ))),
    };

    match res {
        Ok(()) => ExitCode::Ok.as_i32(),
        Err(err) => {
            mode.emit_error(&err);
            err.exit_code.as_i32()
        }
    }
}
