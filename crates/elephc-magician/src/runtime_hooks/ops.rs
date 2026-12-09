//! Purpose:
//! Implements RuntimeValueOps by delegating each eval value operation to the
//! generated elephc runtime wrapper symbols.
//!
//! Called from:
//! - `crate::interpreter` when executing EvalIR in non-test builds.
//!
//! Key details:
//! - Every returned runtime pointer is checked before becoming a handle.
//! - Temporary argument arrays are released after object and method bridge calls.

use super::externs::*;
use super::tags::{bitwise_op_tag, compare_op_tag};
use super::ElephcRuntimeOps;
use elephc_builtin_contract::{RuntimeBuiltinId, RuntimeBuiltinStatus};
use elephc_builtin_contract::output_abi::OutputAction;
use crate::errors::EvalStatus;
use crate::eval_ir::EvalBinOp;
use crate::interpreter::{
    NativeCallableParameterMetadata, NativeCallableSignatureMetadata, RuntimeValueOps,
};
use crate::value::{RuntimeCell, RuntimeCellHandle};

mod aot_memo;
pub(crate) use aot_memo::reset_existence_memo;
mod collection_calls;
mod construction_raw;
mod lifecycle_scalars;
mod native_results;
mod object_operators;
mod numeric_string;
mod output;
mod reflection;

use collection_calls::impl_collection_call_ops;
use construction_raw::impl_construction_raw_ops;
use lifecycle_scalars::impl_lifecycle_scalar_ops;
use numeric_string::impl_numeric_string_ops;
use reflection::impl_reflection_ops;

#[cfg(not(test))]
impl RuntimeValueOps for ElephcRuntimeOps {
    /// Keeps generated helper authorization independent of the adapter's original context pointer.
    fn replace_native_class_scope(&mut self, scope: Option<String>) -> Option<String> {
        std::mem::replace(&mut self.native_class_scope, scope)
    }

