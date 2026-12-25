//! Purpose:
//! Declares the PHP `preg_replace_callback_array()` builtin contract.
//!
//! Called from:
//! - Checker, EIR, optimizer, and callable consumers through the builtin registry.

use crate::builtins::spec::{BuiltinCheckCtx, DefaultSpec};
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    name: "preg_replace_callback_array",
    area: Callables,
    params: [pattern: Mixed, subject: Mixed, limit: Int = DefaultSpec::Int(-1), ref count: Mixed = DefaultSpec::Null, flags: Int = DefaultSpec::Int(0)],
    min_args: 2,
    max_args: 5,
    returns: Mixed,
    check: check,
    lazy_check: true,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::PregReplaceCallbackArray,
    ),
    summary: "Performs regular expression search and replace using callbacks from a map.",
    examples: &["$result = preg_replace_callback_array($callbacks, 'ab12', 1, $count);"],
    php_manual: "function.preg-replace-callback-array",
}

/// Delegates call validation and result typing to the shared callback-array checker.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    crate::types::checker::builtins::check_preg_replace_callback_array(
        cx.checker,
        cx.args,
        cx.span,
        cx.env,
    )
}
