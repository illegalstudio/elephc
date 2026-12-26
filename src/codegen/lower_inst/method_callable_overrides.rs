//! Purpose:
//! Selects the method `$object->method(...)` binds when subclasses override it.
//!
//! Called from:
//! - Instance-method callable creation in `callable_descriptors`.
//! - The direct-call shortcuts for such callables (`callables::instance_expr` and the array
//!   callback wrappers), which dispatch through the vtable when an override exists.
//!
//! Key details:
//! - PHP resolves the method when the callable is created, from the receiver's runtime class.
//! - Each override binds its own descriptor, so names, defaults, by-reference flags and string
//!   ownership come from the method that runs.
//! - A private method is never overridden. An eval-declared subclass keeps its compiled parent's
//!   class id and binds the parent's method.

use super::*;

/// One overriding method and the runtime classes that select it.
pub(super) struct MethodOverride {
    /// Class whose body runs.
    pub(super) impl_class: String,
    /// Signature declared by `impl_class`.
    pub(super) sig: FunctionSig,
    /// Ids of the classes that declare or inherit this override, in ascending order.
    class_ids: Vec<u64>,
}

/// Collects the overrides of `class_name::method_key` that a receiver of that type can select.
///
/// A class whose method has no emitted body cannot be instantiated here and is left out.
pub(super) fn method_overrides(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_key: &str,
) -> Vec<MethodOverride> {
    let Some(info) = ctx.module.class_infos.get(class_name) else {
        return Vec::new();
    };
    if info.is_final
        || info.method_visibilities.get(method_key) == Some(&crate::parser::ast::Visibility::Private)
    {
        return Vec::new();
    }
    let base_impl = info.method_impl_classes.get(method_key);
    let mut selected = std::collections::BTreeMap::<String, Vec<u64>>::new();
    for (name, other) in &ctx.module.class_infos {
        let Some(impl_class) = other.method_impl_classes.get(method_key) else {
            continue;
        };
        if name == class_name
            || Some(impl_class) == base_impl
            || !class_is_same_or_subclass(ctx, name, class_name)
            || !class_method_already_emitted(ctx, impl_class, method_key, false)
        {
            continue;
        }
        selected.entry(impl_class.clone()).or_default().push(other.class_id);
    }
    selected
        .into_iter()
        .filter_map(|(impl_class, mut class_ids)| {
            let sig = ctx.module.class_infos.get(&impl_class)?.methods.get(method_key)?.clone();
            class_ids.sort_unstable();
            Some(MethodOverride { impl_class, sig, class_ids })
        })
        .collect()
}

/// Branches to the label of the override that the receiver's runtime class selects.
///
/// Execution falls through when the receiver runs the static class's own method.
pub(super) fn emit_branch_to_selected_override(
    ctx: &mut FunctionContext<'_>,
    receiver: ValueId,
    overrides: &[MethodOverride],
    labels: &[String],
) -> Result<()> {
    let class_reg = abi::secondary_scratch_reg(ctx.emitter);
    let candidate_reg = abi::tertiary_scratch_reg(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    // -- select the bound method by the receiver's runtime class --
    ctx.load_value_to_result(receiver)?;
    abi::emit_load_from_address(ctx.emitter, class_reg, result_reg, 0);
    for (selected, label) in overrides.iter().zip(labels) {
        for class_id in &selected.class_ids {
            abi::emit_load_int_immediate(ctx.emitter, candidate_reg, *class_id as i64);
            ctx.emitter.instruction(&format!("cmp {class_reg}, {candidate_reg}")); // does this class declare or inherit the override?
            abi::emit_branch_if_equal_wide(ctx.emitter, label);
        }
    }
    Ok(())
}
