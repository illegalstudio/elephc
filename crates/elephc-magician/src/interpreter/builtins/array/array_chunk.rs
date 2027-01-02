//! Purpose:
//! Declarative eval registry entry for `array_chunk`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Runtime behavior stays delegated to the non-mutating array hook.
//! - The parameter list mirrors PHP's
//!   `array_chunk(array $array, int $length, bool $preserve_keys = false)` and must stay
//!   shape-identical to the static registry declaration, which the builtin parity gate asserts.
//! - Without `$preserve_keys` every chunk is a list, string keys included, and a `$length`
//!   below one is PHP's catchable `ValueError`, matching the compiled helper (#1295).

use super::super::super::*;

eval_builtin! {
    contract: "array_chunk",
    area: Array,
    direct: Array,
    values: Array,
}
/// Dispatches direct eval calls for the `array_chunk` array builtin.
pub(in crate::interpreter) fn eval_array_chunk_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_array_chunk(args, context, scope, values)
}

/// Dispatches evaluated-argument eval calls for the `array_chunk` array builtin.
pub(in crate::interpreter) fn eval_array_chunk_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [array, length] => eval_array_chunk_result(*array, *length, false, context, values),
        [array, length, preserve_keys] => {
            let preserve_keys = values.truthy(*preserve_keys)?;
            eval_array_chunk_result(*array, *length, preserve_keys, context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `array_chunk()` over array, chunk-size, and preserve-keys expressions.
pub(in crate::interpreter) fn eval_builtin_array_chunk(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // The evaluated argument handles are owned by this dispatcher (borrow-marked
    // reads no-op on release) and are retired once the call no longer needs them.
    let mut evaluated = Vec::new();
    let built: Result<RuntimeCellHandle, EvalStatus> = (|| {
        match args {
            [array, length] => {
                let array = eval_expr(array, context, scope, values)?;
                evaluated.push(array);
                let length = eval_expr(length, context, scope, values)?;
                evaluated.push(length);
                eval_array_chunk_result(array, length, false, context, values)
            }
            [array, length, preserve_keys] => {
                let array = eval_expr(array, context, scope, values)?;
                evaluated.push(array);
                let length = eval_expr(length, context, scope, values)?;
                evaluated.push(length);
                let preserve_keys = eval_expr(preserve_keys, context, scope, values)?;
                evaluated.push(preserve_keys);
                let preserve_keys = values.truthy(preserve_keys)?;
                eval_array_chunk_result(array, length, preserve_keys, context, values)
            }
            _ => Err(EvalStatus::RuntimeFatal),
        }
    })();
    let mut cleanup = Ok(());
    for handle in evaluated {
        let released = release_expr_result(handle, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    built.and_then(|result| cleanup.map(|()| result))
}

/// Builds an `array_chunk()` result as nested reindexed or key-preserving chunks.
///
/// PHP renumbers every chunk from zero, string keys included, unless `$preserve_keys` is
/// truthy, in which case each chunk keeps the source keys of its own window. The outer array
/// is always a list. A `$length` below one raises PHP's catchable `ValueError` before any
/// chunk is built.
pub(in crate::interpreter) fn eval_array_chunk_result(
    array: RuntimeCellHandle,
    length: RuntimeCellHandle,
    preserve_keys: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let chunk_size = eval_int_value(length, values)?;
    if chunk_size <= 0 {
        return eval_throw_builtin_value_error(
            "array_chunk(): Argument #2 ($length) must be greater than 0",
            context,
            values,
        );
    }
    let chunk_size = usize::try_from(chunk_size).map_err(|_| EvalStatus::RuntimeFatal)?;
    let len = values.array_len(array)?;
    let chunk_count = len.div_ceil(chunk_size);
    let mut result = values.array_new(chunk_count)?;
    // The iteration keys, element reads, fresh target keys, per-chunk result
    // keys and the chunk arrays themselves are owned handles; array_set borrows
    // key and value while storage retains its own value ref, so all of them are
    // retired after the build on every path. A preserved key IS the target key
    // (aliased), so it is retired exactly once through the operand list.
    let mut operands = Vec::new();
    let built: Result<(), EvalStatus> = (|| {
        for chunk_index in 0..chunk_count {
            let start = chunk_index * chunk_size;
            let end = usize::min(start + chunk_size, len);
            let mut chunk = if preserve_keys {
                values.assoc_new(end - start)?
            } else {
                values.array_new(end - start)?
            };
            let mut next_key = 0_i64;
            for source_position in start..end {
                let key = values.array_iter_key(array, source_position)?;
                operands.push(key);
                let value = values.array_get(array, key)?;
                operands.push(value);
                let target_key = if preserve_keys {
                    key
                } else {
                    let target_key = values.int(next_key)?;
                    operands.push(target_key);
                    next_key += 1;
                    target_key
                };
                chunk = values.array_set(chunk, target_key, value)?;
            }
            let result_key = i64::try_from(chunk_index).map_err(|_| EvalStatus::RuntimeFatal)?;
            let result_key = values.int(result_key)?;
            operands.push(result_key);
            result = values.array_set(result, result_key, chunk)?;
            operands.push(chunk);
        }
        Ok(())
    })();
    let mut cleanup = Ok(());
    for operand in operands {
        let released = release_expr_result(operand, context, values);
        if cleanup.is_ok() {
            cleanup = released;
        }
    }
    match (built, cleanup) {
        (Ok(()), Ok(())) => Ok(result),
        (Err(status), _) | (Ok(()), Err(status)) => {
            let _ = eval_release_value(context, values, result);
            Err(status)
        }
    }
}
