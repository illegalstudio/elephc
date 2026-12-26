//! Purpose:
//! Acquires stable string buffers and normalized callable descriptors for invoker arguments.
//!
//! Called from:
//! - The indexed, associative, and default argument builders in the parent module.
//!
//! Key details:
//! - Every resulting string has one owner recorded by `InvokerArgumentOwners`.
//! - Boxed strings bypass the allocating cast so persistence happens exactly once.
//! - Other scalar casts are persisted before later arguments can overwrite shared scratch.
//! - Callable conversions return an owned descriptor and root temporary boxing across TypeError.
//! - A boxed argument bound to a declared scalar parameter of a user callable is checked first
//!   (`scalar_param_args`).

use super::{abi, DataSection, Emitter, InvokerEmitContext, PhpType};

/// Coerces a borrowed argument and detaches any resulting string for invocation cleanup.
pub(super) fn coerce(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    source_ty: &PhpType,
    target_ty: Option<&PhpType>,
) -> (PhpType, bool) {
    if let (Some((index, name)), Some(target)) = (ctx.literal_parameter.clone(), target_ty) {
        if matches!(target, PhpType::False | PhpType::Void) {
            let boxed_source = !matches!(source_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
            if boxed_source {
                super::emit_box_current_value_as_mixed(emitter, source_ty);
                ctx.argument_owners.record_coercion_source(emitter);
                abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
            }
            let labels = ctx.next_label("literal_parameter");
            crate::codegen::lower_inst::emit_boxed_literal_parameter_guard(
                emitter, data, super::INVOKER_DESCRIPTOR_OFFSET,
                (index, &name), target == &PhpType::Void, &labels,
            );
            if boxed_source {
                ctx.argument_owners.clear_coercion_source(emitter);
                super::release_preserved_mixed_after_arg_coercion(emitter, &PhpType::Int);
            }
            abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
            return (target.codegen_repr(), false);
        }
    }
    if let (Some(parameter), Some(guards)) = (ctx.scalar_parameter.clone(), ctx.scalar_guards.clone()) {
        if matches!(source_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
            && target_ty.is_some_and(|ty| ty.codegen_repr() == parameter.declared)
        {
            // A boxed argument bound to a declared scalar is checked (and, for int/float,
            // converted) before the lenient cast below could accept null, arrays or objects.
            if let Some(converted) = super::scalar_param_args::emit_guard(emitter, ctx, data, &guards, &parameter) {
                return (converted, false);
            }
        }
    }
    if source_ty.codegen_repr() == PhpType::Mixed
        && target_ty.is_some_and(|ty| ty.codegen_repr() == PhpType::Str)
    {
        let string_label = ctx.next_label("owned_string_argument");
        let persist_label = ctx.next_label("persist_string_argument");
        abi::emit_owned_mixed_string(emitter, &string_label, &persist_label);
        return (PhpType::Str, false);
    }
    let coerced = super::coerce_current_value_to_target(emitter, ctx, data, source_ty, target_ty);
    if coerced.0 == PhpType::Str {
        abi::emit_call_label(emitter, "__rt_str_persist");
    }
    coerced
}

/// Replaces the borrowed boxed argument in the result register with an owned box of its value.
///
/// An argument that still names its caller's storage, as a reference cell or as an invoker
/// marker, gives the value it refers to.
pub(super) fn own_borrowed_box(emitter: &mut Emitter, ctx: &mut InvokerEmitContext) {
    let marker = ctx.next_label("owned_box_marker");
    let owned = ctx.next_label("owned_box");
    let tag = abi::secondary_scratch_reg(emitter);
    abi::emit_load_from_address(emitter, tag, abi::int_result_reg(emitter), 0);
    super::emit_branch_if_invoker_ref_cell_tag(tag, &marker, emitter);
    abi::emit_call_label(emitter, "__rt_mixed_deref_reference");
    abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    abi::emit_jump(emitter, &owned);
    emitter.label(&marker);
    super::emit_box_loaded_invoker_ref_cell_value_as_mixed(emitter, ctx);
    emitter.label(&owned);
}

/// Converts a borrowed boxed argument to an owned value of the scalar type `declared`.
///
/// The conversion reads the value the argument refers to, as [`own_borrowed_box`] gives it.
pub(super) fn coerce_borrowed_box(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    declared: &PhpType,
) -> PhpType {
    own_borrowed_box(emitter, ctx);
    ctx.argument_owners.record_coercion_source(emitter);
    abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
    let (bound, _) = coerce(emitter, ctx, data, &PhpType::Mixed, Some(declared));
    ctx.argument_owners.clear_coercion_source(emitter);
    super::release_preserved_mixed_after_arg_coercion(emitter, &bound);
    bound
}

/// Converts supported PHP callback values to owned native descriptors without leaking source boxes.
pub(super) fn normalize_callable(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    source_ty: &PhpType,
) {
    let boxes_source = source_ty.codegen_repr() != PhpType::Mixed;
    if boxes_source {
        super::emit_box_current_value_as_mixed(emitter, source_ty);
        ctx.argument_owners.record_coercion_source(emitter);
        abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
    }
    abi::emit_call_label(emitter, crate::codegen::lower_inst::CALLABLE_ARGUMENT_NORMALIZER);
    if boxes_source {
        ctx.argument_owners.clear_coercion_source(emitter);
        super::release_preserved_mixed_after_arg_coercion(emitter, &PhpType::Callable);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::Target;

    /// Every target passes an owned raw descriptor to the native callable parameter.
    #[test]
    fn invoker_callable_coercions_normalize_before_native_abi_materialization() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for source in [PhpType::Mixed, PhpType::Str, PhpType::Int, PhpType::php_array()] {
                let mut emitter = Emitter::new(Target::parse(target).unwrap());
                let owners = super::super::InvokerArgumentOwners::new(super::super::INVOKER_BOUNDARY_FRAME_SIZE, 1);
                let mut ctx = InvokerEmitContext::new(
                    "callable_argument",
                    owners,
                    false,
                    false,
                    Vec::new(),
                    emitter.target,
                );
                let result = coerce(&mut emitter, &mut ctx, &mut DataSection::new(), &source, Some(&PhpType::Callable));
                assert_eq!(result, (PhpType::Callable, true), "{target}: {source:?}");
                let asm = emitter.output();
                assert_eq!(asm.matches(crate::codegen::lower_inst::CALLABLE_ARGUMENT_NORMALIZER).count(), 1,
                    "{target}: {source:?}");
                assert_eq!(asm.contains("__rt_decref_mixed"), source.codegen_repr() != PhpType::Mixed,
                    "{target}: {source:?}");
            }
        }
    }
}
