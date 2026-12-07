pub(crate) mod doctor_and_bench;
pub(crate) mod mcp;
#[cfg(feature = "cloud")]
pub(crate) mod mcp_functions;
pub(crate) mod repl;

pub(crate) use doctor_and_bench::{cmd_doctor, cmd_microvm_bench, cmd_verify_security};
#[cfg(test)]
pub(crate) use doctor_and_bench::{
    measure_current_process_rss_kb, run_security_containment_checks,
};
pub(crate) use mcp::cmd_mcp;
#[cfg(test)]
pub(crate) use mcp::{MAX_MCP_LINE_BYTES, handle_mcp_jsonrpc_line};
pub(crate) use repl::cmd_repl;
