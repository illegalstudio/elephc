//! Purpose:
//! Home of the PHP `cli_get_process_title` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_cli_get_process_title` answers a fresh `Mixed` cell: the title set last ("" before
//!   any), or null after php-src's warning when the title area is not available.
//! - The result type is pinned to `Mixed`, as for `time_nanosleep()`: the contract's `?string`
//!   is a boxed value at run time.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::types::PhpType;

builtin! {
    contract: "cli_get_process_title",
    semantics: BuiltinSemantics {
        result_type: BuiltinResultType::Shared(mixed_result),
        ..runtime_fn_semantics(crate::ir::RuntimeFnId::CliGetProcessTitle)
    },
}

/// Returns Mixed because the result is the title or null.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}
