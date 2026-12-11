//! Purpose:
//! Home of the PHP `error_get_last` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_error_get_last` reads the error the diagnostic paths recorded and returns a fresh
//!   `Mixed` cell: null, or an array with `type`, `message`, `file` and `line`.
//! - The contract declares PHP's `?array`, whose conversion drops the null, so the result
//!   type is pinned to `Mixed` for the checker and EIR alike.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::types::PhpType;

builtin! {
    contract: "error_get_last",
    semantics: error_get_last_semantics(),
}

/// Builds runtime-call semantics whose result keeps the boxed null-or-array payload.
const fn error_get_last_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::ErrorGetLast);
    semantics.result_type = BuiltinResultType::Shared(mixed_result);
    semantics
}

/// Returns Mixed because the result is null until an error has been recorded.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}
