//! Purpose:
//! Home of the PHP `iterator_count` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - A `check` hook is required to validate that the argument is a statically known
//!   array or Traversable (not an arbitrary value); returns `Int`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;
use crate::checker_builtins::spl as checker_spl;

builtin! {
    contract: "iterator_count",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::IteratorCount,
    ),
}

/// Validates the iterator source type and returns `Int`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    checker_spl::check_iterator_source(
        cx.checker,
        &cx.args[0],
        cx.span,
        cx.env,
        "iterator_count()",
    )?;
    Ok(PhpType::Int)
}
