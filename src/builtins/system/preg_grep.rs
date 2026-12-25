//! Purpose:
//! Home of the PHP `preg_grep` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `preg_grep(string $pattern, array $array, int $flags = 0): array|false` lowers to
//!   `__rt_preg_grep_mixed`, which keeps entries whose string-coerced value matches
//!   (or not, with `PREG_GREP_INVERT`) and returns `false` on compile failure.

use crate::builtins::spec::{BuiltinCheckCtx, DefaultSpec};
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    name: "preg_grep",
    area: System,
    params: [pattern: Str, array: Mixed, flags: Int = DefaultSpec::Int(0)],
    returns: Mixed,
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PregGrep),
    summary: "Searches the array and returns matching entries.",
}

/// Validates the 2-or-3 argument contract and infers the argument types.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for arg in cx.args {
        cx.checker.infer_type(arg, cx.env)?;
    }
    Ok(PhpType::Mixed)
}
