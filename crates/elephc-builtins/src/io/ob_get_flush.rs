//! Purpose:
//! Home of the PHP `ob_get_flush` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Captures the contents, then flushes them to the parent sink and pops the buffer.
//! - `check` returns `Union(Str, False)`: the captured contents, or `false` when
//!   no output buffer is active.
//! - The typed runtime target marks both result branches as caller-owned fresh boxes.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "ob_get_flush",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ObGetFlush,
    ),
}

/// Returns `Union(Str, False)`: the buffered bytes on success, `false` when no
/// output buffer is active.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx.checker.normalize_union_type(vec![PhpType::Str, PhpType::False]))
}
