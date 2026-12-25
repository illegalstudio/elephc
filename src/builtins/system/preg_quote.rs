//! Purpose:
//! Home of the PHP `preg_quote` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `preg_quote(string $str, ?string $delimiter = null): string` escapes the PCRE
//!   metacharacters (plus the optional delimiter) in `__rt_preg_quote`; it is pure
//!   string work, so it does not require the PCRE2 shim at link time.

use crate::builtins::spec::{BuiltinCheckCtx, DefaultSpec};
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    name: "preg_quote",
    area: System,
    params: [str: Str, delimiter: Str = DefaultSpec::Null],
    returns: Str,
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PregQuote),
    summary: "Quote regular expression characters.",
}

/// Validates the 1-or-2 argument contract and infers the argument types.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    for arg in cx.args {
        cx.checker.infer_type(arg, cx.env)?;
    }
    Ok(PhpType::Str)
}
