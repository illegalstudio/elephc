//! Purpose:
//! Registers the shared `posix_fpathconf` contract.
//!
//! Called from:
//! - The builtin registry.
//!
//! Key details:
//! - Queries the host filesystem through the POSIX bridge.

use super::posix::{eval_pathconf_result, eval_posix_stream_fd};
use super::*;

eval_builtin! { contract: "posix_fpathconf", area: Pcntl, direct: Pcntl, values: Pcntl }

/// Accepts an integer or stream resource and queries its filesystem limit.
pub(super) fn evaluate(
    args: &[Option<EvaluatedCallArg>],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    use elephc_pcntl::*;
    let function = "posix_fpathconf";
    let selector = eval_pcntl_required_arg(args, 1)?.value;
    let name = eval_int_param(selector, function, 2, "name", context, values)?;
    let operand = eval_pcntl_required_arg(args, 0)?.value;
    let fd = if values.type_tag(operand)? == EVAL_TAG_RESOURCE {
        let Some(fd) = eval_posix_stream_fd(operand, context, values)? else {
            return eval_throw_type_error(FPATHCONF_CLOSED_STREAM_MESSAGE, context, values);
        };
        fd
    } else {
        let Some(fd) = eval_mode_int_param(operand, function, 1, "file_descriptor", context, values)? else {
            let given = eval_given_type_name(operand, context, values)?;
            return eval_throw_type_error(
                &format!("{function}(): Argument #1 ($file_descriptor) must be of type int|resource, {given} given"),
                context,
                values,
            );
        };
        fd
    };
    let check_range = crate::eval_php_profile::eval_php_version_id() >= 80500;
    let result = elephc_posix_fpathconf(fd, name, i64::from(check_range));
    if result == FPATHCONF_FD_OUT_OF_RANGE {
        values.warning(FPATHCONF_FD_RANGE_WARNING)?;
        return values.bool_value(false);
    }
    eval_pathconf_result(result, values)
}
