//! Purpose:
//! Callback ABI frame layout, argument boxing, and cleanup.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays`.
//!
//! Key details:
//! - PHP types select the argument and result representations used by Memoir's frame.

use super::*;

use elephc_memoir::{
    callables::argument_storage::{MethodCallbackFrame, MethodCallbackOperand},
    values::mixed_transfer::ResultShape,
};

/// Classifies PHP callback arguments for the shared native frame.
pub(super) fn callback_wrapper_frame(param_types: &[PhpType], visible_arg_types: &[PhpType]) -> MethodCallbackFrame {
    MethodCallbackFrame::new(
        visible_arg_types.iter().map(|ty| {
            if ty.codegen_repr() == PhpType::Str {
                MethodCallbackOperand::String
            } else {
                MethodCallbackOperand::Word
            }
        }),
        param_types.iter().zip(visible_arg_types).map(|(param_ty, visible_ty)| {
            callback_arg_needs_mixed_box(param_ty, visible_ty)
        }),
    )
}

/// Returns true when the target method parameter needs a boxed Mixed argument.
pub(super) fn callback_arg_needs_mixed_box(param_ty: &PhpType, visible_ty: &PhpType) -> bool {
    param_ty.codegen_repr() == PhpType::Mixed
        && !matches!(visible_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
}

/// Supplies PHP's value conversion while Memoir owns the argument slots and temporaries.
pub(super) fn box_callback_mixed_args(
    ctx: &mut FunctionContext<'_>,
    frame: &MethodCallbackFrame,
    visible_arg_types: &[PhpType],
) {
    frame.emit_box_arguments(ctx.emitter, |emitter, index| {
        emit_box_current_value_as_mixed(
            emitter, &crate::types::mixed_box_php_type(&visible_arg_types[index]),
        );
    });
}

/// Cleans up boxed callback arguments without losing the callback return value.
pub(super) fn cleanup_callback_boxed_args(
    ctx: &mut FunctionContext<'_>,
    frame: &MethodCallbackFrame,
    return_ty: &PhpType,
) {
    if callback_return_may_alias_boxed_args(return_ty) {
        return;
    }
    let result = match return_ty.codegen_repr() {
        PhpType::Str => ResultShape::String,
        PhpType::Float => ResultShape::Float,
        _ => ResultShape::Word,
    };
    frame.emit_retire_boxed_arguments(ctx.emitter, result);
}

/// Returns true when the callback result may be one of the boxed wrapper arguments.
pub(super) fn callback_return_may_alias_boxed_args(return_ty: &PhpType) -> bool {
    matches!(
        return_ty.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar
    )
}
