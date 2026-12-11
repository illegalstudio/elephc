//! Purpose:
//! Binds PHP's case-insensitive substring selection to the shared string-search runtime.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through the builtin registry.
//!
//! Key details:
//! - The result is always typed `string|false`, matching the boxed result produced by codegen.
//! - Native lowering searches with `__rt_stripos` and slices the original haystack bytes.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "stristr",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Stristr,
    ),
}

/// Declares the string-or-false result regardless of whether a match can be proven locally.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx
        .checker
        .normalize_union_type(vec![PhpType::Str, PhpType::False]))
}
