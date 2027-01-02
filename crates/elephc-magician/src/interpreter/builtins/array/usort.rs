//! Purpose:
//! Declarative eval registry entry for `usort`.
//!
//! Called from:
//! - `crate::interpreter::builtins::array`.
//!
//! Key details:
//! - Direct calls stay on the source-sensitive by-reference path.

use std::cmp::Ordering;

use super::super::super::*;
use super::sort_entries::{EvalSortEntry, EvalSortKeys, EvalSorted, eval_sorted_array};

eval_builtin! {
    contract: "usort",
    area: Array,
    direct: none,
    values: ArrayMutating,
}
/// Dispatches by-value callable eval calls for the `usort` array mutator.
pub(in crate::interpreter) fn eval_usort_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [array, callback] = evaluated_args else { return Err(EvalStatus::RuntimeFatal); };
    super::array_pop::eval_warn_array_by_value("usort", values)?;
    eval_user_sort_value_result("usort", *array, *callback, context, values)
}

/// Returns the dynamic callable result for by-value user-comparator sort calls.
pub(in crate::interpreter) fn eval_user_sort_value_result(
    name: &str,
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let replacement = eval_user_sort_replacement(name, array, callback, None, context, values)?;
    values.release(replacement.array)?;
    EvalSorted::rethrow(replacement.threw)?;
    values.bool_value(true)
}

/// Builds the sorted replacement array with optional lexical scope for callback names.
pub(in crate::interpreter) fn eval_user_sort_replacement(
    name: &str,
    array: RuntimeCellHandle,
    callback: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalSorted, EvalStatus> {
    let callback = eval_callable_with_optional_scope(callback, context, lexical_scope, values)?;
    let mut threw = false;
    let array = callback.with_values(context, values, |callback, context, values| {
        let keys = if name == "usort" { EvalSortKeys::Reindex } else { EvalSortKeys::Preserve };
        // As in PHP, one flag for all sorts: a sort started by a comparator resets it.
        context.user_sort_bool_warned = false;
        let mut comparator = EvalUserComparator { name, callback };
        let sorted = eval_sorted_array(array, keys, values, |left, right, threw, values| {
            // A callback is not called once one call threw, which leaves positions to decide.
            if threw { return Ok(Ordering::Equal); }
            comparator.compare(left, right, context, values)
        })?;
        threw = sorted.threw;
        Ok(sorted.array)
    })?;
    Ok(EvalSorted { array, threw })
}

/// A PHP comparator callback together with the state one sort keeps about it.
struct EvalUserComparator<'a> {
    /// Sorting function, which selects the compared operands and names the deprecation.
    name: &'a str,
    callback: &'a EvaluatedCallable,
}

impl EvalUserComparator<'_> {
    /// Orders two entries through the callback, with PHP's fallback for a boolean answer.
    ///
    /// A callback written as `return $a > $b;` answers `false` for both "less" and "equal", so
    /// PHP asks again with the operands swapped to tell them apart.
    fn compare(
        &mut self,
        left: &EvalSortEntry,
        right: &EvalSortEntry,
        context: &mut ElephcEvalContext,
        values: &mut impl RuntimeValueOps,
    ) -> Result<Ordering, EvalStatus> {
        let (left, right) =
            if self.name == "uksort" { (left.key, right.key) } else { (left.value, right.value) };
        let (order, boolean) = self.call(left, right, context, values)?;
        if boolean && !context.user_sort_bool_warned {
            context.user_sort_bool_warned = true;
            values.warning(&format!(
                "Deprecated: {}(): Returning bool from comparison function is deprecated, \
                 return an integer less than, equal to, or greater than zero",
                self.name
            ))?;
        }
        if !boolean || order == Ordering::Greater { return Ok(order); }
        Ok(self.call(right, left, context, values)?.0.reverse())
    }

    /// Calls back once and returns the sign of the answer and whether it was a boolean.
    fn call(
        &self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
        context: &mut ElephcEvalContext,
        values: &mut impl RuntimeValueOps,
    ) -> Result<(Ordering, bool), EvalStatus> {
        let answer =
            eval_evaluated_callable_with_values(self.callback, vec![left, right], context, values)?;
        let order = values.type_tag(answer).and_then(|tag| {
            // An explicit `(int)` cast: a fractional float is truncated without a deprecation.
            let word = values.cast_int(answer)?;
            let order = values.raw_value_word(word).map(|word| (word as i64).cmp(&0));
            values.release(word)?;
            Ok((order?, tag == EVAL_TAG_BOOL))
        });
        let released =
            if answer.is_borrowed() { Ok(()) } else { eval_release_value(context, values, answer) };
        let order = order?;
        released?;
        Ok(order)
    }
}

/// Evaluates direct by-reference user-comparator sort calls and writes back the array.
pub(in crate::interpreter) fn eval_user_sort_declared_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let modes = CallArgumentModes::for_builtin(name);
    with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |args, context, scope, values| {
        eval_dynamic_user_sort_call(name, &args, Some(scope), context, values)?
            .ok_or(EvalStatus::RuntimeFatal)
    })
}
