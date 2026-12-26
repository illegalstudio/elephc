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
    if class_name == "CallbackFilterIterator" || class_name == "RecursiveCallbackFilterIterator" {
        return lower_callback_filter_iterator_new(ctx, inst, &class_name);
    }
    if is_builtin_stdclass(&class_name) {
        return lower_stdclass_new(ctx, inst);
    }
    if class_name == "IteratorIterator" {
        return lower_iterator_iterator_new(ctx, inst);
    }
    if is_spl_doubly_linked_list_family(&class_name)
        || super::clone_and_spl::is_spl_dll_family_ctx(ctx, &class_name)
    {
        return lower_spl_doubly_linked_list_new(ctx, inst, &class_name);
    }
    // A property-free SplFixedArray subclass reuses the runtime fixed-array payload; a subclass
    // that declares properties would place them where the backing storage lives, so it stays on
    // the generic path (and is reported) until that layout conflict is resolved.
    if class_name == "SplFixedArray"
        || (class_extends(ctx, &class_name, "SplFixedArray")
            && ctx
                .module
                .class_infos
                .get(&class_name)
                .is_some_and(|info| info.properties.is_empty()))
    {
        return lower_spl_fixed_array_new(ctx, inst, &class_name);
    }
    if let Some(class_id) = throwable_payload_class_id(ctx, &class_name) {
        return lower_builtin_throwable_new(ctx, inst, &class_name, class_id);
    }
    let layout = resolve_fixed_object_layout(ctx, &class_name, Some(inst.operands.len()))?;
    reject_unmanaged_promoted_reference_args(ctx, inst, &layout.borrowed_reference_params, 0)?;
    emit_generic_object_new(ctx, inst, &class_name, &layout, None)?;
    Ok(())
}

/// Operand 0 is the reserved handle; operands 1.. are the constructor arguments. The emission
/// is the generic path's, except the freshly allocated payload takes the reserved handle
/// through `__rt_object_handle_bind` instead of acquiring its own — php numbers a `new`
/// receiver's handle BEFORE evaluating the constructor arguments, and the lowering reserved
/// this handle up front for exactly that order.
pub(in crate::codegen::lower_inst) fn lower_object_new_reserved(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let class_name = class_name_immediate(ctx, inst)?.to_string();
    let reserved_handle = *inst.operands.first().ok_or_else(|| {
        CodegenIrError::invalid_module("object_new_reserved missing its reserved handle operand")
    })?;
    let layout = resolve_fixed_object_layout(ctx, &class_name, Some(inst.operands.len() - 1))?;
    reject_unmanaged_promoted_reference_args(ctx, inst, &layout.borrowed_reference_params, 1)?;
    emit_generic_object_new(ctx, inst, &class_name, &layout, Some(reserved_handle))?;
    Ok(())
}

/// Emits the GENERIC fixed-class construction: allocation, defaults, and the constructor call.
///
/// `reserved_handle` selects php's numbering order: `None` acquires a fresh handle from the
/// pool (the fused `Op::ObjectNew` order); `Some(handle)` binds the reserved handle to the
/// freshly allocated payload instead (the php-ordered `Op::ObjectNewReserved` form).
fn emit_generic_object_new(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    class_name: &str,
    layout: &FixedObjectLayout,
    reserved_handle: Option<crate::ir::ValueId>,
) -> Result<()> {
    let constructor_key = php_symbol_key("__construct");
    let args_offset = usize::from(reserved_handle.is_some());
    emit_object_allocation_impl(
        ctx,
        layout.class_id,
        layout.property_count,
        layout.allow_dynamic_properties,
        &layout.uninitialized_marker_offsets,
        &layout.owned_reference_property_offsets,
        reserved_handle,
    )?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("object_new missing result value"))?;
    ctx.store_result_value(result)?;
    emit_property_defaults(ctx, result, &layout.property_defaults)?;
    if let Some(constructor) = &layout.constructor {
        emit_constructor_call(
            ctx,
            result,
            &inst.operands[args_offset..],
            class_name,
            &constructor.impl_class,
            &constructor_key,
            &constructor.param_types,
            &constructor.ref_params,
            None,
        )?;
    }
    Ok(())
}

