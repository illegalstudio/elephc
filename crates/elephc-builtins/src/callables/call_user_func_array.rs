//! Purpose:
//! Home of the PHP `call_user_func_array` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `lazy_check: true` so the hook controls all inference: the eager `for arg in args`
//!   loop is the single inference pass, matching legacy behaviour exactly.
//! - The actual check logic lives in `callables::check_call_user_func_array` (in the
//!   checker module tree) because it accesses checker internals unavailable from here.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "call_user_func_array",
    check: check,
    lazy_check: true,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::CallUserFuncArray,
    ),
}

/// Delegates to `check_call_user_func_array` which lives in the checker's callables module.
///
/// The implementation accesses checker internals (callable targets, first-class callable
/// targets, function signatures, extern names, and the full expression type inference
/// machinery) that are only accessible from within the `types::checker::builtins` module tree.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::checker_builtins::check_call_user_func_array(cx.checker, cx.args, cx.span, cx.env)
}
