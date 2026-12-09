//! Purpose:
//! Shares array validation and boxed result typing for comparator-based set operations.
//!
//! Called from:
//! - The array_udiff and array_uintersect builtin bindings.
//!
//! Key details:
//! - Infers input element contexts before checking an unannotated comparator.
//! - Direct and callable paths return the same key-preserving boxed PHP array.

use crate::builtins::semantics::{BuiltinResultType, BuiltinSemanticInput, BuiltinSemantics};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

/// Gives static and dynamic callers an authoritative boxed result representation.
pub(super) const fn semantics(target: crate::ir::RuntimeFnId) -> BuiltinSemantics {
    let mut semantics = crate::builtins::semantics::runtime_fn_semantics(target);
    semantics.result_type = BuiltinResultType::Shared(result_type);
    semantics
}

/// Set selection may leave integer holes or string keys, regardless of input layout.
fn result_type(_input: &BuiltinSemanticInput<'_>) -> PhpType {
    PhpType::php_array()
}

/// Validates both array operands and contextualizes the two comparator inputs.
pub(super) fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    // php accepts any number of arrays before the comparator; the lowering folds the extra arrays
    // into nested two-array calls (`lower_variadic_array_replace`), so every array operand is
    // validated here and the last argument is the comparator.
    if cx.args.len() < 3 {
        return Err(CompileError::new(cx.span,
            &format!("{}() needs at least two arrays and a comparator", cx.name)));
    }
    let array_count = cx.args.len() - 1;
    let mut types = Vec::with_capacity(array_count);
    for (index, argument) in cx.args.iter().take(array_count).enumerate() {
        let array = cx.checker.infer_type(argument, cx.env)?;
        if !matches!(array.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_))
        {
            return Err(CompileError::new(argument.span,
                &format!("{}() argument #{} must be array", cx.name, index + 1)));
        }
        types.push(crate::types::checker::builtins::array_element_type(&array));
    }
    crate::types::checker::builtins::check_array_callback_builtin_call(
        cx.checker, &cx.args[array_count], &types[..2], cx.span, cx.env, &format!("{}() comparator", cx.name),
    )?;
    Ok(PhpType::php_array())
}
