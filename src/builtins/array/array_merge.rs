//! Purpose:
//! Home of the PHP `array_merge` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - PHP accepts zero or more arrays; the registry signature and checker preserve that variadic
//!   contract instead of imposing the legacy backend's former two-array restriction.
//! - `check` validates every argument as an indexed, associative, or gradual array and
//!   accumulates the merged result type. The return type logic mirrors the legacy checker:
//!   when the first operand is an empty array (element type `Void`), the result adopts
//!   the second operand's element type if it is a scalar-merge type.
//! - Zero arguments produce an empty `array<void>` result.
//! - A PHP array declaration keeps a boxed result that accepts packed and associative source
//!   layouts without specializing to one caller; concrete operands retain their inference.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "array_merge",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayMerge,
    ),
}

/// Validates every variadic argument as array-compatible and returns the merged result type.
///
/// With no operands the result is an empty indexed array. Otherwise each concrete non-array is
/// rejected while gradual array boundaries remain accepted, and compatible packed element types
/// are accumulated from left to right.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let mut result = None;
    let mut dynamic_layout = false;
    let mut operand_types = Vec::new();
    for (index, arg) in cx.args.iter().enumerate() {
        let ty = cx.checker.infer_type(arg, cx.env)?;
        operand_types.push(ty.clone());
        if !ty.is_php_array() && !crate::types::checker::builtins::array_arg_is_gradually_acceptable(&ty) {
            // php binds the operands when the call runs and throws a catchable `TypeError` for a
            // scalar: the build stands and the call throws. `--strict-locals` keeps the refusal.
            let given = match &ty {
                PhpType::Int => Some("int"),
                PhpType::Float => Some("float"),
                PhpType::Str => Some("string"),
                PhpType::Bool => Some("bool"),
                PhpType::False => Some("false"),
                _ => None,
            };
            let Some(given) = given
                .filter(|_| !cx.checker.strict_locals)
                .filter(|_| !cx.checker.argument_is_provisional_recursive_call(arg))
            else {
                return Err(CompileError::new(
                    cx.span,
                    &format!("array_merge() argument #{} must be array", index + 1),
                ));
            };
            cx.checker.record_builtin_argument_type_error(
                arg.span,
                format!(
                    "array_merge(): Argument #{} must be of type array, {} given",
                    index + 1,
                    given
                ),
            );
            return Ok(PhpType::php_array());
        }
        // An earlier visit typed this operand with a provisional return seed and deferred a
        // run-time TypeError for it; only the last visit's verdict is true.
        cx.checker.forget_definite_param_mismatch(arg);
        dynamic_layout |= ty.is_php_array();
        result = Some(match result {
            None => ty,
            Some(previous) => array_merge_return_type(previous, ty),
        });
    }
    if dynamic_layout {
        return Ok(PhpType::php_array());
    }
    // Two hashes of one type merge into that type (the left operand's, as the result type has
    // always been): the boxed merge keeps string keys and renumbers integer ones itself, and
    // lowering sends exactly this shape to it (`lower_gradual_array_merge`).
    if let [first, second] = operand_types.as_slice() {
        if matches!(first, PhpType::AssocArray { .. })
            && first.codegen_repr() == second.codegen_repr()
        {
            return Ok(first.clone());
        }
    }
    Ok(result.unwrap_or_else(|| PhpType::Array(Box::new(PhpType::Void))))
}

/// Folds concrete indexed operand types into the result the checker would give a direct call.
///
/// A call resolved only by lowering (`$f = 'array_merge'; $f([1, 2], [3], [5])`, or
/// `call_user_func_array('array_merge', ...)`) has no checked call-site type, so the backend-neutral
/// fallback must name the same layout the packed merge helpers produce. The declared `mixed` made
/// the caller read the raw indexed-array pointer as a boxed cell and crash.
pub(crate) fn indexed_operands_result_type(operands: &[PhpType]) -> Option<PhpType> {
    let (first, rest) = operands.split_first()?;
    if !operands.iter().all(|ty| matches!(ty, PhpType::Array(_))) {
        return None;
    }
    Some(rest.iter().cloned().fold(first.clone(), array_merge_return_type))
}

/// Infers the return type for `array_merge(first, second)`.
///
/// When `first` is an empty indexed array (element type `Void`), the merged result
/// adopts `second`'s element type if it is a scalar-merge-compatible type; otherwise
/// the result keeps `first`'s type. For non-empty indexed arrays, the left operand
/// type is returned unchanged (matching legacy checker behavior).
fn array_merge_return_type(first: PhpType, second: PhpType) -> PhpType {
    if array_merge_uses_gradual_storage(&first) || array_merge_uses_gradual_storage(&second) {
        return PhpType::Array(Box::new(PhpType::Mixed));
    }
    match first {
        PhpType::Array(elem) if is_empty_array_element_type(elem.as_ref()) => match second {
            PhpType::Array(right) if is_scalar_merge_element_type(right.as_ref()) => {
                PhpType::Array(right)
            }
            _ => PhpType::Array(elem),
        },
        other => other,
    }
}

/// Returns whether array merging needs the key-aware, runtime-dispatched array representation.
///
/// Associative, boxed, union, and already-generic operands route through the PHP compatibility
/// prelude in EIR lowering. Its result can be either indexed or hash storage and can contain
/// heterogeneous values, so the checker must expose the same `array<mixed>` contract.
fn array_merge_uses_gradual_storage(ty: &PhpType) -> bool {
    match ty.codegen_repr() {
        PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_) => true,
        PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
        _ => false,
    }
}

/// Returns true for the element sentinel used by statically empty indexed arrays.
fn is_empty_array_element_type(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Void)
}

/// Returns true for element types that the scalar merge runtime helper copies safely.
fn is_scalar_merge_element_type(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Int
        | PhpType::Bool
        | PhpType::False
        | PhpType::Float
        | PhpType::Callable
        | PhpType::Void
    )
}
