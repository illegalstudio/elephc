//! Purpose:
//! Answers compiled code that is about to write through a reference `eval()` created: which typed
//! properties hold it, and what the written value becomes.
//!
//! Called from:
//! - The generated `__rt_reference_mixed_coercer` and `__rt_reference_eval_coercer`.
//!
//! Key details:
//! - A lone compiled property is answered with its cell, so the native check applies to it.
//! - The value is borrowed; the result and an escaping Throwable are owned by the caller.
//! - Every entry catches panics before they cross the C ABI.

use crate::errors::EvalStatus;
use crate::interpreter::{
    coerce_compiled_reference_write, compiled_write_constraint, CompiledWriteConstraint,
};
use crate::runtime_hooks::ElephcRuntimeOps;
use crate::value::{RuntimeCell, RuntimeCellHandle};

/// Answer of `__elephc_eval_reference_constraint_v1` when eval itself must check the write.
const EVALUATED: usize = 1;

/// Returns what constrains a compiled write through `wrapper`: zero for nothing, one when
/// `__elephc_eval_reference_coerce_v1` must convert the value, or a typed property's cell.
///
/// # Safety
/// `wrapper` must be a live boxed PHP reference.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_reference_constraint_v1(wrapper: *mut RuntimeCell) -> usize {
    std::panic::catch_unwind(|| unsafe {
        let mut values = ElephcRuntimeOps::new();
        match compiled_write_constraint(RuntimeCellHandle::from_raw(wrapper), &mut values) {
            Ok(CompiledWriteConstraint::PropertyCell(cell)) => cell,
            Ok(CompiledWriteConstraint::Evaluated(_)) => EVALUATED,
            Ok(CompiledWriteConstraint::None) | Err(_) => 0,
        }
    }).unwrap_or(0)
}

/// Converts `value` for every typed property holding `wrapper`, under the writing file's typing
/// mode. `out` receives the owned converted cell, or the Throwable when that status is returned.
///
/// # Safety
/// `wrapper` must be a live boxed PHP reference, `value` a live cell and `out` writable.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_reference_coerce_v1(
    wrapper: *mut RuntimeCell, value: *mut RuntimeCell, strict_types: u64, out: *mut *mut RuntimeCell,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let wrapper = RuntimeCellHandle::from_raw(wrapper);
        let value = RuntimeCellHandle::from_raw(value).borrowed();
        let mut values = ElephcRuntimeOps::new();
        let owner = match compiled_write_constraint(wrapper, &mut values) {
            Ok(CompiledWriteConstraint::Evaluated(owner)) => owner,
            _ => return EvalStatus::RuntimeFatal.code(),
        };
        let Some(context) = owner.as_mut() else { return EvalStatus::RuntimeFatal.code(); };
        let mut values = ElephcRuntimeOps::with_context(owner);
        match coerce_compiled_reference_write(wrapper, value, strict_types & 1 != 0, context, &mut values) {
            Ok(converted) => {
                *out = converted.as_ptr();
                EvalStatus::Ok.code()
            }
            Err(EvalStatus::UncaughtThrowable) => match context.take_pending_throw() {
                Some(thrown) => {
                    *out = thrown.as_ptr();
                    EvalStatus::UncaughtThrowable.code()
                }
                None => EvalStatus::RuntimeFatal.code(),
            },
            Err(status) => status.code(),
        }
    }).unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}
