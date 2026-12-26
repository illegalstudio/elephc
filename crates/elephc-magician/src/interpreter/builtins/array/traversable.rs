//! Purpose:
//! Steps through a `Traversable` object for the builtins that consume one whole.
//!
//! Called from:
//! - `iterator_to_array()` and `iterator_count()` in interpreted code.
//!
//! Key details:
//! - `IteratorAggregate` is unwrapped first; the visitor reads the current key and value itself.

use super::super::super::*;

/// Calls `visit` once per element of `object`, positioned on that element.
pub(super) fn eval_each_traversable<V: RuntimeValueOps>(
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    mut visit: impl FnMut(RuntimeCellHandle, &mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    if !eval_foreach_object_is_a(object, "Iterator", context, values)? {
        if !eval_foreach_object_is_a(object, "IteratorAggregate", context, values)? {
            return eval_throw_type_error(
                "Argument #1 ($iterator) must be of type Traversable|array",
                context,
                values,
            );
        }
        let inner = eval_aggregate_iterator(object, context, values)?;
        let walked = eval_each_traversable(inner, context, values, visit);
        let released = eval_release_value(context, values, inner);
        return walked.and(released);
    }
    let rewound = eval_traversal_rewind(object, context, values)?;
    eval_release_value(context, values, rewound)?;
    loop {
        let valid = eval_method_call_result(object, "valid", Vec::new(), context, values)?;
        let more = values.truthy(valid);
        eval_release_value(context, values, valid)?;
        if !more? {
            return Ok(());
        }
        visit(object, context, values)?;
        let advanced = eval_method_call_result(object, "next", Vec::new(), context, values)?;
        eval_release_value(context, values, advanced)?;
    }
}
