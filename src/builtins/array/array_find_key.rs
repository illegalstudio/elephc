//! Purpose:
//! Home of the PHP `array_find_key` builtin (PHP 8.4): its registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - Shares `array_find`'s keyed predicate scan and callback validation; the runtime publishes
//!   the matching entry's key instead of its value.
//! - The result is `int|string|null`, carried as a boxed Mixed cell.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "array_find_key",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayFindKey,
    ),
}

/// Validates the array and keyed predicate, retaining the builtin's declared result type.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::predicate::check(cx)?;
    Ok(PhpType::Mixed)
}
