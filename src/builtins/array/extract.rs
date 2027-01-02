//! Purpose:
//! Home of the PHP `extract` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `extract()` imports array entries into the current scope's dynamic symbol table, so it is
//!   NOT pure: its effects include `writes_local`/`writes_heap`, and EIR lowering applies the
//!   scope-write barrier that materializes the function's eval scope around the call.
//! - The return type is always `Int` (the number of imported variables); the first argument must
//!   be array-like, which the check hook enforces at compile time where statically known and the
//!   backend guard enforces at run time for boxed `mixed` arguments.
//! - php-src refuses dynamic calls (`zend_forbid_dynamic_call`), so the callable policy stays
//!   static-only.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "extract",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Extract,
    ),
}

/// Returns `PhpType::Int` for an `extract` call, rejecting non-array first arguments.
///
/// The result is always the imported-variable count, but the argument must be an array-like
/// value (`Array`, `AssocArray`, or boxed `Mixed`); other types are a type error. The registry
/// already validated arity (1 to 3 arguments) and inferred every argument once for side effects.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if !ty.is_php_array() && !matches!(
        ty,
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
    ) {
        return Err(CompileError::new(
            cx.span,
            "extract() argument must be array",
        ));
    }
    Ok(PhpType::Int)
}
