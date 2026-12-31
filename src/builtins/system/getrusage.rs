//! Purpose:
//! Home of the PHP `getrusage` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The checker hook refuses an array or a non-numeric string literal, which php's `int`
//!   parameter throws `TypeError` for; the lowering binds the rest by PHP's rules at run time.
//! - `$mode` 1 reads `RUSAGE_CHILDREN`, any other value `RUSAGE_SELF`, as php-src does.
//!   `__rt_getrusage` boxes php-src's seventeen `ru_*` entries in its order, or `false`.
//! - The result type is pinned to `Mixed` for the checker and EIR, as for `getopt()`: the
//!   contract's `array|false` would refuse the answer where PHP code passes it to an `array`
//!   parameter, which PHP accepts unless the value is `false`.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "getrusage",
    check: check,
    semantics: getrusage_semantics(),
}

/// Builds runtime-call semantics whose result keeps the boxed array-or-false payload.
const fn getrusage_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::Getrusage);
    semantics.result_type = BuiltinResultType::Shared(mixed_result);
    semantics
}

/// Returns Mixed because the result is an array, or `false` when libc fails.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}

/// Refuses what php's `int $mode` throws `TypeError` for, and answers the boxed result.
///
/// An array, or a string that is not fully numeric, is a `TypeError` in php, while booleans,
/// `null` and floats coerce, as for `set_time_limit()`'s `$seconds`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 0, "int", |arg, ty| {
        !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
            && !crate::types::checker::builtins::is_non_numeric_string_literal(arg)
    })?;
    Ok(PhpType::Mixed)
}
