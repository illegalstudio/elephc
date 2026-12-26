//! Purpose:
//! PHP's array union (`$left + $right`) for operands evaluated by the interpreter.
//!
//! Called from:
//! - `super::evaluation::eval_binary_result()` when both operands of `+` are arrays.
//!
//! Key details:
//! - The left operand's entries come first and win; the right one only adds missing keys.
//! - Neither operand is modified. Every temporary key and value lease is released, also when a
//!   runtime operation fails.

use super::*;

/// Builds the union of two array cells into a new, owned array cell.
pub(super) fn eval_array_union_result(
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let capacity = values.array_len(left)?.saturating_add(values.array_len(right)?);
    let result = values.assoc_new(capacity)?;
    for (source, is_left) in [(left, true), (right, false)] {
        if let Err(status) = append_missing_entries(result, source, context, values) {
            let _ = release_expr_result(result, context, values);
            return Err(status);
        }
        // PHP starts from a copy of the left operand, which keeps its next free index.
        if is_left {
            if let Err(status) = values.array_copy_index_history(left, result) {
                let _ = release_expr_result(result, context, values);
                return Err(status);
            }
        }
    }
    Ok(result)
}

/// Copies each entry of `source` whose key `result` does not have yet.
fn append_missing_entries(
    result: RuntimeCellHandle,
    source: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for position in 0..values.array_len(source)? {
        let key = values.array_iter_key(source, position)?;
        let mut leases = vec![key];
        let copied = (|| {
            let exists = values.array_key_exists(key, result)?;
            leases.push(exists);
            if values.truthy(exists)? {
                return Ok(());
            }
            let value = values.array_get_for_structural_copy(source, key)?;
            leases.push(value);
            values.array_set(result, key, value).map(|_| ())
        })();
        let mut released = Ok(());
        for lease in leases {
            released = released.and(release_expr_result(lease, context, values));
        }
        copied.and(released)?;
    }
    Ok(())
}
