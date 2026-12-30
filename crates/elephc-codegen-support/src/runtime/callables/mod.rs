//! Purpose:
//! Wires callable-introspection runtime helpers used by type builtins.
//! Keeps the helper surface narrow while data tables live in runtime/data.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Helpers must match callable metadata tables for builtin functions, user functions, and class methods.

pub mod closure_bind;
pub mod closure_copy;
pub mod function_exists;
pub mod is_callable;
pub mod descriptor_release;
pub mod invoke_owned_args;
pub mod invoker_exit;
pub mod named_parameter_errors;

pub use invoker_exit::{
    emit_invoker_exits, invoker_exit_arg_regs, INVOKER_EXIT_ESCAPE, INVOKER_EXIT_MAX_OWNERS,
    INVOKER_EXIT_NORMAL,
};
pub use closure_bind::emit_closure_bind;
pub use closure_copy::{emit_callable_closure_copy, emit_callable_closure_from_owned};
pub use descriptor_release::emit_callable_descriptor_release;
pub use function_exists::emit_function_exists_lookup;
pub use is_callable::emit_is_callable_runtime;
pub use invoke_owned_args::emit_callable_invoke_owned_args;
pub use named_parameter_errors::{
    emit_throw_named_parameter_overwrite, emit_throw_positional_after_named,
    emit_throw_unknown_named_parameter,
};
