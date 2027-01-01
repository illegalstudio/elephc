//! Purpose:
//! Registers the shared `posix_pathconf` contract.
//!
//! Called from:
//! - The builtin registry.
//!
//! Key details:
//! - Queries the host filesystem through the POSIX bridge.

use super::posix::eval_pathconf_result;
use super::*;

eval_builtin! { contract: "posix_pathconf", area: Pcntl, direct: Pcntl, values: Pcntl }

/// Binds the pathname and selector before querying the filesystem.
pub(super) fn evaluate(
    args: &[Option<EvaluatedCallArg>],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    use elephc_pcntl::*;
    let function = "posix_pathconf";
    let operand = eval_pcntl_required_arg(args, 0)?.value;
    let param = Some("path");
    let ty = EvalParameterType::new(vec![EvalParameterTypeVariant::String], false);
    let text = if let Some(text) =
        eval_internal_null_argument(function, 1, param, &ty, operand, context, values)?
    {
        text
    } else {
        eval_method_parameter_value_or_throw(function, 1, param, &ty, operand, context, values)?
    };
    let path = values.string_bytes(text);
    if text != operand {
        release_expr_result(text, context, values)?;
    }
    let path = path?;
    let selector = eval_pcntl_required_arg(args, 1)?.value;
    let name = eval_int_param(selector, function, 2, "name", context, values)?;
    match posix_pathconf(&path, name) {
        PATHCONF_EMPTY_PATH => {
            let message = if crate::eval_php_profile::eval_php_version_id() < 80400 {
                PATHCONF_EMPTY_PATH_MESSAGE_83
            } else {
                PATHCONF_EMPTY_PATH_MESSAGE
            };
            eval_throw_builtin_value_error(message, context, values)
        }
        PATHCONF_NUL_IN_PATH => {
            eval_throw_builtin_value_error(PATHCONF_NUL_IN_PATH_MESSAGE, context, values)
        }
        result => eval_pathconf_result(result, values),
    }
}
