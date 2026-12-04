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
use elephc_builtin_contract::callable_abi::{
    CallableParameterViewV1, CallableSignatureViewV1, NO_VARIADIC_PARAMETER,
};
use elephc_builtin_contract::output_abi::OutputAction;
use crate::errors::EvalStatus;
use crate::eval_ir::EvalBinOp;
use crate::interpreter::{
    NativeCallableParameterMetadata, NativeCallableSignatureMetadata, RuntimeValueOps,
};
use crate::value::{RuntimeCell, RuntimeCellHandle};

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
    /// Gives callbacks and new resource cells the same origin as their interpreter operation.
    fn with_eval_context<R>(
        &mut self,
        context: &mut crate::abi::ElephcEvalContext,
        operation: impl FnOnce(&mut crate::abi::ElephcEvalContext, &mut Self) -> R,
    ) -> R {
        let mut adapter = Self { context, native_class_scope: self.native_class_scope.clone() };
        operation(context, &mut adapter)
    }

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

    /// Marks the canonical cell and native inventory closed after Magician released its handle.
    fn resource_closed(&mut self, resource: RuntimeCellHandle) -> Result<(), EvalStatus> {
        if let Some(context) = unsafe { self.context.cast_mut().as_mut() } {
            let payload = self.raw_value_word(resource)? as i64;
            context.resource_context_mut(payload).stream_resources_mut().forget_resource_type(payload);
        }
        unsafe { __elephc_eval_resource_state(resource.as_ptr(), -1); }
        Ok(())
    }

    /// Keeps trigger_error's precise level and avoids redispatching default formatted text.
    fn warning_unhandled(&mut self, message: &str) -> Result<(), EvalStatus> {
        unsafe { __elephc_eval_warning_raw(message.as_ptr(), message.len() as u64); }
        Ok(())
    }

    /// Hands a default-path diagnostic to the host's `error_get_last()` record.
    fn record_last_error(&mut self, level: i64, message: &str, file: &str, line: i64) -> Result<(), EvalStatus> {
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
        let arg_array = super::owner_frames::RuntimeOwnerSlot::new(self.array_new(args.len())?);
        super::owner_frames::with_runtime_owners(&arg_array, || {
            for (index, value) in args.iter().copied().enumerate() {
                let owners = elephc_memoir::runtime_owners::StagedRuntimeOwners::default();
                super::owner_frames::with_runtime_owners(&owners, || {
                    let key = owners.stage(
                        self.int(i64::try_from(index).map_err(|_| EvalStatus::RuntimeFatal)?)?,
                    );
                    let retained = owners.stage(self.retain(value)?);
                    let stored = self.array_set(
                        arg_array.borrowed(),
                        key.borrowed(),
                        retained.borrowed(),
                    );
                    let cleanup = owners.take_all().release(
                        elephc_memoir::runtime_owners::ReleaseOrder::Forward,
                        elephc_memoir::runtime_owners::CleanupErrorPolicy::First,
                        |owner| self.release(owner),
                    );
                    let stored = stored?;
                    cleanup?;
                    arg_array.update_receiver(stored);
                    Ok(())
                })?;
            }
            let mut result = std::ptr::null_mut();
            let mut invoked = 0u64;
            let status = unsafe {
                __elephc_eval_error_handler_dispatch(
                    level,
                    arg_array.borrowed().as_ptr(),
                    &mut result,
                    &mut invoked,
                )
            };
            let result = (!result.is_null()).then(|| {
                super::owner_frames::RuntimeOwnerSlot::new(RuntimeCellHandle::from_raw(result))
            });
            super::owner_frames::with_runtime_owners(&result, || {
                if let Err(cleanup_status) = self.release(arg_array.take()) {
                    if let Some(result) = result.as_ref() { let _ = self.release(result.take()); }
                    return Err(cleanup_status);
                }
                if status == EvalStatus::UncaughtThrowable.code() {
                    if let Some(result) = result.as_ref() { let _ = self.release(result.take()); }
                    let thrown = self.take_pending_native_throwable()
                        .ok_or(EvalStatus::RuntimeFatal)?;
                    self.schedule_pending_throw(thrown)?;
                    return Err(EvalStatus::UncaughtThrowable);
                }
                if status != EvalStatus::Ok.code() {
                    if let Some(result) = result.as_ref() { let _ = self.release(result.take()); }
                    return Err(EvalStatus::RuntimeFatal);
                }
                if invoked == 0 {
                    if let Some(result) = result.as_ref() { self.release(result.take())?; }
                    return Ok(None);
                }
                result.as_ref().map(|result| result.take()).map(Some)
                    .ok_or(EvalStatus::RuntimeFatal)
            })
        })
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
