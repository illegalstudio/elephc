//! Purpose:
//! Lowers fixed-class allocation and constructor setup.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Builtin special cases and generic property layout keep their existing dispatch order.

use super::*;

/// Lowers fixed-class object allocation and optional constructor invocation.
pub(in crate::codegen::lower_inst) fn lower_object_new(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let class_name = class_name_immediate(ctx, inst)?.to_string();
    if is_fiber_class(&class_name) {
        return lower_fiber_new(ctx, inst);
    }
    if reflection::is_reflection_owner_class(&class_name) {
        return reflection::lower_reflection_owner_new(ctx, inst, &class_name);
    }
    let reflection_owner_class = reflection::reflection_owner_base_class(ctx, &class_name);
    let is_reflection_subclass = reflection_owner_class.is_some();
    if class_name == "CallbackFilterIterator" || class_name == "RecursiveCallbackFilterIterator" {
        return lower_callback_filter_iterator_new(ctx, inst, &class_name);
    }
    if is_builtin_stdclass(&class_name) {
        return lower_stdclass_new(ctx, inst);
    }
    if class_name == "IteratorIterator" {
        return lower_iterator_iterator_new(ctx, inst);
    }
    if is_spl_doubly_linked_list_family(&class_name) {
        return lower_spl_doubly_linked_list_new(ctx, inst, &class_name);
    }
    if class_name == "SplFixedArray" {
        return lower_spl_fixed_array_new(ctx, inst);
    }
    if let Some(class_id) = throwable_payload_class_id(ctx, &class_name) {
        return lower_builtin_throwable_new(ctx, inst, &class_name, class_id);
    }
    let constructor_key = php_symbol_key("__construct");
    let (
        class_id,
        property_count,
        allow_dynamic_properties,
        uninitialized_marker_offsets,
        owned_reference_property_offsets,
        property_initialization,
        constructor_impl,
        borrowed_reference_params,
    ) = {
        let class_info =
            ctx.module.class_infos.get(&class_name).ok_or_else(|| {
                CodegenIrError::unsupported(format!("unknown class {}", class_name))
            })?;
        if class_interfaces_require_missing_method_symbols(ctx, &class_name, class_info) {
            return Err(CodegenIrError::unsupported(format!(
                "object allocation requiring interface method symbols not emitted by EIR for {}",
                class_name
            )));
        }
        let property_initialization = collect_property_initialization(ctx.module, class_info, inst);
        // A private constructor is not inherited, so a descendant of a class that declares one
        // carries no `__construct` entry of its own. PHP still instantiates it through that
        // ancestor, so resolve the owner; it is the class itself for every other constructor.
        let constructor_owner =
            crate::types::constructor_owner(&ctx.module.class_infos, &class_name);
        let constructor_impl = if let Some((owner_name, constructor)) = constructor_owner
            .and_then(|(name, info)| info.methods.get(&constructor_key).map(|sig| (name, sig)))
        {
            if constructor.params.len() != inst.operands.len() {
                return Err(CodegenIrError::unsupported(format!(
                    "constructor call to {}::__construct with {} args for {} params",
                    class_name,
                    inst.operands.len(),
                    constructor.params.len()
                )));
            }
            let impl_class = constructor_owner
                .and_then(|(_, info)| info.method_impl_classes.get(&constructor_key).cloned())
                .unwrap_or_else(|| owner_name.to_string());
            if !class_method_already_emitted(ctx, &impl_class, &constructor_key, false) {
                return Err(CodegenIrError::unsupported(format!(
                    "constructor call to {}::__construct without an emitted EIR method body",
                    impl_class
                )));
            }
            let param_types = constructor
                .params
                .iter()
                .map(|(_, ty)| ty.codegen_repr())
                .collect::<Vec<_>>();
            Some(ConstructorCallTarget {
                impl_class,
                param_types,
                ref_params: constructor.ref_params.clone(),
                sig: constructor.clone(),
                padding_thunk: None,
            })
        } else if !inst.operands.is_empty() {
            // No constructor anywhere in the ancestry: php-src evaluates the arguments and
            // discards them (issue #3206). Their side effects already ran at lowering, so only
            // their temporary owners remain to release here.
            for &operand in &inst.operands {
                let ty = ctx.value_php_type(operand)?.codegen_repr();
                ctx.load_value_to_result(operand)?;
                abi::emit_decref_if_refcounted(ctx.emitter, &ty);
            }
            None
        } else {
            None
        };
        let marker_offsets = uninitialized_property_marker_offsets(class_info);
        let owned_ref_offsets = owned_reference_property_offsets(class_info);
        let borrowed_reference_params = class_info
            .constructor_param_to_prop
            .iter()
            .enumerate()
            .filter_map(|(index, property)| {
                let property = property.as_ref()?;
                class_info.reference_properties.contains(property)
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        (
            class_info.class_id,
            class_info.properties.len(),
            class_info.has_property_hash_storage(),
            marker_offsets,
            owned_ref_offsets,
            property_initialization,
            constructor_impl,
            borrowed_reference_params,
        )
    };
    reject_unmanaged_promoted_reference_args(ctx, inst, &borrowed_reference_params)?;
    if let Some(constructor) = &constructor_impl {
        super::super::direct_calls::emit_literal_declared_parameter_guards(
            ctx,
            &inst.operands,
            &constructor.sig.params,
            &format!("{}::__construct", constructor.impl_class),
        )?;
    }
    if let Some(owner_class) = reflection_owner_class.as_deref() {
        reflection_constructor::validate_reflection_subclass_constructor_forwarding(
            ctx,
            &class_name,
            owner_class,
            constructor_impl.as_ref(),
        )?;
    }
    emit_object_allocation(
        ctx,
        class_id,
        property_count,
        allow_dynamic_properties,
        &uninitialized_marker_offsets,
        &owned_reference_property_offsets,
    )?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("object_new missing result value"))?;
    ctx.store_result_value(result)?;
    let needs_construction_guard = constructor_impl.is_some()
        || property_initialization.uses_thunk()
        || is_reflection_subclass;
    let construction_guard_bytes = if needs_construction_guard {
        ctx.load_value_to_result(result)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        super::super::callable_guards::begin_unconstructed_object(ctx.emitter)
    } else {
        0
    };
    emit_property_initialization(ctx, result, &property_initialization)?;
    if is_reflection_subclass {
        reflection::populate_reflection_owner_new(ctx, inst, &class_name, result)?;
    }
    if super::super::is_throwable_like_class(ctx, &class_name) {
        ctx.load_value_to_result(result)?;
        emit_regular_throwable_creation_line(ctx, result, abi::int_result_reg(ctx.emitter), class_id);
    }
    if let Some(constructor) = constructor_impl {
        emit_constructor_call(
            ctx,
            result,
            &inst.operands,
            &class_name,
            &constructor.impl_class,
            &constructor_key,
            &constructor.param_types,
            &constructor.ref_params,
            None,
        )?;
    }
    if needs_construction_guard {
        super::super::callable_guards::end_unconstructed_object(ctx.emitter, construction_guard_bytes);
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
    Ok(())
}

/// Rejects borrowed boxed-walk cells before allocating an object that would retain them.
fn reject_unmanaged_promoted_reference_args(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    param_indices: &[usize],
) -> Result<()> {
    for &index in param_indices {
        let value = *inst.operands.get(index).ok_or_else(|| {
            CodegenIrError::invalid_module("promoted reference parameter has no constructor operand")
        })?;
        let source = peel_argument_owner_aliases(ctx, value)?;
        if !materialize_existing_promoted_reference_address(ctx, source)? {
            // Defaults and property reads do not expose a caller cell yet. The constructor
            // argument materializer gives those operands a persistent cell before the call,
            // and the promoted-property bind validates that actual cell inside the constructor.
            continue;
        }
        abi::emit_call_label(ctx.emitter, "__rt_reference_cell_is_unmanaged_borrow");
        let safe = ctx.next_label("promoted_reference_argument_managed");
        abi::emit_branch_if_int_result_zero(ctx.emitter, &safe);
        abi::emit_call_label(ctx.emitter, "__rt_unmanaged_reference_escape_error");
        ctx.emitter.label(&safe);
    }
    Ok(())
}

/// Materializes an address only when the constructor operand already denotes caller storage.
fn materialize_existing_promoted_reference_address(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<bool> {
    let Some(value_info) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_info.def else {
        return Ok(false);
    };
    let instruction = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    match instruction.op {
        Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue => {
            super::super::materialize_local_ref_arg_address(ctx, value)?;
            Ok(true)
        }
        Op::ArrayElemAddr | Op::LoadArrayElemRefCell => {
            ctx.load_value_to_reg(value, abi::int_result_reg(ctx.emitter))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Peels ownership-only wrappers while preserving the original local source slot.
fn peel_argument_owner_aliases(ctx: &FunctionContext<'_>, mut value: ValueId) -> Result<ValueId> {
    loop {
        let Some(value_info) = ctx.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_info.def else {
            return Ok(value);
        };
        let instruction = ctx
            .function
            .instruction(inst)
            .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
        if !matches!(instruction.op, Op::Acquire | Op::Move | Op::Borrow) {
            return Ok(value);
        }
        let Some(source) = instruction.operands.first().copied() else {
            return Ok(value);
        };
        value = source;
    }
}
