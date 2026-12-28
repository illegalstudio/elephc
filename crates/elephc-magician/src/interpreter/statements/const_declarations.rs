//! Purpose:
//! Executes a top-level `const NAME = value;` statement inside `eval()`.
//!
//! Called from:
//! - `crate::interpreter::statements::dispatch` for `EvalStmt::ConstDecl`.
//!
//! Key details:
//! - The statement registers the constant when it runs, in source order, like php-src's
//!   `ZEND_DECLARE_CONST`. The name arrives already qualified with the fragment namespace.
//! - A name that already resolves keeps its first value and raises PHP's redefinition
//!   warning, whose PHP 9 suffix depends on the selected PHP profile.

use super::*;

/// Evaluates the value and registers it under `name` unless the name is already defined.
pub(super) fn eval_const_decl_stmt(
    name: &str,
    value: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let value = eval_owned_expr(value, context, scope, values)?;
    if eval_constant_already_defined(name, context) {
        let warned = values.warning(&define_already_defined_warning(name));
        eval_release_value(context, values, value)?;
        return warned;
    }
    if !context.define_constant(name, value) {
        eval_release_value(context, values, value)?;
    }
    Ok(())
}
