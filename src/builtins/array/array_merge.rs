//! Purpose:
//! Home of the PHP `array_merge` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - PHP's signature is `array_merge(array ...$arrays)`. The backend merges two operands;
//!   EIR lowering folds every other shape into two-operand merges.
//! - Every operand must be an array. A PHP array declaration keeps a boxed result that
//!   accepts packed and associative source layouts without specializing to one caller.
//! - Concrete operands retain their existing result inference and indexed fast path.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    contract: "array_merge",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayMerge,
    ),
}

/// Validates every array operand and picks the result layout.
///
/// Two plain operands keep their concrete result inference and the indexed fast path. Any other
/// count, and any unpacked list, is merged one array at a time into a boxed PHP array.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let mut types = Vec::with_capacity(cx.args.len());
    let mut unpacks = false;
    for (index, arg) in cx.args.iter().enumerate() {
        if let ExprKind::Spread(source) = &arg.kind {
            cx.checker.infer_type(source, cx.env)?;
            unpacks = true;
            continue;
        }
        let ty = cx.checker.infer_type(arg, cx.env)?;
        if !ty.is_php_array() && !matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
            let position = match index {
                0 => "first argument".to_string(),
                1 => "second argument".to_string(),
                _ => format!("argument {}", index + 1),
            };
            return Err(CompileError::new(
                cx.span,
                &format!("array_merge() {position} must be array"),
            ));
        }
        types.push(ty);
    }
    match <[PhpType; 2]>::try_from(types) {
        Ok([first, second]) if !unpacks && !first.is_php_array() && !second.is_php_array() => {
            Ok(array_merge_return_type(first, second))
        }
        _ => Ok(PhpType::php_array()),
    }
}


/// Infers the return type for `array_merge(first, second)`.
///
/// When `first` is an empty indexed array (element type `Void`), the merged result
/// adopts `second`'s element type if an indexed merge helper copies it; otherwise the
/// result keeps `first`'s type. Non-empty indexed arrays of one element layout keep the left
/// operand type.
///
/// Keeping the empty placeholder for a second operand the backend DOES merge was a silent
/// miscompile: the helper filled and stamped the result, but every read through the static
/// `array<never>` type answered the missing-element sentinel. `array_merge([], $strings)`
/// printed `NULL` per element, `array_merge([], [1, "two"])` printed nothing, and object or
/// nested-array results were refused by the checker for member access or `count()`.
///
/// Two non-empty indexed arrays with different element layouts give a boxed PHP array.
fn array_merge_return_type(first: PhpType, second: PhpType) -> PhpType {
    match first {
        PhpType::Array(elem) if is_empty_array_element_type(elem.as_ref()) => match second {
            PhpType::Array(right) if is_indexed_merge_element_type(right.as_ref()) => {
                PhpType::Array(right)
            }
            _ => PhpType::Array(elem),
        },
        // Lists whose element slots differ have no common packed layout: the result is a boxed
        // PHP array, built by the same merge as for dynamic operands.
        PhpType::Array(left) => match second {
            PhpType::Array(right)
                if !is_empty_array_element_type(right.as_ref())
                    && right.codegen_repr() != left.codegen_repr() =>
            {
                PhpType::php_array()
            }
            _ => PhpType::Array(left),
        },
        other => other,
    }
}

/// Returns true for the element sentinel used by statically empty indexed arrays.
fn is_empty_array_element_type(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Void)
}

/// Returns true for element types an indexed merge runtime helper copies safely: the scalar
/// 8-byte layouts (`__rt_array_merge`), 16-byte string pairs (`__rt_array_merge_str`, issue
/// #675), and every refcounted payload (`__rt_array_merge_refcounted`).
fn is_indexed_merge_element_type(ty: &PhpType) -> bool {
    let repr = ty.codegen_repr();
    matches!(
        repr,
        PhpType::Int
        | PhpType::Bool
        | PhpType::False
        | PhpType::Float
        | PhpType::Callable
        | PhpType::Void
        | PhpType::Str
    ) || repr.is_refcounted()
}
