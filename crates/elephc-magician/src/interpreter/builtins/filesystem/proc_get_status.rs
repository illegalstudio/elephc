//! Purpose:
//! Declarative eval registry entry and implementation for `proc_get_status`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem` direct and by-value dispatch.
//!
//! Key details:
//! - The array has php 8.5's nine keys in php's order. The status table in `elephc_proc` owns the
//!   wait semantics: a normal exit is cached and repeated, a signal death is reported once.

eval_builtin! {
    contract: "proc_get_status",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use crate::interpreter::collection_builder::EvalArrayBuilder;

/// Dispatches direct eval calls for `proc_get_status` through the area dispatcher.
pub(in crate::interpreter) fn eval_proc_get_status_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [process] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let process = eval_expr(process, context, scope, values)?;
    eval_proc_get_status_result(process, context, values)
}

/// Dispatches evaluated-argument calls for `proc_get_status` through the area dispatcher.
pub(in crate::interpreter) fn eval_proc_get_status_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [process] => eval_proc_get_status_result(*process, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Polls the child without blocking and builds the status array.
pub(in crate::interpreter) fn eval_proc_get_status_result(
    process: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id =
        super::proc_open::eval_process_handle_id("proc_get_status", process, context, values)?;
    let native = context.stream_resources_mut().process_native_id(id).ok_or(EvalStatus::RuntimeFatal)?;
    if elephc_proc::elephc_proc_poll(native) == 0 {
        return values.bool_value(false);
    }
    let field = |selector| elephc_proc::elephc_proc_status_field(native, i64::from(selector));
    let pid = elephc_proc::elephc_proc_pid(native);
    // SAFETY: the bridge answers a NUL-terminated thread-local copy that stays valid until its
    // next `elephc_proc_command` call on this thread; it is copied out immediately.
    let command = unsafe { std::ffi::CStr::from_ptr(elephc_proc::elephc_proc_command(native)) }
        .to_string_lossy()
        .into_owned();
    let mut result = EvalArrayBuilder::assoc(values, 9)?;
    result.string("command", |values| values.string(&command))?;
    result.string("pid", |values| values.int(pid))?;
    result.string("cached", |values| values.bool_value(field(elephc_proc::FIELD_CACHED) != 0))?;
    result.string("running", |values| values.bool_value(field(elephc_proc::FIELD_RUNNING) != 0))?;
    result.string("signaled", |values| values.bool_value(field(elephc_proc::FIELD_SIGNALED) != 0))?;
    result.string("stopped", |values| values.bool_value(field(elephc_proc::FIELD_STOPPED) != 0))?;
    result.string("exitcode", |values| values.int(field(elephc_proc::FIELD_EXITCODE)))?;
    result.string("termsig", |values| values.int(field(elephc_proc::FIELD_TERMSIG)))?;
    result.string("stopsig", |values| values.int(field(elephc_proc::FIELD_STOPSIG)))?;
    Ok(result.finish())
}
