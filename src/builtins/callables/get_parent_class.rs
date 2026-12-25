//! Purpose:
//! Home of the PHP `get_parent_class` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The result is `string|false`: php answers `false` for a class without a parent, so a
//!   comparison such as `get_parent_class($o) === false` must be meaningful. The declared union
//!   has backend representation `Mixed`, so the lowering yields a boxed cell.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "get_parent_class",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::GetParentClass,
    ),
}

/// Returns `string|false` for every `get_parent_class()` call, whatever the argument shape.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    Ok(cx
        .checker
        .normalize_union_type(vec![PhpType::Str, PhpType::False]))
}
