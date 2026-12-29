//! Purpose:
//! Optional C ABI bridge crate for elephc's runtime `eval()` support.
//! The crate root owns only the public module map and re-exports stable FFI
//! entry points whose implementations live in focused modules.
//!
//! Called from:
//! - Generated EIR backend assembly through `__elephc_eval_*` symbols.
//! - `cargo test -p elephc-magician` for ABI-shape validation.
//!
//! Key details:
//! - No Rust panic or Rust-specific enum crosses the ABI boundary.
//! - Non-test builds execute EvalIR through generated runtime value wrappers.

pub mod abi;
pub mod context;
#[cfg(feature = "curl")]
mod curl_ffi;
pub mod errors;
pub mod eval_ir;
mod eval_php_profile;
mod ffi;

/// Returns requested live and peak bytes for transient reflection context allocations.
/// Child collections and opaque allocations owned by native libraries are excluded.
pub fn transient_reflection_native_usage() -> (usize, usize) {
    ffi::native_catalog::TRANSIENT_CONTEXT_MEMORY.snapshot()
}

pub mod interpreter;
mod json_validate;
mod lexer;
pub mod lower;
mod parse_cache;
pub mod parser;
mod regex_provider;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod repl;
mod mbregex_provider;
pub mod runtime_hooks;
pub mod scope;
pub mod script_cache;
mod strict_php_mode;
mod stream_resources;
mod stream_wrappers;
pub mod value;

pub use interpreter::builtin_metadata;
pub use ffi::*;
pub use regex_provider::__elephc_eval_register_regex_provider;

// The interpreter's key derivations charge `memory_limit` through `elephc-crypto`; this
// crate's own test binary links no compiled runtime, so it defines the host symbols.
#[cfg(test)]
elephc_memory_contract::test_host!();
