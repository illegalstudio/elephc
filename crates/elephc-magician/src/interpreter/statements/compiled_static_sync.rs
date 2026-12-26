//! Purpose:
//! Publishes writes through a PHP reference to the compiled static properties that share it.
//!
//! Called from:
//! - Every interpreted write that replaces the value of a persistent reference cell.
//!
//! Key details:
//! - A compiled static keeps its own native storage, so eval copies the new value into it.
//! - Eval-declared statics read the reference cell itself and need no publication.

use super::*;

/// Copies the current value of `reference` into every compiled static property bound to it.
pub(in crate::interpreter) fn publish_reference_to_compiled_statics(
    reference: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let mut holders = context.static_properties_referencing(reference);
    holders.retain(|(_, class, _)| context.class(class).is_none());
    for (_, class, (_, property)) in holders {
        // A plain copy: storing the reference cell itself could make it its own target.
        let value = copy_scope_value(reference, context, values)?;
        let stored = eval_with_native_bridge_scope(&class, context, values, |values| {
            values.static_property_set(&class, &property, value)
        });
        eval_release_value(context, values, value)?;
        stored?;
    }
    Ok(())
}
