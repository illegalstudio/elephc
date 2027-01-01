//! Purpose:
//! Implements the ext/posix eval operations backed by the shared PCNTL bridge: signal
//! delivery, terminal probing, identity queries, and the extension-local last error.
//!
//! Called from:
//! - The shared PCNTL evaluated-argument dispatcher.
//!
//! Key details:
//! - Errno state lives in the bridge, so eval and compiled code observe one `posix_get_last_error()`.
//! - Integer operands follow PHP's `int` parameter rules for the caller's mode (exact ints under
//!   `strict_types`, coercion otherwise) before any bridge call, so a refused `posix_kill()`
//!   operand throws instead of coercing to a process-group id.
//! - `posix_isatty()` resolves eval-owned streams to their host descriptor; host stream payloads
//!   below the eval namespace already are native descriptors.

use super::*;
use crate::stream_resources::EVAL_RESOURCE_PAYLOAD_BASE;

/// Evaluates one ext/posix builtin, or returns `None` for names owned by another family.
pub(super) fn eval_posix_result(
    name: &str,
    args: &[Option<EvaluatedCallArg>],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let result = match name {
        "posix_errno" | "posix_get_last_error" => {
            eval_posix_no_args(args)?;
            values.int(elephc_pcntl::elephc_posix_get_last_error())?
        }
        "posix_geteuid" => {
            eval_posix_no_args(args)?;
            values.int(elephc_pcntl::elephc_posix_geteuid())?
        }
        "posix_getpgrp" => {
            eval_posix_no_args(args)?;
            values.int(elephc_pcntl::elephc_posix_getpgrp())?
        }
        "posix_getpid" => {
            eval_posix_no_args(args)?;
            values.int(i64::from(std::process::id()))?
        }
        "posix_getpwuid" => {
            let arg = eval_pcntl_required_arg(args, 0)?.value;
            let uid = eval_int_param(arg, name, 1, "user_id", context, values)?;
            eval_posix_user_record(elephc_pcntl::posix_user_by_uid(uid), values)?
        }
        "posix_getpwnam" => eval_posix_user_by_name(args, context, values)?,
        "posix_isatty" => eval_posix_isatty(args, context, values)?,
        "posix_kill" => {
            // Both operands are validated before the bridge runs: a refused value must throw,
            // never coerce to pid 0 or -1 and signal a whole process group.
            let process_id = eval_pcntl_required_arg(args, 0)?.value;
            let process_id = eval_int_param(process_id, name, 1, "process_id", context, values)?;
            let signal = eval_pcntl_required_arg(args, 1)?.value;
            let signal = eval_int_param(signal, name, 2, "signal", context, values)?;
            match elephc_pcntl::elephc_posix_kill(process_id, signal) {
                elephc_pcntl::POSIX_KILL_PID_OUT_OF_RANGE => eval_throw_builtin_value_error(
                    elephc_pcntl::POSIX_KILL_PID_RANGE_MESSAGE,
                    context,
                    values,
                )?,
                status => values.bool_value(status == 1)?,
            }
        }
        "posix_strerror" => eval_pcntl_strerror(name, args, context, values)?,
        _ => return Ok(None),
    };
    Ok(Some(result))
}

/// Applies PHP string parameter binding, then looks up the resulting username bytes.
fn eval_posix_user_by_name(
    args: &[Option<EvaluatedCallArg>],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let arg = eval_pcntl_required_arg(args, 0)?.value;
    let callee = "posix_getpwnam";
    let param = Some("username");
    let ty = EvalParameterType::new(vec![EvalParameterTypeVariant::String], false);
    let text = if let Some(text) = eval_internal_null_argument(callee, 1, param, &ty, arg, context, values)? {
        text
    } else {
        eval_method_parameter_value_or_throw(callee, 1, param, &ty, arg, context, values)?
    };
    let bytes = values.string_bytes(text);
    if text != arg {
        release_expr_result(text, context, values)?;
    }
    eval_posix_user_record(elephc_pcntl::posix_user_by_name(&bytes?), values)
}

/// Builds the same ordered associative record as PHP, retaining non-UTF-8 field bytes.
fn eval_posix_user_record(
    record: Option<elephc_pcntl::PosixUserRecord>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(record) = record else {
        return values.bool_value(false);
    };
    let mut result = values.assoc_new(7)?;
    for (index, name) in ["name", "passwd", "uid", "gid", "gecos", "dir", "shell"].iter().enumerate() {
        let key = values.string(name)?;
        let value = match index {
            2 => values.int(record.uid)?,
            3 => values.int(record.gid)?,
            0 | 1 => values.string_bytes_value(record.text(index))?,
            _ => values.string_bytes_value(record.text(index - 2))?,
        };
        result = values.array_set(result, key, value)?;
    }
    Ok(result)
}

/// Rejects any supplied argument for a zero-parameter ext/posix builtin.
fn eval_posix_no_args(args: &[Option<EvaluatedCallArg>]) -> Result<(), EvalStatus> {
    if args.iter().any(Option::is_some) {
        return Err(EvalStatus::RuntimeFatal);
    }
    Ok(())
}

/// Probes an integer descriptor or stream resource and emits PHP's out-of-range warning.
fn eval_posix_isatty(
    args: &[Option<EvaluatedCallArg>],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let operand = eval_pcntl_required_arg(args, 0)?.value;
    let fd = if values.type_tag(operand)? == EVAL_TAG_RESOURCE {
        let fd = if eval_resource_is_closed(operand, context, values)? {
            None
        } else {
            let payload = eval_resource_payload(operand, values)?;
            if payload >= EVAL_RESOURCE_PAYLOAD_BASE {
                context.stream_resources().raw_fd(payload).map(i64::from)
            } else {
                Some(payload)
            }
        };
        match fd {
            Some(fd) => fd,
            None => {
                return eval_throw_type_error(
                    elephc_pcntl::POSIX_ISATTY_CLOSED_STREAM_MESSAGE,
                    context,
                    values,
                )
            }
        }
    } else {
        match eval_mode_int_param(operand, "posix_isatty", 1, "file_descriptor", context, values)? {
            Some(fd) => fd,
            None => {
                // PHP's own int|resource check warns and returns false instead of throwing, in strict
                // mode for every non-int scalar too.
                let given = eval_given_type_name(operand, context, values)?;
                values.warning(&format!(
                    "Warning: posix_isatty(): Argument #1 ($file_descriptor) must be of type int|resource, {given} given\n"
                ))?;
                return values.bool_value(false);
            }
        }
    };
    match elephc_pcntl::elephc_posix_isatty(fd) {
        elephc_pcntl::POSIX_ISATTY_FD_OUT_OF_RANGE => {
            values.warning(elephc_pcntl::POSIX_ISATTY_FD_RANGE_WARNING)?;
            values.bool_value(false)
        }
        status => values.bool_value(status == 1),
    }
}
