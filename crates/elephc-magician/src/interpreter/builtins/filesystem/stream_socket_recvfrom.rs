//! Purpose:
//! Declarative eval registry entry and implementation for `stream_socket_recvfrom`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//! - `crate::interpreter::expressions::eval_call()` for address writeback.
//!
//! Key details:
//! - Reads delegate to `fread`, while optional address writeback uses tracked
//!   remote endpoint metadata from eval's stream table.

eval_builtin! {
    contract: "stream_socket_recvfrom",
    area: Filesystem,
    direct: none,
    values: Filesystem,
}

use super::super::super::*;

/// Evaluates a positional `stream_socket_recvfrom()` call without writable address output.
pub(in crate::interpreter) fn eval_stream_socket_recvfrom_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(2..=4).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let args = args.iter().collect::<Vec<_>>();
    with_eval_operands(&args, context, scope, values, |arguments, context, _, values| {
        eval_stream_socket_recvfrom_declared_values_result(arguments, context, values)
    })
}

/// Reads bytes from already evaluated socket receive arguments.
pub(in crate::interpreter) fn eval_stream_socket_recvfrom_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(2..=4).contains(&evaluated_args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    if evaluated_args.len() >= 4 {
        values.warning(
            "stream_socket_recvfrom(): Argument #4 ($address) must be passed by reference, value given",
        )?;
    }
    eval_stream_socket_recvfrom_result(evaluated_args[0], evaluated_args[1], context, values)
}

/// Evaluates `stream_socket_recvfrom()` over full eval call metadata.
pub(in crate::interpreter) fn eval_builtin_stream_socket_recvfrom_call(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_call_arguments(args, context, scope, values, |evaluated_args, context, _, values| {
        let (bound, _) = bind_evaluated_ref_builtin_args(
            &["socket", "length", "flags", "address"],
            &evaluated_args,
            false,
        )?;
        let socket = required_evaluated_ref_arg(&bound, 0)?;
        let length = required_evaluated_ref_arg(&bound, 1)?;
        let address_target = optional_evaluated_ref_arg(&bound, 3)
            .map(|arg| arg.ref_target.clone().ok_or(EvalStatus::RuntimeFatal))
            .transpose()?;
        let (result, address) = eval_stream_socket_recvfrom_with_address_result(
            socket.value,
            length.value,
            context,
            values,
        )?;
        eval_write_recvfrom_address(address_target.as_ref(), address, context, values)?;
        Ok(result)
    })
}

/// Reads bytes from a connected socket stream.
pub(in crate::interpreter) fn eval_stream_socket_recvfrom_result(
    stream: RuntimeCellHandle,
    length: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::fread::eval_fread_result(stream, length, context, values)
}

/// Reads bytes from a connected socket stream and returns the tracked remote endpoint name.
pub(in crate::interpreter) fn eval_stream_socket_recvfrom_with_address_result(
    stream: RuntimeCellHandle,
    length: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, Option<String>), EvalStatus> {
    let id = super::stream_socket_get_name::eval_socket_resource_id(stream, values)?;
    let address = context.stream_resources().socket_name(id, true);
    let result = super::fread::eval_fread_result(stream, length, context, values)?;
    Ok((result, address))
}

/// Writes `$address` like php: null when the socket reports no sender, else the address string.
pub(in crate::interpreter) fn eval_write_recvfrom_address(
    target: Option<&EvalReferenceTarget>,
    address: Option<String>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(target) = target else {
        return Ok(());
    };
    let value = match address {
        Some(address) => values.string(&address)?,
        None => values.null()?,
    };
    eval_write_direct_ref_target(target, value, context, values, Some(ScopeCellOwnership::Owned))
}
