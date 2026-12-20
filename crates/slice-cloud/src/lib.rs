//! `slice-cloud`: Host-side Slice Cloud (`slicevm.com`) control-plane CLI library.
//!
//! Architecture & Invariants:
//! - Zero cost for non-`slice cloud` commands: no global constructors, no background threads,
//!   and no filesystem/env reads until `slice_cloud::main` is invoked.
//! - Separate from the guest outbound network stack (`slice-engine/src/net/outbound_http/`):
//!   uses the workspace's existing `rustls` + `ring` + `webpki-roots` stack directly.
//! - Secrets are never printed (except newly created API keys once on stdout) and are redacted
//!   from all trace/debug output.

#![deny(unsafe_code)]
#![deny(unsafe_op_in_unsafe_fn)]
#![deny(clippy::undocumented_unsafe_blocks)]

pub mod auth;
pub mod cli;
pub mod credentials;
pub mod deploy;
pub mod function;
pub mod http;
pub mod keys;
pub mod manifest;
pub mod mcp;
pub mod schedules;
pub mod secrets;
pub mod upgrade;

pub use cli::{CloudError, ExitCode, OutputMode, main};
