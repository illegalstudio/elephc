//! Purpose:
//! Home of the PHP `forward_static_call_array` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - Typed like `call_user_func_array()` (`lazy_check: true`), except that the callback is bound
//!   coercively whatever the calling file's `strict_types`, as php-src binds a callback from
//!   its internal frame.
//! - `ir_lower::expr::forward_static_calls` lowers it: a static-method callback known at
//!   compile time runs with the caller's called class when that class extends the method's
//!   class, as php-src's `zend_get_called_scope()` override does; any other callback is
//!   called like `call_user_func_array()`.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "forward_static_call_array",
    check: check,
    lazy_check: true,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ForwardStaticCallArray,
    ),
}

/// Delegates to `check_forward_static_call_array`, which lives in the checker's callables module: the
/// arguments are checked as `call_user_func_array()` checks them, then bound to the callback coercively.
///
/// The implementation accesses checker internals (callable targets, first-class callable
/// targets, function signatures, extern names, and the full expression type inference
/// machinery) that are only accessible from within the `types::checker::builtins` module tree.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::check_forward_static_call_array(cx.checker, cx.args, cx.span, cx.env)
}
