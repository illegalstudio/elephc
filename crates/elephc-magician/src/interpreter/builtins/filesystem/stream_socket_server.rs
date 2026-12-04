//! Purpose:
//! Declarative eval registry entry and implementation for `stream_socket_server`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Opened listeners enter eval's normal stream table.

eval_builtin! {
    contract: "stream_socket_server",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use super::*;

/// Evaluates `stream_socket_server($address[, &$error_code, &$error_message])`.
///
/// The trailing by-reference outputs are write-only on PHP's failure path; this adapter shares
/// the AOT lowering's contract and evaluates them for their side effects without writing back.
pub(in crate::interpreter) fn eval_stream_socket_server_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some((address, outputs)) = args.split_first() else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let address = eval_expr(address, context, scope, values)?;
    for output in outputs {
        eval_expr(output, context, scope, values)?;
    }
    eval_stream_socket_server_result(address, context, values)
}

/// Opens a listener from an already evaluated address argument.
pub(in crate::interpreter) fn eval_stream_socket_server_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some((address, _outputs)) = evaluated_args.split_first() else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_stream_socket_server_result(*address, context, values)
}

/// Opens a TCP listener resource.
pub(in crate::interpreter) fn eval_stream_socket_server_result(
    address: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let address = eval_path_string(address, values)?;
    match context.stream_resources_mut().open_tcp_listener(&address) {
        Some(id) => values.resource(id),
        None => values.bool_value(false),
    }
}
