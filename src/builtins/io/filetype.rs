//! Purpose:
//! Home of the PHP `filetype` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the path argument answer `false` (php's null-byte refusal for read-only queries), through the shared registry lowering.
//! - `check` returns `Union(Str, Bool)` reflecting PHP behaviour where `filetype`
//!   returns a string describing the file type on success or `false` on failure.
//! - The registry pre-infers arguments before calling this hook.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "filetype",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Filetype,
    ),
    requirements: crate::builtins::semantics::phar_stat_requirements,
}

/// Returns `Union(Str, Bool)` reflecting that `filetype` can return a type string or `false`.
///
/// The registry pre-infers arguments before calling this hook.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx.checker.normalize_union_type(vec![PhpType::Str, PhpType::False]))
}
