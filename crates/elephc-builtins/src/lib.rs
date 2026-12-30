//! Purpose:
//! Single source of truth for PHP builtin functions: each builtin is declared
//! once via `builtin!` and collected through `inventory` into a lazy registry
//! that drives the catalog, signatures, type-check, lowering dispatch, and docs.
//!
//! Called from:
//! - Checker, optimizer, EIR lowering, callable wrappers, and `gen_builtins`.
//!
//! Key details:
//! - Homes live under `<area>/<name>.rs` and select backend-neutral EIR semantics.
//! - Backend dispatch consumes typed runtime targets and never PHP function names.

#[macro_use]
mod macros;
pub mod semantics;
pub mod spec;
pub mod registry;
pub mod docs;
pub mod checker_builtins;

#[doc(hidden)]
pub use elephc_ir as ir;
pub mod convert;
mod requirements;
mod array;
mod callables;
mod curl;
mod intl;
mod io;
pub mod mbstring;
mod mbstring_callback;
mod string;
mod math;
pub mod gmp;
pub mod sodium;
mod spl;
mod pointers;
pub mod proc;
pub mod system;
pub use system::preg_match::{
    capture_output_type as preg_capture_output_type,
    is_capture_matrix as is_preg_capture_matrix,
    passes_parameter_from as preg_passes_parameter_from,
    preg_match_uses_boxed_capture,
    uses_extended_capture as preg_match_uses_extended_capture,
};
pub mod stream_urls;
mod types;
pub mod xml;

/// Answers the `call_user_func*()` builtin whose callback and argument handling the builtin
/// `key` (a canonical lowercase name) shares, or `key` itself. `forward_static_call()` and
/// `forward_static_call_array()` take, check and call their callback like `call_user_func()`
/// and `call_user_func_array()`; only the late-static-binding class of a static method differs.
pub fn call_user_func_equivalent(key: &str) -> &str {
    match key {
        "forward_static_call" => "call_user_func",
        "forward_static_call_array" => "call_user_func_array",
        _ => key,
    }
}

#[cfg(test)]
#[ctor::ctor]
fn install_test_hook_stubs() {
    elephc_core::hooks::install_prelude_hooks::set(|| ());
}
