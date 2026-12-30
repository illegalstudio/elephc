//! Purpose:
//! Eval registry entry and implementation for `ptr_get`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Memoir owns the physical unaligned read after Magician validates the PHP pointer.

use super::super::super::*;

pub(super) use elephc_memoir::runtime_pointer::RawIntegerWidth as PointerReadWidth;


eval_builtin! {
    contract: "ptr_get",
    area: RawMemory,
    direct: PtrGet,
    values: PtrGet,
}

/// Evaluates PHP `ptr_get()` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_ptr_get(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [pointer] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let pointer = eval_expr(pointer, context, scope, values)?;
    eval_ptr_get_result(pointer, values)
}

/// Dispatches by-value `ptr_get()` calls after argument binding.
pub(in crate::interpreter) fn eval_ptr_get_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [pointer] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_ptr_get_result(*pointer, values)
}

/// Reads one raw-memory value for `ptr_get()`.
fn eval_ptr_get_result(
    pointer: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_pointer_read_result(pointer, PointerReadWidth::Word64, values)
}

/// Reads one unsigned or machine-word value from raw memory.
pub(super) fn eval_pointer_read_result(
    pointer: RuntimeCellHandle,
    width: PointerReadWidth,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let address = super::ptr::eval_non_null_pointer(pointer, values)?;
    let value = unsafe { elephc_memoir::runtime_pointer::read_integer(address, width) };
    values.int(value)
}
