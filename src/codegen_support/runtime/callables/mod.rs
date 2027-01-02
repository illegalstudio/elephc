//! Purpose:
//! Wires callable-introspection runtime helpers used by type builtins.
//! Keeps the helper surface narrow while data tables live in runtime/data.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Helpers must match callable metadata tables for builtin functions, user functions, and class methods.

mod closure_bind;
mod closure_copy;
mod function_exists;
mod is_callable;
mod method_visibility;
mod descriptor_release;
mod invoke_owned_args;
mod invoker_exit;
mod named_parameter_errors;

pub(crate) use invoker_exit::{
    emit_invoker_exits, invoker_exit_arg_regs, INVOKER_EXIT_ESCAPE, INVOKER_EXIT_MAX_OWNERS,
    INVOKER_EXIT_NORMAL,
};
pub(crate) use closure_bind::emit_closure_bind;
pub(crate) use closure_copy::{emit_callable_closure_copy, emit_callable_closure_from_owned};
pub(crate) use descriptor_release::emit_callable_descriptor_release;
pub(crate) use function_exists::emit_function_exists_lookup;
pub(crate) use is_callable::emit_is_callable_runtime;
pub(crate) use method_visibility::emit_callback_method_visibility;
pub(crate) use invoke_owned_args::emit_callable_invoke_owned_args;
pub(crate) use named_parameter_errors::{
    emit_throw_named_parameter_overwrite, emit_throw_positional_after_named,
    emit_throw_unknown_named_parameter,
};
