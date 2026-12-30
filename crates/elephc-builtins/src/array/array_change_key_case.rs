//! Purpose:
//! Home of the PHP `array_change_key_case` builtin: its declaration, checker hook and
//! semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - `__rt_array_change_key_case` folds the ASCII letters of every string key; integer keys
//!   are kept. php-src treats every non-zero `$case` as `CASE_UPPER`.
//! - Folding can merge keys, so the result is always the boxed keyed PHP array, whatever
//!   layout the argument has.
//! - A `mixed` argument is accepted, as PHP accepts any value that holds an array; one that
//!   holds none raises PHP's `TypeError` at run time.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "array_change_key_case",
    check: check,
    semantics: super::set_comparator::semantics(elephc_ir::RuntimeFnId::ArrayChangeKeyCase),
}

/// Requires an array, or a boxed value that may hold one, and returns the boxed PHP array.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    if let Some(argument) = cx.args.first() {
        let argument = match &argument.kind {
            elephc_chopper::syntax::parser::ast::ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => argument,
        };
        let array = cx.checker.infer_type(argument, cx.env)?;
        if !matches!(
            array.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_)
        ) {
            return Err(CompileError::new(
                argument.span,
                "array_change_key_case() argument #1 must be array",
            ));
        }
    }
    Ok(PhpType::php_array())
}
