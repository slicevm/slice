//! Module Graph Bundler, `package.json` `"exports"` / `tsconfig.json` `"paths"` Resolver,
//! and Bundled Source-Map Error Location Translator Subsystem.
//!
//! Organizes the bundler and module resolution pipeline into focused submodules:
//! - [`resolver`]: [`resolve_project_entrypoint`], [`resolve_module_specifier`], `package.json` `"exports"`/`"imports"`, and `tsconfig.json` `"paths"`.
//! - [`graph_bundler`]: [`bundle_entrypoint_with_deps`] multi-pass dependency graph bundler and `.wasm`/`.json` module loaders.
//! - [`source_map`]: [`map_bundled_error_location`], [`map_bundled_stack_trace`], and `compute_source_line_map`.

pub mod graph_bundler;
pub mod resolver;
pub mod source_map;

pub use graph_bundler::{
    bundle_entrypoint_with_deps, bundle_function_entry_to_source, is_contract_export_default_line,
};
pub use resolver::{
    ResolverCacheGuard, resolve_module_specifier, resolve_project_entrypoint, strip_jsonc,
    try_file_with_extensions,
};
pub use source_map::{
    compact_js_for_boa_bytecode, compute_source_line_map, extract_slice_rc_key,
    map_bundled_error_location, map_bundled_error_location_with_offset, map_bundled_stack_trace,
    map_bundled_stack_trace_with_offset, short_source_label,
};
