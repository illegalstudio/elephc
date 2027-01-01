//! Purpose:
//! Exports the display views of eval-declared objects to the generated runtime.
//!
//! Called from:
//! - `__rt_eval_object_view`, which the compiled object printers, casts and encoders call.
//!
//! Key details:
//! - The object arrives as its raw payload; the owning context comes from the dynamic-object
//!   registry, so compiled code needs no eval context of its own.
//! - A throwing hook returns its boxed Throwable instead of unwinding across Rust.

use crate::abi::{ElephcEvalResult, ABI_VERSION};
use crate::errors::EvalStatus;
use crate::interpreter::{self, EvalObjectView, RuntimeValueOps};
use crate::runtime_hooks::ElephcRuntimeOps;
use crate::value::RuntimeCell;

/// The object belongs to no eval class; compiled metadata applies.
const VIEW_NOT_EVAL: i32 = 0;
/// `out.value_cell` holds the owned view.
const VIEW_VALUE: i32 = 1;
/// `out.error` holds the owned Throwable a hook raised.
const VIEW_THROWN: i32 = 2;

/// Builds one view of an object that may belong to an eval-declared class.
///
/// `kind` selects class name (0), `var_dump()` rows (1), array cast (2), `get_object_vars()`
/// (3), serialized entries (4), JSON value (5), `print_r()` rows (6), enum `var_dump()` line
/// (7), `print_r()` header (8) or enum `serialize()` record (9). `scope` names the calling class, if any.
///
/// # Safety
/// `object` must be null or a live object payload, `scope_ptr` must be readable for
/// `scope_len` bytes, and `out` must point to writable result storage.
#[cfg(not(test))]
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_object_view_v1(
    object: *mut RuntimeCell,
    kind: u64,
    scope_ptr: *const u8,
    scope_len: u64,
    out: *mut ElephcEvalResult,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        let view = match kind {
            0 => EvalObjectView::ClassName,
            1 => EvalObjectView::VarDump,
            2 => EvalObjectView::Cast,
            3 => EvalObjectView::Visible,
            4 => EvalObjectView::Serialize,
            5 => EvalObjectView::Json,
            6 => EvalObjectView::PrintR,
            7 => EvalObjectView::EnumDumpLine,
            8 => EvalObjectView::PrintRHeader,
            _ => EvalObjectView::EnumRecord,
        };
        if object.is_null() || out.is_null() {
            return VIEW_NOT_EVAL;
        }
        (*out).clear();
        let Some(context) = crate::ffi::dynamic_destructors::dynamic_object_owner_context(object as u64)
            .and_then(|context| context.as_mut())
        else {
            return VIEW_NOT_EVAL;
        };
        if context.abi_version() != ABI_VERSION {
            return VIEW_NOT_EVAL;
        }
        let scope = if scope_len == 0 {
            String::new()
        } else {
            super::util::abi_name_to_string(scope_ptr, scope_len).unwrap_or_default()
        };
        let mut values = ElephcRuntimeOps::new();
        let Ok(boxed) = values.raw_heap_word_value(object as u64) else {
            return VIEW_NOT_EVAL;
        };
        let result = interpreter::eval_object_view(boxed, view, &scope, context, &mut values);
        let _ = values.release(boxed);
        match result {
            Ok(Some(value)) => {
                (*out).value_cell = value.as_ptr().cast();
                VIEW_VALUE
            }
            Ok(None) => VIEW_NOT_EVAL,
            Err(EvalStatus::UncaughtThrowable) => match context.take_pending_throw() {
                Some(thrown) => {
                    (*out).error = thrown.as_ptr().cast();
                    VIEW_THROWN
                }
                None => VIEW_NOT_EVAL,
            },
            // The native encoder has no fallback for an eval() object it failed to serialize.
            Err(_) if kind == 4 => {
                eprintln!("Fatal error: eval() runtime failed");
                std::process::exit(255)
            }
            Err(_) => VIEW_NOT_EVAL,
        }
    })
    .unwrap_or(VIEW_NOT_EVAL)
}