/// The lowered shape of one generic fixed-class construction site.
struct FixedObjectLayout {
    class_id: u64,
    property_count: usize,
    allow_dynamic_properties: bool,
    uninitialized_marker_offsets: Vec<usize>,
    owned_reference_property_offsets: Vec<(usize, PhpType, bool)>,
    property_defaults: Vec<PropertyDefault>,
    constructor: Option<ConstructorCallTarget>,
    /// Constructor-parameter indices backed by a caller's by-reference slot.
    borrowed_reference_params: Vec<usize>,
}

/// Resolves the lowered layout of one generic fixed-class construction site.
///
/// `constructor_operand_count` is `Some(n)` for a construction that carries its constructor
/// arguments in the same op, validating the resolved constructor's parameter count against it.
fn resolve_fixed_object_layout(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    constructor_operand_count: Option<usize>,
) -> Result<FixedObjectLayout> {
    let constructor_key = php_symbol_key("__construct");
    let class_info = ctx
        .module
        .class_infos
        .get(class_name)
        .ok_or_else(|| CodegenIrError::unsupported(format!("unknown class {}", class_name)))?;
    if class_interfaces_require_missing_method_symbols(ctx, class_name, class_info) {
        return Err(CodegenIrError::unsupported(format!(
            "object allocation requiring interface method symbols not emitted by EIR for {}",
            class_name
        )));
    }
    let property_defaults = collect_property_defaults(class_info, "object construction")?;
    // A private constructor is not inherited, so a descendant of a class that declares one
    // carries no `__construct` entry of its own. PHP still instantiates it through that
    // ancestor, so resolve the owner; it is the class itself for every other constructor.
    let constructor_owner = crate::types::constructor_owner(&ctx.module.class_infos, class_name);
    let constructor = if let Some((owner_name, constructor)) = constructor_owner
        .and_then(|(name, info)| info.methods.get(&constructor_key).map(|sig| (name, sig)))
    {
        if let Some(operand_count) = constructor_operand_count {
            if constructor.params.len() != operand_count {
                return Err(CodegenIrError::unsupported(format!(
                    "constructor call to {}::__construct with {} args for {} params",
                    class_name, operand_count, constructor.params.len()
                )));
            }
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
    } else if constructor_operand_count.is_some_and(|count| count > 0) {
        return Err(CodegenIrError::unsupported(format!(
            "constructor arguments for class {} without __construct",
            class_name
        )));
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
            (class_info.reference_properties.contains(property)
                && !class_info.owned_reference_properties.contains(property))
                .then_some(index)
        })
        .collect::<Vec<_>>();
    Ok(FixedObjectLayout {
        class_id: class_info.class_id,
        property_count: class_info.properties.len(),
        allow_dynamic_properties: class_info.has_property_hash_storage(),
        uninitialized_marker_offsets: marker_offsets,
        owned_reference_property_offsets: owned_ref_offsets,
        property_defaults,
        constructor,
        borrowed_reference_params,
    })
}

/// Lowers `Op::ObjectHandleReserve`: mint or pop one handle WITHOUT binding it.
///
/// The php-ordered construction path reserves the receiver's handle BEFORE evaluating the
/// constructor arguments, then binds it through the paired `Op::ObjectNewReserved` once the
/// payload exists.
pub(in crate::codegen::lower_inst) fn lower_object_handle_reserve(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    abi::emit_call_label(ctx.emitter, "__rt_object_handle_reserve");
    store_if_result(ctx, inst)
}

/// Rejects borrowed boxed-walk cells before allocating an object that would retain them.
fn reject_unmanaged_promoted_reference_args(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    param_indices: &[usize],
    operand_offset: usize,
) -> Result<()> {
    for &index in param_indices {
        let value = *inst.operands.get(index + operand_offset).ok_or_else(|| {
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
        Op::LoadLocal | Op::LoadRefCell => {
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
