//! Purpose:
//! Home of the PHP `nl_langinfo` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The checker hook refuses an array or a non-numeric string literal, which php's `int`
//!   parameter throws `TypeError` for; the lowering binds the rest by PHP's rules at run time.
//! - `__rt_nl_langinfo` accepts the items the target's libc defines, as PHP built there does,
//!   and boxes a copy of libc's answer, or `false` (after php-src's warning for any other item).
//! - The result type is pinned to `Mixed` for the checker and EIR, as for `getrusage()`: the
//!   contract's `string|false` would refuse the answer where PHP code passes it to a `string`
//!   parameter, which PHP accepts unless the value is `false`.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "nl_langinfo",
    check: check,
    semantics: nl_langinfo_semantics(),
}

/// Builds runtime-call semantics whose result keeps the boxed string-or-false payload.
const fn nl_langinfo_semantics() -> BuiltinSemantics {
    let mut semantics = runtime_fn_semantics(crate::ir::RuntimeFnId::NlLanginfo);
    semantics.result_type = BuiltinResultType::Shared(mixed_result);
    semantics
}

/// Returns Mixed because the result is a string, or `false`.
fn mixed_result(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::Mixed
}

/// Refuses what php's `int $item` throws `TypeError` for, and answers the boxed result.
///
/// An array, or a string that is not fully numeric, is a `TypeError` in php, while booleans,
/// `null` and floats coerce, as for `getrusage()`'s `$mode`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 0, "int", |arg, ty| {
        !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
            && !crate::types::checker::builtins::is_non_numeric_string_literal(arg)
    })?;
    Ok(PhpType::Mixed)
}
