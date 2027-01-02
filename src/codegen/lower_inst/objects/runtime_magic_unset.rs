//! Purpose:
//! Calls `__unset` for a runtime property name the receiver's class does not hold.
//!
//! Called from:
//! - Runtime-name `unset()` on known and boxed Mixed receivers.
//!
//! Key details:
//! - The caller staged the receiver at offset 16 and the name at offset 0 of a 32-byte frame,
//!   which stays in place for the ordinary removal that follows.
//! - PHP asks `__unset` only for a name without storage the scope can reach, and never while it
//!   already runs for the same object and name.

use super::magic_calls::emit_magic_call_or_branch;
use super::runtime_magic_reads::{emit_runtime_hash_probe, emit_runtime_magic_accessor_args};
use super::*;
use crate::codegen_support::runtime::MagicGuardKind;
use crate::types::PropertyNameResolution;

/// Bytes of the frame that holds the receiver and the name.
const FRAME_BYTES: usize = 32;
/// Offset of the receiver in that frame.
const RECEIVER_OFFSET: usize = 16;

/// Returns whether an instance of `static_class`, or any object when it is `None`, can have a
/// class that declares `__unset`.
pub(super) fn may_call_magic_unset(ctx: &FunctionContext<'_>, static_class: Option<&str>) -> bool {
    !magic_unset_classes(ctx, static_class).is_empty()
}

/// Returns the classes that declare `__unset` and that the receiver can have, by class id.
fn magic_unset_classes(ctx: &FunctionContext<'_>, static_class: Option<&str>) -> Vec<String> {
    let key = php_symbol_key("__unset");
    let classes = &ctx.module.class_infos;
    let mut names = classes
        .iter()
        .filter(|(name, info)| {
            info.methods.contains_key(&key)
                && static_class.is_none_or(|parent| {
                    let parent = parent.trim_start_matches('\\');
                    name.as_str() == parent || crate::types::class_inherits_from(classes, name, parent)
                })
        })
        .map(|(name, info)| (info.class_id, name.clone()))
        .collect::<Vec<_>>();
    names.sort();
    names.into_iter().map(|(_, name)| name).collect()
}

/// Calls the `__unset` of the staged receiver when PHP would for the staged name, releases the
/// frame and continues at `done`. Falls through, with the frame in place, for an ordinary removal.
pub(super) fn emit_runtime_magic_unset(
    ctx: &mut FunctionContext<'_>,
    static_class: Option<&str>,
    done: &str,
) -> Result<()> {
    let ordinary = ctx.next_label("magic_unset_ordinary");
    for class_name in magic_unset_classes(ctx, static_class) {
        let next = ctx.next_label("magic_unset_next_class");
        let matched = ctx.next_label("magic_unset_class");
        let info = &ctx.module.class_infos[&class_name];
        let class_id = info.class_id;
        let mut visible = info
            .properties
            .iter()
            .map(|(name, _)| name.clone())
            .filter(|name| {
                matches!(
                    resolve_property_name_in_current_scope(ctx, &class_name, name),
                    PropertyNameResolution::Visible | PropertyNameResolution::ScopePrivate { .. }
                )
            })
            .collect::<Vec<_>>();
        visible.sort();
        visible.dedup();

        emit_branch_if_stacked_object_class_matches(ctx, class_id, RECEIVER_OFFSET, &matched);
        abi::emit_jump(ctx.emitter, &next);
        ctx.emitter.label(&matched);
        for property in &visible {
            emit_branch_if_dynamic_name_matches(ctx, property, &ordinary);
        }
        if let Some(offset) = dynamic_property_hash_offset_for_class(ctx, &class_name, "")? {
            emit_runtime_hash_probe(ctx, offset, RECEIVER_OFFSET, 0, &ordinary);
        }
        let target = resolve_method_call_target(ctx, &class_name, "__unset", 2)?;
        emit_runtime_magic_accessor_args(ctx, RECEIVER_OFFSET, 0);
        emit_magic_call_or_branch(ctx, &target, MagicGuardKind::Unset, &ordinary)?;
        abi::emit_release_temporary_stack(ctx.emitter, FRAME_BYTES);
        abi::emit_jump(ctx.emitter, done);
        ctx.emitter.label(&next);
    }
    ctx.emitter.label(&ordinary);
    Ok(())
}