    /// Uses the native Mixed cast after internal-class adapters have been checked.
    fn cast_array(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_cast_array(value.as_ptr()) })
    }

    /// Checks native recursion before invoking an eval or AOT debug hook.
    fn debug_guard_find(&mut self, object: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        Ok(unsafe { __elephc_eval_debug_guard(object.as_ptr(), 0, 0) } != 0)
    }

    /// Saves and extends the same native guard used by AOT formatters.
    fn debug_guard_push(&mut self, object: RuntimeCellHandle) -> Result<Option<u64>, EvalStatus> {
        Ok(Some(unsafe { __elephc_eval_debug_guard(object.as_ptr(), 1, 0) }))
    }

    /// Restores the native guard even when a projection or nested renderer failed.
    fn debug_guard_restore(&mut self, depth: u64) -> Result<(), EvalStatus> {
        unsafe { __elephc_eval_debug_guard(std::ptr::null_mut(), 2, depth); }
        Ok(())
    }

    /// Binds source operands through the shared native method argument planner.
    fn operator_static_call(&mut self, class: &str, method: &str, args: Vec<RuntimeCellHandle>) -> Result<RuntimeCellHandle, EvalStatus> {
        self.call_static_operator(class, method, args)
    }

    /// Binds source operands through the shared native instance method planner.
    fn operator_method_call(&mut self, object: RuntimeCellHandle, method: &str, args: Vec<RuntimeCellHandle>) -> Result<RuntimeCellHandle, EvalStatus> {
        self.call_instance_operator(object, method, args)
    }

    /// Moves the generated runtime's realpath cache epoch.
    fn filesystem_paths_changed(&mut self) {
        unsafe { super::externs::__rt_realpath_cache_invalidate() };
    }

    /// Marks the canonical cell and native inventory closed after Magician released its handle.
    fn resource_closed(&mut self, resource: RuntimeCellHandle) -> Result<(), EvalStatus> {
        unsafe { __elephc_eval_resource_state(resource.as_ptr(), -1); }
        Ok(())
    }

    /// Keeps trigger_error's precise level and avoids redispatching default formatted text.
    fn warning_unhandled(&mut self, message: &str) -> Result<(), EvalStatus> {
        unsafe { __elephc_eval_warning_raw(message.as_ptr(), message.len() as u64); }
        Ok(())
    }

    /// Writes the native record the compiled program's `error_get_last()` reads for a
    /// diagnostic that took the default path.
    fn record_last_error(
        &mut self,
        level: i64,
        message: &str,
        file: &str,
        line: i64,
    ) -> Result<(), EvalStatus> {
        unsafe {
            __elephc_eval_record_last_error(
                level,
                message.as_ptr(),
                message.len() as u64,
                file.as_ptr(),
                file.len() as u64,
                line,
            );
        }
        Ok(())
    }

    /// Reads suspended AOT frame metadata through the shared activation reader ABI.
    fn runtime_backtrace_entry(&mut self, index: usize, options: i64) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let cell = unsafe { __elephc_eval_backtrace_entry(index as u64, options) };
        Ok((!cell.is_null()).then(|| RuntimeCellHandle::from_raw(cell)))
    }

    /// Reads the options of the host's one default stream context.
    fn runtime_context_options(&mut self, payload: i64) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let cell = unsafe { __elephc_eval_context_options(payload) };
        Ok((!cell.is_null()).then(|| RuntimeCellHandle::from_raw(cell)))
    }

    /// Replaces the options of the host's one default stream context.
    fn runtime_set_context_options(&mut self, payload: i64, options: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        Ok(unsafe { __elephc_eval_context_set_options(payload, options.as_ptr()) } != 0)
    }

    /// Uses the same filtered and ownership-safe inventory as native get_resources().
    fn runtime_resource_inventory(&mut self, selector: i64) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_resource_inventory(selector) }).map(Some)
    }

    /// Dispatches a shareable builtin through the versioned generated-runtime C ABI.
    fn runtime_builtin_call(
        &mut self,
        id: RuntimeBuiltinId,
        args: &[RuntimeCellHandle],
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        if !id.supports_arity(args.len()) && !RuntimeBuiltinId::MBSTRING.contains(&id) {
            return Ok(None);
        }
        let raw_args = args.iter().map(|arg| arg.as_ptr()).collect::<Vec<_>>();
        let mut result = std::ptr::null_mut();
        let status = unsafe {
            __elephc_runtime_builtin_call_v1(
                id.as_u32(),
                raw_args.as_ptr(),
                raw_args.len() as u64,
                self.context.cast(),
                &mut result,
            )
        };
        match RuntimeBuiltinStatus::from_i32(status) {
            Some(RuntimeBuiltinStatus::Success) => Self::handle(result).map(Some),
            Some(RuntimeBuiltinStatus::Unsupported) => Ok(None),
            Some(RuntimeBuiltinStatus::PendingThrowable) => Err(EvalStatus::UncaughtThrowable),
            Some(RuntimeBuiltinStatus::RuntimeFatal) | None => Err(EvalStatus::RuntimeFatal),
        }
    }

    /// Transfers a generated-runtime exception into the eval catch context.
    fn take_pending_runtime_throwable(&mut self) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Ok(self.take_pending_native_throwable())
    }

    /// Gets or replaces the process-wide PHP error-reporting mask.
    fn runtime_error_reporting(
        &mut self,
        replacement: Option<i64>,
    ) -> Result<i64, EvalStatus> {
        Ok(unsafe {
            __elephc_eval_error_reporting(
                replacement.unwrap_or_default(),
                u64::from(replacement.is_some()),
            )
        })
    }

    /// Installs an eval-owned callback in the native user-error dispatcher.
    fn runtime_error_handler_set(
        &mut self,
        callback: Option<RuntimeCellHandle>,
        levels: i64,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let mut previous = std::ptr::null_mut();
        let status = unsafe {
            __elephc_eval_error_handler_set(
                self.context.cast(),
                callback.map_or(std::ptr::null_mut(), RuntimeCellHandle::as_ptr),
                levels,
                &mut previous,
            )
        };
        if status != EvalStatus::Ok.code() {
            return Err(EvalStatus::RuntimeFatal);
        }
        Ok((!previous.is_null()).then(|| RuntimeCellHandle::from_raw(previous)))
    }

    /// Restores the prior native user error handler and releases eval-owned state.
    fn runtime_error_handler_restore(&mut self) -> Result<(), EvalStatus> {
        let status = unsafe { __elephc_eval_error_handler_restore() };
        if status == EvalStatus::Ok.code() {
            Ok(())
        } else {
            Err(EvalStatus::RuntimeFatal)
        }
    }

    /// Reads the active native user error handler as a retained PHP-visible callback cell.
    fn runtime_error_handler_get(&mut self) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let cell = unsafe { __elephc_eval_error_handler_get() };
        Ok((!cell.is_null()).then(|| RuntimeCellHandle::from_raw(cell)))
    }

    /// Invokes the native user error handler through its uniform descriptor ABI.
    fn runtime_error_handler_dispatch(
        &mut self,
        level: i64,
        args: &[RuntimeCellHandle],
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let mut arg_array = self.array_new(args.len())?;
        for (index, value) in args.iter().copied().enumerate() {
            let key = self.int(i64::try_from(index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
            let retained = self.retain(value)?;
            let stored = self.array_set(arg_array, key, retained);
            self.release_cells([key, retained])?;
            arg_array = stored?;
        }
        let mut result = std::ptr::null_mut();
        let mut invoked = 0u64;
        let status = unsafe {
            __elephc_eval_error_handler_dispatch(
                level,
                arg_array.as_ptr(),
                &mut result,
                &mut invoked,
            )
        };
        self.release(arg_array)?;
        if status == EvalStatus::UncaughtThrowable.code() {
            let thrown = self.take_pending_native_throwable().ok_or(EvalStatus::RuntimeFatal)?;
            self.schedule_pending_throw(thrown)?;
            return Err(EvalStatus::UncaughtThrowable);
        }
        if status != EvalStatus::Ok.code() {
            return Err(EvalStatus::RuntimeFatal);
        }
        if invoked == 0 {
            return Ok(None);
        }
        Self::handle(result).map(Some)
    }

    /// Installs an eval-owned callback in the native terminal exception dispatcher.
    fn runtime_exception_handler_set(
        &mut self,
        callback: Option<RuntimeCellHandle>,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let mut previous = std::ptr::null_mut();
        let status = unsafe {
            __elephc_eval_exception_handler_set(
                self.context.cast(),
                callback.map_or(std::ptr::null_mut(), RuntimeCellHandle::as_ptr),
                &mut previous,
            )
        };
        if status != EvalStatus::Ok.code() {
            return Err(EvalStatus::RuntimeFatal);
        }
        Ok((!previous.is_null()).then(|| RuntimeCellHandle::from_raw(previous)))
    }

    /// Restores the prior native exception handler and releases eval-owned state.
    fn runtime_exception_handler_restore(&mut self) -> Result<(), EvalStatus> {
        let status = unsafe { __elephc_eval_exception_handler_restore() };
        if status == EvalStatus::Ok.code() {
            Ok(())
        } else {
            Err(EvalStatus::RuntimeFatal)
        }
    }

    /// Reads the active native exception handler as a retained PHP-visible callback cell.
    fn runtime_exception_handler_get(&mut self) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let cell = unsafe { __elephc_eval_exception_handler_get() };
        Ok((!cell.is_null()).then(|| RuntimeCellHandle::from_raw(cell)))
    }

    impl_collection_call_ops!();
    impl_reflection_ops!();
    impl_construction_raw_ops!();
    impl_lifecycle_scalar_ops!();
    impl_numeric_string_ops!();

    /// Reads the compiled runtime's heap counters so eval reports the program's real heap.
    fn memory_usage_bytes(&mut self, peak: bool, real_usage: bool) -> Result<i64, EvalStatus> {
        let flag = i64::from(real_usage);
        Ok(unsafe {
            if peak {
                __elephc_eval_memory_get_peak_usage(flag)
            } else {
                __elephc_eval_memory_get_usage(flag)
            }
        })
    }

    /// Retains the original boxed handler stored in the compiled runtime's PCNTL table.
    fn pcntl_aot_signal_handler(
        &mut self,
        signal: i64,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let pointer = unsafe { __elephc_eval_pcntl_aot_signal_handler(signal) };
        if pointer.is_null() {
            Ok(None)
        } else {
            Self::handle(pointer).map(Some)
        }
    }
}
