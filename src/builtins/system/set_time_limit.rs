//! Purpose:
//! Home of the PHP `set_time_limit` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The checker hook refuses an array or a non-numeric string literal, which php's `int`
//!   parameter throws `TypeError` for.
//! - php-src writes the decimal seconds to `max_execution_time`, so `ini_get()` reads them
//!   back, and restarts the CPU timer: `0`, a negative value or one above 999999999 removes the
//!   limit. It always answers `true`. When the timer expires the program ends with PHP's
//!   "Maximum execution time" fatal error and status 255.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "set_time_limit",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::SetTimeLimit),
}

/// Refuses what php's `int $seconds` throws `TypeError` for, and answers `bool`.
///
/// An array, or a string that is not fully numeric (`"5x"` included), is a `TypeError` in php,
/// while booleans, `null` and floats coerce. The registry's own pass refuses arrays only at
/// `string` parameters, so without this hook `set_time_limit([])` would reach the integer
/// conversion of the lowering.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::reject_hooked_arg_type(cx, 0, "int", |arg, ty| {
        !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
            && !crate::types::checker::builtins::is_non_numeric_string_literal(arg)
    })?;
    Ok(PhpType::Bool)
}
