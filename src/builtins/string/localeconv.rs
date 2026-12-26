//! Purpose:
//! Home of the PHP `localeconv` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_localeconv` reads libc's `struct lconv` for the current locale and boxes php-src's
//!   eighteen entries in php-src's order, the two grouping strings as lists of their bytes.
//! - The result is a fresh boxed array, typed `Mixed` for the checker and EIR as the other
//!   runtime helpers that box a newly built hash (`getrusage()`, `getdate()`) are.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::types::PhpType;

builtin! {
    contract: "localeconv",
    semantics: localeconv_semantics(),
}

/// Builds runtime-call semantics whose result keeps the boxed array payload.
const fn localeconv_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::Localeconv);
    semantics.result_type = BuiltinResultType::Shared(mixed_result);
    semantics
}

/// Returns Mixed because the helper boxes the array it builds.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}
