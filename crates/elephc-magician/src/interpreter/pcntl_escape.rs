//! Purpose:
//! Detects eval-owned PCNTL callables nested in values crossing back into AOT storage.
//!
//! Called from:
//! - Eval execution-result validation and the generated scope-reload ABI validator.
//!
//! Key details:
//! - Arrays and objects are walked transitively with identity guards for cyclic graphs.
//! - Container reads return owned cells, which the scan releases on every exit path.

use std::collections::HashSet;

use super::*;
use crate::runtime_hooks::owner_frames::{
    RuntimeOwnerSlot, with_consumed_runtime_cell, with_mutable_runtime_owners, with_runtime_owners,
};
use elephc_memoir::runtime_owners::{
    CleanupErrorPolicy, ReleaseOrder, RuntimeOwnerBatch,
};

/// Returns whether a value graph contains a callable whose metadata belongs to another eval context.
pub(crate) fn value_contains_foreign_pcntl_callable(
    root: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let mut pending = RuntimeOwnerBatch::empty();
    let current = RuntimeOwnerSlot::new(root.borrowed());
    let mut visited = HashSet::new();
    with_mutable_runtime_owners(&mut pending, |pending| with_runtime_owners(&current, || loop {
        let value = current.borrowed();
        if context.pcntl_foreign_callable_owner(value).is_some() {
            release_walk_values(&current, pending, values);
            return Ok(true)
        }
        let tag = match values.type_tag(value) {
            Ok(tag) => tag,
            Err(status) => {
                release_walk_values(&current, pending, values);
                return Err(status)
            }
        };
        match tag {
            EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => {
                let identity = match values.raw_value_word(value) {
                    Ok(identity) => identity,
                    Err(status) => {
                        release_walk_values(&current, pending, values);
                        return Err(status)
                    }
                };
                if !visited.insert((tag, identity)) {
                    release_walk_value(&current, values);
                    if !advance_walk_value(&current, pending) { return Ok(false); }
                    continue
                }
                let len = match values.array_len(value) {
                    Ok(len) => len,
                    Err(status) => {
                        release_walk_values(&current, pending, values);
                        return Err(status)
                    }
                };
                for position in 0..len {
                    let nested = match array_walk_entry(value, position, context, values) {
                        Ok(nested) => nested,
                        Err(status) => {
                            release_walk_values(&current, pending, values);
                            return Err(status)
                        }
                    };
                    pending.push(nested);
                }
            }
            EVAL_TAG_OBJECT => {
                let identity = match values.object_identity(value) {
                    Ok(identity) => identity,
                    Err(status) => {
                        release_walk_values(&current, pending, values);
                        return Err(status)
                    }
                };
                if context
                    .closure_object_target(identity)
                    .is_some_and(|target| target.contains_foreign_context())
                {
                    release_walk_values(&current, pending, values);
                    return Ok(true)
                }
                if !visited.insert((tag, identity)) {
                    release_walk_value(&current, values);
                    if !advance_walk_value(&current, pending) { return Ok(false); }
                    continue
                }
                let class_name = match eval_debug_object_class_name(
                    value,
                    Some(identity),
                    context,
                    values,
                ) {
                    Ok(class_name) => class_name,
                    Err(status) => {
                        release_walk_values(&current, pending, values);
                        return Err(status)
                    }
                };
                let properties = match eval_debug_object_properties(
                    value,
                    Some(identity),
                    &class_name,
                    context,
                    values,
                ) {
                    Ok(properties) => properties,
                    Err(status) => {
                        release_walk_values(&current, pending, values);
                        return Err(status)
                    }
                };
                pending.append(properties.into_values());
            }
            _ => {}
        }
        release_walk_value(&current, values);
        if !advance_walk_value(&current, pending) { return Ok(false); }
    }))
}

/// Keeps the key and its child visible until the child can enter the walk's pending inventory.
fn array_walk_entry<V: RuntimeValueOps>(
    array: RuntimeCellHandle,
    position: usize,
    context: &ElephcEvalContext,
    values: &mut V,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.array_iter_key(array, position)?;
    let nested = RuntimeOwnerSlot::empty();
    with_runtime_owners(&nested, || {
        let read = with_consumed_runtime_cell(key, values, |values, key| {
            nested.publish(array_walk_value(array, key, context, values)?);
            Ok(())
        }, V::release);
        nested.finish(read, |value| values.release(value))
    })
}

/// Reads the stored array cell when its pointer carries foreign-callable metadata.
fn array_walk_value(
    array: RuntimeCellHandle,
    key: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let stored = values.array_get_preserving_references(array, key)?;
    if context.pcntl_foreign_callable_owner(stored).is_some() {
        return Ok(stored);
    }
    crate::runtime_hooks::owner_frames::detach_container_read_owner(stored, values)
}

/// Releases one container-read result when the graph walker owns it.
fn release_walk_value(
    value: &RuntimeOwnerSlot,
    values: &mut impl RuntimeValueOps,
) {
    let value = value.take();
    if !value.is_borrowed() && !value.is_null() {
        let _ = values.release(value);
    }
}

/// Transfers the newest queued owner into the published current-value slot.
fn advance_walk_value(current: &RuntimeOwnerSlot, pending: &mut RuntimeOwnerBatch) -> bool {
    pending.pop_into(current)
}

/// Releases the current value and all queued container-read results after an early exit.
fn release_walk_values(
    current: &RuntimeOwnerSlot,
    pending: &RuntimeOwnerBatch,
    values: &mut impl RuntimeValueOps,
) {
    release_walk_value(current, values);
    let _: Result<(), std::convert::Infallible> = pending.release(
        ReleaseOrder::Forward,
        CleanupErrorPolicy::Ignore,
        |value| {
            if !value.is_borrowed() { let _ = values.release(value); }
            Ok(())
        },
    );
}
