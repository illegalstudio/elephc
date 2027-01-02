//! Purpose:
//! Plans source-visible method ABI adaptation, including EIR-owned parameter widening calls.
//! Emits wrappers for physical methods carrying generated `func_args` slots.
//! Owns planning, symbols, and target-aware wrapper assembly for these boundaries.
//!
//! Called from:
//! - `crate::codegen::finalize_user_asm()` and runtime method-table emission.
//!
//! Key details:
//! - One generated collector can be synthesized, or an existing matching collector forwarded.
//! - A source variadic keeps its physical entry, and no entry may drop an injected hidden argc.
//! - The wrapper roots synthesized Mixed arguments and collectors before entering PHP.
//! - It preserves every return word while releasing temporary owners after the call.
//! - Shorter variadic implementations use EIR and shared argument planning, not assembly packing.
//! - Equally variadic typed-to-Mixed promotion uses EIR unpacking rather than raw-word forwarding.

use std::collections::{HashMap, HashSet};

use crate::codegen_support::emit::Emitter;
use crate::names::{join_php_symbol, method_symbol, static_method_symbol};
use crate::types::{ClassInfo, FunctionSig, PhpType};

use super::{abi, emit_array_value_type_stamp};

/// Whether the physical method receives an object or the late-static class id first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum MethodKind {
    Instance,
    Static,
}

/// A validated source-to-physical method ABI relationship.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MethodAbiPlan {
    Direct,
    OptionalDefaults,
    AppendEmptyCollector,
    BoxArguments,
    BoxArgumentsAndAppendEmptyCollector,
}

impl MethodAbiPlan {
    /// Returns whether the adapter must append an empty variadic collector argument.
    fn appends_collector(self) -> bool {
        matches!(self, Self::AppendEmptyCollector | Self::BoxArgumentsAndAppendEmptyCollector)
    }
}

/// Plans the safe adaptation between one caller contract and its physical implementation.
pub(crate) fn plan_method_abi(
    caller: &FunctionSig,
    physical: &FunctionSig,
) -> Result<MethodAbiPlan, String> {
    if caller.by_ref_return && !physical.by_ref_return {
        return Err("source method ABI adaptation cannot bridge a by-reference return mismatch".to_string());
    }
    if needs_eir_call_adapter(caller, physical) {
        return Ok(MethodAbiPlan::OptionalDefaults);
    }
    if caller.by_ref_return != physical.by_ref_return {
        return Err("source method ABI adaptation cannot bridge a by-reference return mismatch".to_string());
    }
    if same_parameter_abi(caller, physical) {
        return Ok(MethodAbiPlan::Direct);
    }
    if crate::func_args::sig_has_hidden_argc_param(caller)
        || crate::func_args::sig_has_hidden_argc_param(physical)
    {
        return Err("source method ABI adaptation cannot synthesize the hidden actual-count parameter".to_string());
    }
    let forward_collector = forwards_generated_collector(caller, physical);
    if caller.variadic.is_some() && !forward_collector {
        return Err("source method ABI adaptation cannot forward a source variadic with an unknown actual count".to_string());
    }
    let append_collector = crate::func_args::sig_collects_surplus_args(physical) && !forward_collector;
    let projected = if append_collector {
        source_visible_signature(physical)?
    } else {
        physical.clone()
    };
    let compatible_shape = caller.ref_params == projected.ref_params
        && caller.variadic.is_some() == projected.variadic.is_some()
        && caller.params.len() == projected.params.len();
    let compatible_values = caller.params.iter().zip(&projected.params).enumerate().all(
        |(index, ((_, source_ty), (_, target_ty)))| {
            same_physical_param_abi(source_ty, target_ty)
                || (!caller.ref_params[index] && can_box_param_as_mixed(source_ty, target_ty))
        },
    );
    let optional_tail = projected.params.len() > caller.params.len()
        && projected.ref_params.iter().take(caller.params.len()).eq(caller.ref_params.iter())
        && projected.defaults.iter().enumerate().skip(caller.params.len())
            .all(|(index, default)| default.is_some()
                || (projected.variadic.is_some() && index + 1 == projected.params.len()));
    if optional_tail && compatible_values {
        return Ok(MethodAbiPlan::OptionalDefaults);
    }
    if !compatible_shape || !compatible_values {
        let reason = if append_collector {
            "source method ABI adaptation found a visible parameter mismatch"
        } else {
            "source method ABI adaptation found an unsupported physical signature difference"
        };
        return Err(reason.to_string());
    }
    let boxes_arguments = caller.params.iter().zip(&projected.params).enumerate().any(
        |(index, ((_, source_ty), (_, target_ty)))| {
            !caller.ref_params[index] && can_box_param_as_mixed(source_ty, target_ty)
        },
    );
    Ok(match (boxes_arguments, append_collector) {
        (false, false) => MethodAbiPlan::Direct,
        (false, true) => MethodAbiPlan::AppendEmptyCollector,
        (true, false) => MethodAbiPlan::BoxArguments,
        (true, true) => MethodAbiPlan::BoxArgumentsAndAppendEmptyCollector,
    })
}

/// Forwards the same compiler-owned tail without rebuilding its actual-count metadata.
fn forwards_generated_collector(caller: &FunctionSig, physical: &FunctionSig) -> bool {
    let generated_tail = |sig: &FunctionSig| {
        crate::func_args::sig_collects_surplus_args(sig)
            && sig.params.last().is_some_and(|(name, ty)| {
                name == crate::func_args::HIDDEN_ARGS_PARAM
                    && matches!(ty, PhpType::Array(element) if **element == PhpType::Mixed)
            })
            && sig.ref_params.last() == Some(&false)
    };
    generated_tail(caller)
        && generated_tail(physical)
        && caller.params.len() == physical.params.len()
        && crate::func_args::sig_collects_optional_arg_count(caller)
            == crate::func_args::sig_collects_optional_arg_count(physical)
}

/// Plans ordinary EIR calls using declared parameters rather than generated frame slots.
fn needs_eir_call_adapter(caller: &FunctionSig, physical: &FunctionSig) -> bool {
    let added_reference = !caller.by_ref_return && physical.by_ref_return;
    let source_variadic = caller.variadic.is_some()
        && !crate::func_args::sig_collects_surplus_args(caller);
    let visible = |sig: &FunctionSig| sig.params.iter().enumerate()
        .filter(|(_, (name, _))| name != crate::func_args::HIDDEN_ARGS_PARAM
            && name != crate::func_args::HIDDEN_ARGC_PARAM)
        .map(|(index, _)| index).collect::<Vec<_>>();
    let mut source = visible(caller);
    let target = visible(physical);
    let rewrites_fixed_slot = |retagged: fn(&PhpType, &PhpType) -> bool| {
        source.iter().zip(&target).any(|(&source, &target)| {
            caller.variadic.as_deref() != Some(caller.params[source].0.as_str())
                && !caller.ref_params.get(source).copied().unwrap_or(false)
                && retagged(&caller.params[source].1, &physical.params[target].1)
        })
    };
    let adds_null_tag = rewrites_fixed_slot(can_tag_param_as_nullable);
    // Assembly wrappers never forward a source variadic, so boxing beside one needs EIR too.
    let boxes_fixed_slot = rewrites_fixed_slot(can_box_param_as_mixed);
    if source_variadic {
        if physical.variadic.is_none() || crate::func_args::sig_collects_surplus_args(physical) {
            return false;
        }
        if !added_reference && source.len() == target.len()
            && !has_promoted_variadic_transport(caller, physical, &source, &target)
            && !gains_actual_count(caller, physical)
            && !adds_null_tag && !boxes_fixed_slot
        {
            return false;
        }
        source.retain(|index| caller.variadic.as_deref() != Some(caller.params[*index].0.as_str()));
    }
    if variadic_absorbs_source_parameters(caller, physical, &source, &target) {
        return true;
    }
    if target.len() < source.len() { return false; }
    // A surplus collector starts with the actual argument count only when its signature has
    // optional parameters. When the implementation is the side that made a parameter optional,
    // neither the caller's collector nor an empty one carries that count: call it normally.
    let adds_actual_count = crate::func_args::sig_collects_optional_arg_count(physical)
        && !crate::func_args::sig_collects_optional_arg_count(caller)
        && source.iter().zip(&target).any(|(&source, &target)| {
            let has_default = |sig: &FunctionSig, index: usize| {
                sig.defaults.get(index).is_some_and(Option::is_some)
            };
            has_default(physical, target) && !has_default(caller, source)
        });
    if target.len() == source.len() && !added_reference && !adds_actual_count && !adds_null_tag {
        return false;
    }
    let prefix = source.iter().zip(&target).all(|(&source, &target)| {
        let source_ref = caller.ref_params.get(source).copied().unwrap_or(false);
        let target_ref = physical.ref_params.get(target).copied().unwrap_or(false);
        let source_ty = &caller.params[source].1;
        let target_ty = &physical.params[target].1;
        let transported_variadic = caller.variadic.as_deref() == Some(caller.params[source].0.as_str())
            && physical.variadic.as_deref() == Some(physical.params[target].0.as_str())
            && matches!(source_ty, PhpType::Array(_))
            && matches!(target_ty, PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed);
        source_ref == target_ref
            && (same_physical_param_abi(source_ty, target_ty)
                || (!source_ref && (can_box_param_as_mixed(source_ty, target_ty)
                    || can_tag_param_as_nullable(source_ty, target_ty)
                    || transported_variadic)))
    });
    let optional_tail = target.iter().skip(source.len()).all(|&index| {
        physical.defaults.get(index).is_some_and(Option::is_some)
            || physical.variadic.as_deref() == Some(physical.params[index].0.as_str())
    });
    prefix && optional_tail
}

/// Requires an EIR unpack/rebox boundary for a by-value typed collector promoted to Mixed.
/// Unchanged collectors retain their direct ABI; reference collectors cannot be rebuilt.
fn has_promoted_variadic_transport(
    caller: &FunctionSig, physical: &FunctionSig, source: &[usize], target: &[usize],
) -> bool {
    let (Some(&source), Some(&target)) = (source.last(), target.last()) else { return false; };
    caller.variadic.as_deref() == Some(caller.params[source].0.as_str())
        && physical.variadic.as_deref() == Some(physical.params[target].0.as_str())
        && !caller.ref_params.get(source).copied().unwrap_or(false)
        && !physical.ref_params.get(target).copied().unwrap_or(false)
        && matches!(&caller.params[source].1, PhpType::Array(element)
            if element.codegen_repr() != PhpType::Mixed)
        && matches!(&physical.params[target].1, PhpType::Array(element)
            if element.codegen_repr() == PhpType::Mixed)
}

/// Requires an EIR call for an implementation that counts its arguments behind a contract that
/// does not transmit the count: only a call that unpacks the collector again can supply it. The
/// implementation's collector must hold the contract's elements, or boxed ones.
fn gains_actual_count(caller: &FunctionSig, physical: &FunctionSig) -> bool {
    let container = |sig: &FunctionSig| {
        let name = sig.variadic.as_deref()?;
        let index = sig.params.iter().position(|(param, _)| param == name)?;
        let by_ref = sig.ref_params.get(index).copied().unwrap_or(false);
        match &sig.params[index].1 {
            PhpType::Array(element) if !by_ref => Some(element.codegen_repr()),
            _ => None,
        }
    };
    crate::func_args::sig_has_hidden_argc_param(physical)
        && !crate::func_args::sig_has_hidden_argc_param(caller)
        && container(caller).zip(container(physical))
            .is_some_and(|(source, target)| target == PhpType::Mixed || source == target)
}

/// Routes fixed source parameters absorbed by a shorter implementation variadic through EIR.
fn variadic_absorbs_source_parameters(
    caller: &FunctionSig, physical: &FunctionSig, source: &[usize], target: &[usize],
) -> bool {
    let Some(variadic) = physical.variadic.as_deref() else { return false; };
    if crate::func_args::sig_collects_surplus_args(physical) { return false; }
    let Some(&collector) = target.last() else { return false; };
    if physical.params[collector].0 != variadic || target.len() > source.len() { return false; }
    let PhpType::Array(element) = &physical.params[collector].1 else { return false; };
    let compatible = |source: usize, target_type: &PhpType, target_ref: bool| {
        let source_ref = caller.ref_params.get(source).copied().unwrap_or(false);
        source_ref == target_ref
            && (same_physical_param_abi(&caller.params[source].1, target_type)
                || (!source_ref && can_box_param_as_mixed(&caller.params[source].1, target_type)))
    };
    if let Some(source_variadic) = caller.variadic.as_deref()
        .filter(|_| !crate::func_args::sig_collects_surplus_args(caller))
    {
        let Some(index) = caller.params.iter().position(|(name, _)| name == source_variadic) else {
            return false;
        };
        let PhpType::Array(source_element) = &caller.params[index].1 else { return false; };
        let source_ref = caller.ref_params.get(index).copied().unwrap_or(false);
        if source_ref != physical.ref_params.get(collector).copied().unwrap_or(false)
            || !(same_physical_param_abi(source_element, element)
                || (!source_ref && can_box_param_as_mixed(source_element, element)))
        { return false; }
    }
    let prefix = target.len() - 1;
    source.iter().enumerate().all(|(position, &index)| {
        let slot = if position < prefix { target[position] } else { collector };
        let ty = if position < prefix { &physical.params[slot].1 } else { element.as_ref() };
        compatible(index, ty, physical.ref_params.get(slot).copied().unwrap_or(false))
    })
}

/// Selects a source-vtable entry, keeping every source variadic on its raw physical entry.
///
/// A source variadic reports its generated slots through `uses_physical_func_args_abi()`, so
/// every vtable caller already dispatches it through `_class_vtable_ptrs` or
/// `_class_static_vtable_ptrs`, and the operand path cannot reach it because
/// `source_visible_signature()` refuses to project a hidden actual count. The source slot is
/// therefore the same raw entry, with or without that hidden count. A fixed signature carrying
/// an injected hidden argc has no such caller and must never be published without the slot.
pub(crate) fn source_vtable_entry_symbol(
    class_name: &str,
    method_name: &str,
    physical: &FunctionSig,
    kind: MethodKind,
) -> Result<String, String> {
    if physical.variadic.is_some()
        && !crate::func_args::sig_collects_surplus_args(physical)
    {
        return Ok(physical_method_symbol(class_name, method_name, kind));
    }
    if crate::func_args::sig_has_hidden_argc_param(physical) {
        return Err(
            "source method vtable cannot omit a source variadic hidden actual-count parameter"
                .to_string(),
        );
    }
    source_method_entry_symbol(class_name, method_name, physical, kind)
}

/// Projects a collector-bearing physical signature back to the declaration visible in PHP.
pub(crate) fn source_visible_signature(physical: &FunctionSig) -> Result<FunctionSig, String> {
    if crate::func_args::sig_has_hidden_argc_param(physical) {
        return Err("source method ABI adaptation cannot project a source variadic hidden argc".to_string());
    }
    let mut source = physical.clone();
    if crate::func_args::sig_collects_surplus_args(physical) {
        let Some((name, _)) = source.params.last() else {
            return Err("generated method collector is missing its physical parameter".to_string());
        };
        if name != crate::func_args::HIDDEN_ARGS_PARAM {
            return Err("generated method collector is not the final physical parameter".to_string());
        }
        source.params.pop();
        source.param_type_exprs.pop();
        source.param_attributes.pop();
        source.defaults.pop();
        source.ref_params.pop();
        source.declared_params.pop();
        source.variadic = None;
    }
    if source.variadic.is_some() {
        return Err("source method ABI adaptation cannot project a source variadic".to_string());
    }
    Ok(source)
}

/// Returns true when a call signature already carries generated physical `func_args` slots.
pub(crate) fn uses_physical_func_args_abi(sig: &FunctionSig) -> bool {
    crate::func_args::sig_collects_surplus_args(sig)
        || crate::func_args::sig_has_hidden_argc_param(sig)
}

/// Returns the shared source-boundary symbol for one physical method implementation.
pub(crate) fn source_method_adapter_symbol(
    class_name: &str,
    method_name: &str,
    kind: MethodKind,
) -> String {
    let prefix = match kind {
        MethodKind::Instance => "_method_source_abi",
        MethodKind::Static => "_static_source_abi",
    };
    join_php_symbol(prefix, &[class_name, method_name])
}

/// Selects a raw method symbol or its source-boundary adapter after validating the ABI.
pub(crate) fn source_method_entry_symbol(
    class_name: &str,
    method_name: &str,
    physical: &FunctionSig,
    kind: MethodKind,
) -> Result<String, String> {
    let source = source_visible_signature(physical)?;
    match plan_method_abi(&source, physical)? {
        MethodAbiPlan::Direct => Ok(physical_method_symbol(class_name, method_name, kind)),
        MethodAbiPlan::OptionalDefaults => Err("optional method defaults require an EIR adapter".to_string()),
        MethodAbiPlan::AppendEmptyCollector
        | MethodAbiPlan::BoxArguments
        | MethodAbiPlan::BoxArgumentsAndAppendEmptyCollector => Ok(source_method_adapter_symbol(
            class_name,
            method_name,
            kind,
        )),
    }
}

/// Emits one deduplicated source adapter for every collector-bearing implementation in scope.
pub(crate) fn emit_source_method_adapters(
    emitter: &mut Emitter,
    classes: &HashMap<String, ClassInfo>,
    emitted_class_names: Option<&HashSet<String>>,
) -> Result<(), String> {
    let mut specs = Vec::new();
    for (class_name, class_info) in classes {
        if emitted_class_names.is_some_and(|names| !names.contains(class_name)) {
            continue;
        }
        for (method_name, sig) in &class_info.methods {
            if crate::func_args::sig_collects_surplus_args(sig)
                && class_info
                    .method_impl_classes
                    .get(method_name)
                    .is_some_and(|owner| owner == class_name)
            {
                specs.push((class_name.clone(), method_name.clone(), MethodKind::Instance));
            }
        }
        for (method_name, sig) in &class_info.static_methods {
            if crate::func_args::sig_collects_surplus_args(sig)
                && class_info
                    .static_method_impl_classes
                    .get(method_name)
                    .is_some_and(|owner| owner == class_name)
            {
                specs.push((class_name.clone(), method_name.clone(), MethodKind::Static));
            }
        }
    }
    specs.sort();
    specs.dedup();
    for (class_name, method_name, kind) in specs {
        let class_info = classes
            .get(&class_name)
            .ok_or_else(|| format!("missing class metadata for source adapter {class_name}"))?;
        let physical = match kind {
            MethodKind::Instance => class_info.methods.get(&method_name),
            MethodKind::Static => class_info.static_methods.get(&method_name),
        }
        .ok_or_else(|| format!("missing physical signature for {class_name}::{method_name}"))?;
        let source = source_visible_signature(physical)?;
        let symbol = source_method_adapter_symbol(&class_name, &method_name, kind);
        let implementation = physical_method_symbol(&class_name, &method_name, kind);
        emit_method_adapter(
            emitter,
            &symbol,
            &implementation,
            kind,
            &source,
            physical,
            false,
        )?;
    }
    Ok(())
}

/// Emits one wrapper, optionally boxing its concrete return for an interface slot.
pub(crate) fn emit_method_adapter(
    emitter: &mut Emitter,
    wrapper: &str,
    implementation: &str,
    kind: MethodKind,
    caller: &FunctionSig,
    physical: &FunctionSig,
    box_return_as_mixed: bool,
) -> Result<(), String> {
    let plan = plan_method_abi(caller, physical)?;
    if plan == MethodAbiPlan::OptionalDefaults {
        return Err("optional method defaults require an EIR adapter".to_string());
    }
    if box_return_as_mixed && physical.by_ref_return {
        return Err("source method ABI adapter cannot value-box a by-reference return".to_string());
    }
    let implicit_ty = match kind {
        MethodKind::Instance => PhpType::Object("__source_method_receiver".to_string()),
        MethodKind::Static => PhpType::Int,
    };
    let mut incoming_types = vec![implicit_ty];
    incoming_types.extend(caller.params.iter().map(|(_, ty)| ty.codegen_repr()));
    let mut incoming_refs = vec![false];
    incoming_refs.extend(caller.ref_params.iter().copied());
    let boxed_params = caller.params.iter().zip(&physical.params).enumerate()
        .filter_map(|(index, ((_, source_ty), (_, target_ty)))| {
            (!caller.ref_params[index] && can_box_param_as_mixed(source_ty, target_ty))
                .then_some(index + 1)
        })
        .collect::<Vec<_>>();
    let mut outgoing_offsets = (1..=incoming_types.len()).map(|index| index * 16).collect::<Vec<_>>();
    let boxed_offsets = boxed_params.iter().enumerate().map(|(index, _)| {
        (incoming_types.len() + 1 + index) * 16
    }).collect::<Vec<_>>();
    let owner_offset = (incoming_types.len() + boxed_offsets.len() + 1) * 16;
    let return_offset = owner_offset + 16;
    let return_status_offset = return_offset + 16;
    let frame_size = return_status_offset + 16;

    emitter.raw(".align 2");
    emitter.label_global(wrapper);
    emitter.comment("adapt source-visible method ABI to physical method ABI");
    abi::emit_frame_prologue(emitter, frame_size);
    let mut cursor = abi::IncomingArgCursor::for_target(emitter.target, 0);
    for (index, (ty, by_ref)) in incoming_types.iter().zip(&incoming_refs).enumerate() {
        abi::emit_store_incoming_param(
            emitter,
            "source_method_arg",
            ty,
            (index + 1) * 16,
            *by_ref,
            &mut cursor,
        );
    }
    let mut outgoing_types = incoming_types.clone();
    for (&param_index, &offset) in boxed_params.iter().zip(&boxed_offsets) {
        let source_ty = &incoming_types[param_index];
        restore_return_value(emitter, source_ty, (param_index + 1) * 16);
        if *source_ty == PhpType::Void {
            abi::emit_load_int_immediate(
                emitter,
                abi::int_result_reg(emitter),
                0x7fff_ffff_ffff_fffe,
            );
        }
        // A `?ptr<T>` argument keeps its union, so address 0 is PHP null.
        let box_ty = crate::types::mixed_box_php_type(&caller.params[param_index - 1].1);
        super::value_boxing::emit_box_current_value_as_mixed(emitter, &box_ty);
        abi::store_at_offset(emitter, abi::int_result_reg(emitter), offset);
        let owner_address = abi::tertiary_scratch_reg(emitter);
        abi::emit_frame_slot_address(emitter, owner_address, offset);
        abi::emit_push_call_operand_owner(emitter, owner_address, false);
        outgoing_types[param_index] = PhpType::Mixed;
        outgoing_offsets[param_index] = offset;
    }
    if plan.appends_collector() {
        abi::emit_store_zero_to_local_slot(emitter, owner_offset);
        emit_empty_collector_owner(emitter, owner_offset);
        if crate::func_args::sig_collects_optional_arg_count(physical) {
            emit_collector_actual_count(emitter, owner_offset, caller.params.len());
        }
    }

    let mut outgoing_refs = incoming_refs.clone();
    if plan.appends_collector() {
        outgoing_types.push(PhpType::Array(Box::new(PhpType::Mixed)));
        outgoing_refs.push(false);
        outgoing_offsets.push(owner_offset);
    }
    let abi_types = outgoing_types
        .iter()
        .zip(&outgoing_refs)
        .map(|(ty, by_ref)| if *by_ref { PhpType::Int } else { ty.codegen_repr() })
        .collect::<Vec<_>>();
    for (ty, offset) in abi_types.iter().zip(&outgoing_offsets) {
        push_frame_value(emitter, ty, *offset);
    }
    let assignments = abi::build_outgoing_arg_assignments_for_target(emitter.target, &abi_types, 0);
    let overflow = abi::materialize_outgoing_args(emitter, &assignments);
    let pad = abi::outgoing_call_stack_pad_bytes(emitter.target, overflow);
    abi::emit_reserve_temporary_stack(emitter, pad);
    abi::emit_call_label(emitter, implementation);
    abi::emit_release_temporary_stack(emitter, pad);
    abi::emit_release_temporary_stack(emitter, overflow);

    let physical_return = if physical.by_ref_return {
        PhpType::Int
    } else {
        physical.return_type.codegen_repr()
    };
    // Normalize while argument owners are still rooted: a borrowed return may
    // refer to a boxed argument that adapter cleanup is about to retire.
    if box_return_as_mixed {
        if physical_return == PhpType::Void {
            abi::emit_load_int_immediate(
                emitter,
                abi::int_result_reg(emitter),
                0x7fff_ffff_ffff_fffe,
            );
        }
        // A `?ptr<T>` implementation keeps its union, so address 0 is PHP null.
        let box_ty = if physical.by_ref_return {
            physical_return.clone()
        } else {
            crate::types::mixed_box_php_type(&physical.return_type)
        };
        super::value_boxing::emit_box_current_php_return_as_mixed(
            emitter, &box_ty,
            &format!("{wrapper}_return_box_owned"), &format!("{wrapper}_return_box_done"),
        );
    }
    let stored_return = if box_return_as_mixed { PhpType::Mixed } else { physical_return };
    abi::emit_store_php_return_status(emitter, return_status_offset);
    preserve_return_value(emitter, &stored_return, return_offset);
    if plan.appends_collector() {
        abi::emit_pop_call_operand_owner(emitter);
        abi::load_at_offset(emitter, abi::int_result_reg(emitter), owner_offset);
        abi::emit_store_zero_to_local_slot(emitter, owner_offset);
        abi::emit_call_label(emitter, "__rt_decref_any");
    }
    for &offset in boxed_offsets.iter().rev() {
        abi::emit_pop_call_operand_owner(emitter);
        abi::load_at_offset(emitter, abi::int_result_reg(emitter), offset);
        abi::emit_store_zero_to_local_slot(emitter, offset);
        abi::emit_call_label(emitter, "__rt_decref_any");
    }
    restore_return_value(emitter, &stored_return, return_offset);
    abi::emit_load_php_return_status(emitter, return_status_offset);
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
    Ok(())
}

/// Returns true when two contracts pass the same argument words in the same order.
///
/// Parameter names can differ, and object class names share one pointer representation.
/// Arity, by-reference passing, and the value representation must match for direct forwarding.
fn same_parameter_abi(left: &FunctionSig, right: &FunctionSig) -> bool {
    left.ref_params == right.ref_params
        && left.variadic.is_some() == right.variadic.is_some()
        && left.params.len() == right.params.len()
        && left
            .params
            .iter()
            .zip(right.params.iter())
            .all(|((_, left_ty), (_, right_ty))| same_physical_param_abi(left_ty, right_ty))
}

/// Returns true when two parameter types have compatible physical value representations.
/// Register count alone does not distinguish boxed cells, pointers, scalars, or tagged values.
fn same_physical_param_abi(left: &PhpType, right: &PhpType) -> bool {
    left.reference_payload_compatible(right)
}

/// Returns whether a source parameter can be boxed for a physical Mixed parameter.
fn can_box_param_as_mixed(source: &PhpType, target: &PhpType) -> bool {
    target.codegen_repr() == PhpType::Mixed
        && source.codegen_repr() != PhpType::Mixed
        && !matches!(source.codegen_repr(), PhpType::Never)
}

/// Returns whether an `int` parameter widens to the inline two-word `?int` representation.
/// Only an ordinary EIR call materializes the tag word; the assembly wrappers cannot.
fn can_tag_param_as_nullable(source: &PhpType, target: &PhpType) -> bool {
    source.codegen_repr() == PhpType::Int && target.codegen_repr() == PhpType::TaggedScalar
}

/// Selects the raw instance or static method symbol for the physical ABI.
fn physical_method_symbol(class_name: &str, method_name: &str, kind: MethodKind) -> String {
    match kind {
        MethodKind::Instance => method_symbol(class_name, method_name),
        MethodKind::Static => static_method_symbol(class_name, method_name),
    }
}

/// Starts the rooted collector with the actual argument count its callee reads at index 0.
///
/// The source-visible entry receives every declared parameter, so that is the count.
fn emit_collector_actual_count(emitter: &mut Emitter, owner_offset: usize, count: usize) {
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), count as i64);
    super::value_boxing::emit_box_current_value_as_mixed(emitter, &PhpType::Int);
    let collector = abi::symbol_scratch_reg(emitter);
    abi::load_at_offset(emitter, collector, owner_offset);
    abi::emit_store_to_address(emitter, abi::int_result_reg(emitter), collector, 24);
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 1);
    abi::emit_store_to_address(emitter, abi::int_result_reg(emitter), collector, 0);
}

/// Registers an initially empty hidden collector slot for call-operand cleanup.
fn emit_empty_collector_owner(emitter: &mut Emitter, owner_offset: usize) {
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 1);
    abi::emit_load_int_immediate(
        emitter,
        abi::int_arg_reg_name(emitter.target, 1),
        PhpType::Mixed.stack_size() as i64,
    );
    abi::emit_call_label(emitter, "__rt_array_new");
    emit_array_value_type_stamp(emitter, abi::int_result_reg(emitter), &PhpType::Mixed);
    abi::store_at_offset(emitter, abi::int_result_reg(emitter), owner_offset);
    let owner_address = abi::tertiary_scratch_reg(emitter);
    abi::emit_frame_slot_address(emitter, owner_address, owner_offset);
    abi::emit_push_call_operand_owner(emitter, owner_address, false);
}

/// Pushes a spilled argument from its frame slot using its target ABI representation.
fn push_frame_value(emitter: &mut Emitter, ty: &PhpType, offset: usize) {
    match ty.codegen_repr() {
        PhpType::Float => {
            let reg = abi::float_result_reg(emitter);
            abi::load_at_offset(emitter, reg, offset);
            abi::emit_push_float_reg(emitter, reg);
        }
        PhpType::Str => {
            let (lo, hi) = abi::string_result_regs(emitter);
            abi::load_at_offset(emitter, lo, offset);
            abi::load_at_offset(emitter, hi, offset - 8);
            abi::emit_push_reg_pair(emitter, lo, hi);
        }
        PhpType::TaggedScalar => {
            let lo = abi::int_result_reg(emitter);
            let hi = crate::codegen_support::sentinels::tagged_scalar_tag_reg(emitter);
            abi::load_at_offset(emitter, lo, offset);
            abi::load_at_offset(emitter, hi, offset - 8);
            abi::emit_push_reg_pair(emitter, lo, hi);
        }
        PhpType::Void | PhpType::Never => {}
        _ => {
            let reg = abi::int_result_reg(emitter);
            abi::load_at_offset(emitter, reg, offset);
            abi::emit_push_reg(emitter, reg);
        }
    }
}

/// Spills the method result before adapter cleanup can clobber its return registers.
fn preserve_return_value(emitter: &mut Emitter, ty: &PhpType, offset: usize) {
    match ty.codegen_repr() {
        PhpType::Float => abi::store_at_offset(emitter, abi::float_result_reg(emitter), offset),
        PhpType::Str => {
            let (lo, hi) = abi::string_result_regs(emitter);
            abi::store_at_offset(emitter, lo, offset);
            abi::store_at_offset(emitter, hi, offset - 8);
        }
        PhpType::TaggedScalar => {
            let lo = abi::int_result_reg(emitter);
            let hi = crate::codegen_support::sentinels::tagged_scalar_tag_reg(emitter);
            abi::store_at_offset(emitter, lo, offset);
            abi::store_at_offset(emitter, hi, offset - 8);
        }
        PhpType::Void | PhpType::Never => {}
        _ => abi::store_at_offset(emitter, abi::int_result_reg(emitter), offset),
    }
}

/// Restores the preserved method result to the target return registers after cleanup.
fn restore_return_value(emitter: &mut Emitter, ty: &PhpType, offset: usize) {
    match ty.codegen_repr() {
        PhpType::Float => abi::load_at_offset(emitter, abi::float_result_reg(emitter), offset),
        PhpType::Str => {
            let (lo, hi) = abi::string_result_regs(emitter);
            abi::load_at_offset(emitter, lo, offset);
            abi::load_at_offset(emitter, hi, offset - 8);
        }
        PhpType::TaggedScalar => {
            let lo = abi::int_result_reg(emitter);
            let hi = crate::codegen_support::sentinels::tagged_scalar_tag_reg(emitter);
            abi::load_at_offset(emitter, lo, offset);
            abi::load_at_offset(emitter, hi, offset - 8);
        }
        PhpType::Void | PhpType::Never => {}
        _ => abi::load_at_offset(emitter, abi::int_result_reg(emitter), offset),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Constructs a checker signature fixture with the requested parameters and variadic marker.
    fn signature(params: Vec<(String, PhpType)>, variadic: Option<String>) -> FunctionSig {
        let len = params.len();
        FunctionSig {
            params,
            param_type_exprs: vec![None; len],
            param_attributes: vec![Vec::new(); len],
            defaults: vec![None; len],
            return_type: PhpType::Str,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false; len],
            declared_params: vec![true; len],
            variadic,
            deprecation: None,
            is_generator: false,
        }
    }

    /// Existing generated collectors allow fixed-prefix boxing without weakening tail contracts.
    #[test]
    fn planner_forwards_generated_collectors_while_boxing_contravariant_parameters() {
        let hidden = crate::func_args::HIDDEN_ARGS_PARAM.to_string();
        let source = signature(vec![
            ("label".into(), PhpType::Str), ("number".into(), PhpType::Float),
            (hidden.clone(), PhpType::Array(Box::new(PhpType::Mixed))),
        ], Some(hidden));
        let mut physical = source.clone();
        physical.params[0].1 = PhpType::Mixed;
        physical.params[1].1 = PhpType::Mixed;
        assert_eq!(plan_method_abi(&source, &physical), Ok(MethodAbiPlan::BoxArguments));

        physical.ref_params[2] = true;
        assert!(plan_method_abi(&source, &physical).is_err());
        physical.ref_params[2] = false;
        physical.params[2].1 = PhpType::Array(Box::new(PhpType::Int));
        assert!(plan_method_abi(&source, &physical).is_err());
        physical.params[2].1 = source.params[2].1.clone();
        physical.defaults[0] = Some(crate::parser::ast::Expr::new(
            crate::parser::ast::ExprKind::StringLiteral("default".into()), crate::span::Span::dummy(),
        ));
        // The optional parameter makes the collector start with an actual count the caller's
        // tail lacks: it must be rebuilt by an ordinary call, never forwarded.
        assert_eq!(plan_method_abi(&source, &physical), Ok(MethodAbiPlan::OptionalDefaults));
    }

    /// Every target forwards an existing collector while boxing fixed values and a void result.
    #[test]
    fn generated_collector_forwarding_emits_on_all_targets_without_an_empty_tail() {
        let hidden = crate::func_args::HIDDEN_ARGS_PARAM.to_string();
        let mut source = signature(vec![
            ("label".into(), PhpType::Str), ("number".into(), PhpType::Float),
            (hidden.clone(), PhpType::Array(Box::new(PhpType::Mixed))),
        ], Some(hidden));
        source.return_type = PhpType::Mixed;
        let mut physical = source.clone();
        physical.params[0].1 = PhpType::Mixed;
        physical.params[1].1 = PhpType::Mixed;
        physical.return_type = PhpType::Void;
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for kind in [MethodKind::Instance, MethodKind::Static] {
                let mut emitter = Emitter::new(crate::codegen_support::platform::Target::parse(target).unwrap());
                emit_method_adapter(&mut emitter, "_test_forwarded_tail", "_test_forwarded_tail_callee",
                    kind, &source, &physical, true).unwrap();
                let asm = emitter.output();
                assert!(asm.contains("_test_forwarded_tail_callee"), "{target}: {asm}");
                assert!(!asm.contains("__rt_array_new"), "{target}: {asm}");
                assert!(asm.contains("__rt_mixed_from_value"), "{target}: {asm}");
            }
        }
    }

    /// A source-visible entry tells a counting callee how many arguments it received.
    #[test]
    fn empty_collector_starts_with_the_actual_count_of_an_optional_signature() {
        let hidden = crate::func_args::HIDDEN_ARGS_PARAM.to_string();
        let source = signature(vec![("label".into(), PhpType::Str)], None);
        let mut source_optional = source.clone();
        source_optional.defaults[0] = Some(crate::parser::ast::Expr::new(
            crate::parser::ast::ExprKind::StringLiteral("default".into()), crate::span::Span::dummy(),
        ));
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for (source, counts) in [(&source, false), (&source_optional, true)] {
                let mut physical = source.clone();
                physical.params.push((hidden.clone(), PhpType::Array(Box::new(PhpType::Mixed))));
                physical.param_type_exprs.push(None);
                physical.param_attributes.push(Vec::new());
                physical.defaults.push(None);
                physical.ref_params.push(false);
                physical.declared_params.push(false);
                physical.variadic = Some(hidden.clone());
                let mut emitter = Emitter::new(crate::codegen_support::platform::Target::parse(target).unwrap());
                emit_method_adapter(&mut emitter, "_test_counted", "_test_counted_callee",
                    MethodKind::Instance, source, &physical, false).unwrap();
                let asm = emitter.output();
                assert!(asm.contains("__rt_array_new"), "{target}: {asm}");
                assert_eq!(asm.contains("__rt_mixed_from_value"), counts, "{target}: {asm}");
            }
        }
    }

    /// Promotion of an equally variadic collector uses EIR, including hidden count transport.
    #[test]
    fn planner_reboxes_equally_variadic_collectors_without_weakening_reference_abi() {
        let source = signature(vec![("x".into(), PhpType::Int),
            ("rest".into(), PhpType::Array(Box::new(PhpType::Int)))], Some("rest".into()));
        assert_eq!(plan_method_abi(&source, &source), Ok(MethodAbiPlan::Direct));
        let mut physical = source.clone();
        physical.params[1].1 = PhpType::Array(Box::new(PhpType::Mixed));
        assert_eq!(plan_method_abi(&source, &physical), Ok(MethodAbiPlan::OptionalDefaults));
        physical.params.insert(1, (crate::func_args::HIDDEN_ARGC_PARAM.into(), PhpType::Int));
        physical.param_type_exprs.insert(1, None);
        physical.param_attributes.insert(1, Vec::new());
        physical.defaults.insert(1, None);
        physical.ref_params.insert(1, false);
        physical.declared_params.insert(1, false);
        assert_eq!(plan_method_abi(&source, &physical), Ok(MethodAbiPlan::OptionalDefaults));
        physical.ref_params[2] = true;
        assert!(plan_method_abi(&source, &physical).is_err());
        physical.ref_params[2] = false;
        physical.params[2].1 = PhpType::Array(Box::new(PhpType::Str));
        assert!(plan_method_abi(&source, &physical).is_err());
    }

    /// Shorter variadics absorb fixed slots through EIR without accepting incompatible references.
    #[test]
    fn planner_routes_absorbed_fixed_parameters_to_eir() {
        let fixed = signature(vec![("x".into(), PhpType::Int), ("y".into(), PhpType::Int)], None);
        let source_variadic = signature(vec![("x".into(), PhpType::Int),
            ("rest".into(), PhpType::Array(Box::new(PhpType::Int)))], Some("rest".into()));
        let mut physical = signature(vec![("rest".into(), PhpType::Array(Box::new(PhpType::Int)))], Some("rest".into()));
        assert_eq!(plan_method_abi(&fixed, &physical), Ok(MethodAbiPlan::OptionalDefaults));
        assert_eq!(plan_method_abi(&source_variadic, &physical), Ok(MethodAbiPlan::OptionalDefaults));
        physical.ref_params[0] = true;
        assert!(plan_method_abi(&fixed, &physical).is_err());
        physical.ref_params[0] = false;
        let mut incompatible_tail = source_variadic.clone();
        incompatible_tail.params[1].1 = PhpType::Array(Box::new(PhpType::Str));
        assert!(plan_method_abi(&incompatible_tail, &physical).is_err());
        physical.params[0].1 = PhpType::Array(Box::new(PhpType::Str));
        assert!(plan_method_abi(&fixed, &physical).is_err());
    }

    /// A parameter that became optional needs EIR only when the frame differs: a null tag word,
    /// or a surplus collector that must start with the actual argument count.
    #[test]
    fn planner_routes_newly_optional_parameters_by_frame() {
        let default = || Some(crate::parser::ast::Expr::new(
            crate::parser::ast::ExprKind::IntLiteral(3), crate::span::Span::dummy(),
        ));
        let source = signature(vec![("x".to_string(), PhpType::Int)], None);
        let mut physical = source.clone();
        physical.defaults[0] = default();
        assert_eq!(plan_method_abi(&source, &physical), Ok(MethodAbiPlan::Direct));
        physical.params[0].1 = PhpType::TaggedScalar;
        assert_eq!(plan_method_abi(&source, &physical), Ok(MethodAbiPlan::OptionalDefaults));
        physical.ref_params[0] = true;
        assert!(plan_method_abi(&source, &physical).is_err());

        let hidden = crate::func_args::HIDDEN_ARGS_PARAM.to_string();
        let counting = signature(vec![
            ("x".to_string(), PhpType::Int),
            (hidden.clone(), PhpType::Array(Box::new(PhpType::Mixed))),
        ], Some(hidden));
        let mut optional_counting = counting.clone();
        optional_counting.defaults[0] = default();
        for caller in [&source, &counting] {
            assert_eq!(plan_method_abi(caller, &optional_counting), Ok(MethodAbiPlan::OptionalDefaults));
        }
        assert_eq!(plan_method_abi(&counting, &counting), Ok(MethodAbiPlan::Direct));
    }

    /// A fixed parameter widened in front of an unchanged source variadic is rebuilt through EIR.
    #[test]
    fn planner_routes_widened_parameter_before_source_variadic_to_eir() {
        let source = signature(vec![
            ("x".into(), PhpType::Int), ("rest".into(), PhpType::Array(Box::new(PhpType::Int))),
        ], Some("rest".into()));
        assert_eq!(plan_method_abi(&source, &source), Ok(MethodAbiPlan::Direct));
        for widened in [PhpType::TaggedScalar, PhpType::Mixed] {
            let mut physical = source.clone();
            physical.params[0].1 = widened;
            assert_eq!(plan_method_abi(&source, &physical), Ok(MethodAbiPlan::OptionalDefaults));
            physical.ref_params[0] = true;
            assert!(plan_method_abi(&source, &physical).is_err());
        }
    }

    /// Extra optional parameters select EIR adaptation without weakening required or reference shapes.
    #[test]
    fn planner_routes_optional_defaults_to_eir() {
        let source = signature(vec![("x".to_string(), PhpType::Int)], None);
        let mut physical = signature(vec![
            ("x".to_string(), PhpType::Int), ("extra".to_string(), PhpType::Int),
        ], None);
        physical.defaults[1] = Some(crate::parser::ast::Expr::new(
            crate::parser::ast::ExprKind::IntLiteral(2), crate::span::Span::dummy(),
        ));
        assert_eq!(plan_method_abi(&source, &physical).unwrap(), MethodAbiPlan::OptionalDefaults);
        physical.ref_params[0] = true;
        assert!(plan_method_abi(&source, &physical).is_err());
        physical.ref_params[0] = false;
        physical.defaults[1] = None;
        assert!(plan_method_abi(&source, &physical).is_err());
    }

    /// Captured interface slots use declared shapes for optional and source-variadic widening.
    #[test]
    fn planner_routes_oct9_captured_shapes_to_eir() {
        let hidden = crate::func_args::HIDDEN_ARGS_PARAM.to_string();
        let source = signature(vec![
            ("x".to_string(), PhpType::Int),
            (hidden.clone(), PhpType::Array(Box::new(PhpType::Mixed))),
        ], Some(hidden.clone()));
        let mut optional = signature(vec![
            ("x".to_string(), PhpType::Int), ("extra".to_string(), PhpType::Int),
            (hidden.clone(), PhpType::Array(Box::new(PhpType::Mixed))),
        ], Some(hidden));
        optional.defaults[1] = Some(crate::parser::ast::Expr::new(
            crate::parser::ast::ExprKind::IntLiteral(2), crate::span::Span::dummy(),
        ));
        assert_eq!(plan_method_abi(&source, &optional).unwrap(), MethodAbiPlan::OptionalDefaults);
        let variadic = signature(vec![
            ("x".to_string(), PhpType::Int),
            ("rest".to_string(), PhpType::Array(Box::new(PhpType::Int))),
        ], Some("rest".to_string()));
        assert_eq!(plan_method_abi(&source, &variadic).unwrap(), MethodAbiPlan::OptionalDefaults);
        optional.defaults[1] = None;
        assert!(plan_method_abi(&source, &optional).is_err());
    }

    /// A single generated collector difference has a dedicated target-aware adapter.
    #[test]
    /// Verifies ABI planning accepts one compiler-generated collector appended to a source signature.
    fn planner_accepts_only_one_generated_collector_difference() {
        let source = signature(vec![("name".to_string(), PhpType::Str)], None);
        let mut physical = source.clone();
        physical.params.push((
            crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            PhpType::Array(Box::new(PhpType::Mixed)),
        ));
        physical.param_type_exprs.push(None);
        physical.param_attributes.push(Vec::new());
        physical.defaults.push(None);
        physical.ref_params.push(false);
        physical.declared_params.push(false);
        physical.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());
        assert_eq!(
            plan_method_abi(&source, &physical).unwrap(),
            MethodAbiPlan::AppendEmptyCollector
        );
    }

    /// A source variadic's unknown count cannot be synthesized by the fixed-signature adapter.
    #[test]
    /// Verifies ABI planning rejects unsupported actual-count adaptation for source variadics.
    fn planner_rejects_source_variadic_actual_count_adaptation() {
        let source = signature(
            vec![("values".to_string(), PhpType::Mixed)],
            Some("values".to_string()),
        );
        let mut physical = source.clone();
        physical.params.insert(
            0,
            (crate::func_args::HIDDEN_ARGC_PARAM.to_string(), PhpType::Int),
        );
        physical.param_type_exprs.insert(0, None);
        physical.param_attributes.insert(0, Vec::new());
        physical.defaults.insert(0, None);
        physical.ref_params.insert(0, false);
        physical.declared_params.insert(0, false);
        assert!(plan_method_abi(&source, &physical)
            .unwrap_err()
            .contains("actual-count"));
    }

    /// Source variadics retain their raw physical entry and every hidden argc argument.
    #[test]
    /// Verifies source vtables retain raw variadic ABI and preserve injected argument-count slots.
    fn source_vtable_keeps_source_variadics_raw_and_never_drops_an_injected_hidden_argc() {
        let mut physical = signature(
            vec![("values".to_string(), PhpType::Mixed)],
            Some("values".to_string()),
        );
        assert_eq!(
            source_vtable_entry_symbol("C", "sort", &physical, MethodKind::Static).unwrap(),
            static_method_symbol("C", "sort")
        );
        physical.params.insert(
            0,
            (crate::func_args::HIDDEN_ARGC_PARAM.to_string(), PhpType::Int),
        );
        physical.param_type_exprs.insert(0, None);
        physical.param_attributes.insert(0, Vec::new());
        physical.defaults.insert(0, None);
        physical.ref_params.insert(0, false);
        physical.declared_params.insert(0, false);
        // The hidden actual count rides the same physical entry every vtable caller already uses
        // for a source variadic, so the source slot stays the raw symbol.
        assert_eq!(
            source_vtable_entry_symbol("C", "sort", &physical, MethodKind::Static).unwrap(),
            static_method_symbol("C", "sort")
        );

        // A fixed signature carrying the injected count has no such caller and must be rejected.
        let mut fixed = physical.clone();
        fixed.variadic = None;
        assert!(source_vtable_entry_symbol("C", "sort", &fixed, MethodKind::Static)
            .unwrap_err()
            .contains("actual-count"));
    }

    /// Rejects boxed, pointer, and tagged arguments that merely share register counts.
    #[test]
    fn planner_rejects_incompatible_value_representations() {
        // An object pointer and a Mixed cell pointer occupy one word, but the callee
        // must not interpret the cell address as an object pointer.
        let caller = signature(
            vec![
                ("offset".to_string(), PhpType::Mixed),
                ("value".to_string(), PhpType::Mixed),
            ],
            None,
        );
        let mut physical = caller.clone();
        physical.params[1] = (
            "iterator".to_string(),
            PhpType::Object("Iterator".to_string()),
        );
        assert!(plan_method_abi(&caller, &physical)
            .unwrap_err()
            .contains("unsupported physical signature difference"));

        let mut raw_pointer = caller.clone();
        raw_pointer.params[1].1 = PhpType::Object("Iterator".to_string());
        let mut raw_integer = raw_pointer.clone();
        raw_integer.params[1].1 = PhpType::Int;
        assert!(plan_method_abi(&raw_pointer, &raw_integer)
            .unwrap_err()
            .contains("unsupported physical signature difference"));

        let mut string_pair = caller.clone();
        string_pair.params[1].1 = PhpType::Str;
        let mut tagged_pair = string_pair.clone();
        tagged_pair.params[1].1 = PhpType::TaggedScalar;
        assert!(plan_method_abi(&string_pair, &tagged_pair)
            .unwrap_err()
            .contains("unsupported physical signature difference"));

        physical.params[1] = ("value".to_string(), PhpType::Int);
        assert!(plan_method_abi(&caller, &physical)
            .unwrap_err()
            .contains("unsupported physical signature difference"));

        // A parameter that changes register class is still an unsupported difference.
        let mut float_physical = caller.clone();
        float_physical.params[1] = ("value".to_string(), PhpType::Float);
        assert!(plan_method_abi(&caller, &float_physical)
            .unwrap_err()
            .contains("unsupported physical signature difference"));

        let mut by_ref_caller = raw_pointer.clone();
        by_ref_caller.ref_params[1] = true;
        let mut by_ref_mixed = by_ref_caller.clone();
        by_ref_mixed.params[1].1 = PhpType::Mixed;
        assert!(plan_method_abi(&by_ref_caller, &by_ref_mixed)
            .unwrap_err()
            .contains("unsupported physical signature difference"));
    }

    /// Reference returns preserve one pointer rather than boxing the pointed-to value.
    #[test]
    /// Verifies reference-return adapters preserve the alias pointer without boxing the referenced value.
    fn by_reference_return_is_preserved_as_one_pointer_and_never_value_boxed() {
        let mut caller = signature(Vec::new(), None);
        caller.return_type = PhpType::Mixed;
        caller.by_ref_return = true;
        let mut physical = caller.clone();
        physical.return_type = PhpType::Str;
        physical.params.push((
            crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            PhpType::Array(Box::new(PhpType::Mixed)),
        ));
        physical.param_type_exprs.push(None);
        physical.param_attributes.push(Vec::new());
        physical.defaults.push(None);
        physical.ref_params.push(false);
        physical.declared_params.push(false);
        physical.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());

        let mut mismatched_caller = caller.clone();
        mismatched_caller.by_ref_return = false;
        assert_eq!(plan_method_abi(&mismatched_caller, &physical).unwrap(),
            MethodAbiPlan::OptionalDefaults);

        let mut emitter = Emitter::new(
            crate::codegen_support::platform::Target::parse("linux-x86_64").unwrap(),
        );
        emit_method_adapter(
            &mut emitter,
            "_test_by_ref_adapter",
            "_test_by_ref_physical",
            MethodKind::Instance,
            &caller,
            &physical,
            false,
        )
        .unwrap();
        assert!(!emitter.output().contains("__rt_mixed_from_value"));
        assert!(emit_method_adapter(
            &mut Emitter::new(
                crate::codegen_support::platform::Target::parse("linux-x86_64").unwrap(),
            ),
            "_test_invalid_by_ref_box",
            "_test_by_ref_physical",
            MethodKind::Instance,
            &caller,
            &physical,
            true,
        )
        .unwrap_err()
        .contains("by-reference"));
    }

    /// Ensures every target materializes a null payload before boxing an untyped void return.
    #[test]
    fn interface_wrapper_boxes_void_return_on_all_targets() {
        let mut caller = signature(Vec::new(), None);
        caller.return_type = PhpType::Mixed;
        let mut physical = caller.clone();
        physical.return_type = PhpType::Void;

        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(
                crate::codegen_support::platform::Target::parse(target).unwrap(),
            );
            emit_method_adapter(
                &mut emitter,
                "_test_interface_wrapper",
                "_test_void_method",
                MethodKind::Instance,
                &caller,
                &physical,
                true,
            )
            .unwrap();
            let asm = emitter.output();
            assert!(asm.contains("__rt_mixed_from_value"), "{target}");
            let null_payload = if target == "linux-x86_64" {
                "mov rax, 9223372036854775806"
            } else {
                "movz x0, #0xfffe"
            };
            assert!(asm.contains(null_payload), "{target}");
        }
    }

    /// Adapter cleanup preserves the PHP owner marker and boxed strings retire their raw owner.
    #[test]
    fn source_adapter_preserves_and_consumes_return_owners_on_all_targets() {
        let mut caller = signature(vec![("value".into(), PhpType::Int)], None);
        caller.return_type = PhpType::Str;
        let mut physical = caller.clone();
        physical.params[0].1 = PhpType::Mixed;
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for boxed in [false, true] {
                let mut emitter = Emitter::new(
                    crate::codegen_support::platform::Target::parse(target).unwrap(),
                );
                emit_method_adapter(&mut emitter, "_owner_adapter", "_owner_implementation",
                    MethodKind::Instance, &caller, &physical, boxed).unwrap();
                let asm = emitter.output();
                let call = asm.find(if target == "linux-x86_64" {
                    "call _owner_implementation"
                } else { "bl _owner_implementation" }).unwrap();
                let save = asm[call..].find(if target == "linux-x86_64" {
                    "mov QWORD PTR [rbp - 96], r11"
                } else { "stur x15, [x29, #-96]" }).unwrap() + call;
                let cleanup = asm[save..].find("__rt_decref_any").unwrap() + save;
                let restore = asm[cleanup..].find(if target == "linux-x86_64" {
                    "mov r11, QWORD PTR [rbp - 96]"
                } else { "ldur x15, [x29, #-96]" }).unwrap() + cleanup;
                assert!(call < save && save < cleanup && cleanup < restore, "{target}");
                if boxed {
                    let branch = asm[call..].find("_owner_adapter_return_box_owned").unwrap() + call;
                    let release = asm[call..].find("__rt_heap_free_safe").unwrap() + call;
                    assert!(branch < release && release < save, "{target}: box and retire while arguments are rooted");
                }
            }
        }
    }

    /// Typed arguments widened to mixed are boxed and released on every supported target.
    #[test]
    fn interface_wrapper_boxes_widened_parameters_on_all_targets() {
        let caller = signature(vec![
            ("user".to_string(), PhpType::Object("User".to_string())),
            ("label".to_string(), PhpType::Str),
        ], None);
        let mut physical = caller.clone();
        physical.params[0].1 = PhpType::Mixed;
        physical.params[1].1 = PhpType::Mixed;
        assert_eq!(plan_method_abi(&caller, &physical).unwrap(), MethodAbiPlan::BoxArguments);

        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(
                crate::codegen_support::platform::Target::parse(target).unwrap(),
            );
            emit_method_adapter(
                &mut emitter,
                "_test_interface_wrapper",
                "_test_mixed_method",
                MethodKind::Instance,
                &caller,
                &physical,
                false,
            )
            .unwrap();
            let asm = emitter.output();
            assert_eq!(asm.matches("__rt_mixed_from_value").count(), 2, "{target}");
            assert_eq!(asm.matches("__rt_decref_any").count(), 2, "{target}");
            assert!(asm.find("param $source_method_arg").unwrap()
                < asm.find("__rt_mixed_from_value").unwrap(), "{target}");
            assert!(asm.find("_test_mixed_method").unwrap()
                < asm.find("__rt_decref_any").unwrap(), "{target}");
        }
    }

    /// Arguments spill before allocation and collector owners balance on every supported target.
    #[test]
    /// Verifies every target spills arguments before allocation and balances hidden collector ownership.
    fn emitter_spills_before_allocating_and_balances_collector_ownership_on_all_targets() {
        let source = signature(vec![("name".to_string(), PhpType::Str)], None);
        let mut physical = source.clone();
        physical.params.push((
            crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            PhpType::Array(Box::new(PhpType::Mixed)),
        ));
        physical.param_type_exprs.push(None);
        physical.param_attributes.push(Vec::new());
        physical.defaults.push(None);
        physical.ref_params.push(false);
        physical.declared_params.push(false);
        physical.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());

        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(
                crate::codegen_support::platform::Target::parse(target).unwrap(),
            );
            emit_method_adapter(
                &mut emitter,
                "_test_source_adapter",
                "_test_physical_method",
                MethodKind::Instance,
                &source,
                &physical,
                false,
            )
            .unwrap();
            let asm = emitter.output();
            let spill = asm.find("param $source_method_arg").unwrap();
            let allocation = asm.find("__rt_array_new").unwrap();
            let publish = asm.find("__rt_cleanup_call_operand_owner").unwrap();
            let call = asm.find("_test_physical_method").unwrap();
            let detach = asm.rfind("_exc_call_frame_top").unwrap();
            let release = asm.find("__rt_decref_any").unwrap();
            assert!(spill < allocation, "{target}: inputs must be spilled before allocation");
            assert!(allocation < publish, "{target}: allocation must precede publication");
            assert!(publish < call, "{target}: owner must be visible before entering PHP");
            assert!(call < detach, "{target}: normal return must detach the cleanup record");
            assert!(detach < release, "{target}: detach must precede normal decref");
            let stamp = if target == "linux-x86_64" {
                "mov r12, 7"
            } else {
                "mov x11, #7"
            };
            assert!(asm.contains(stamp), "{target}: {asm}");

            let mut wide_source = signature(
                (0..10)
                    .map(|index| (format!("arg{index}"), PhpType::Int))
                    .collect(),
                None,
            );
            wide_source.return_type = PhpType::Int;
            let mut wide_physical = wide_source.clone();
            wide_physical.params.push((
                crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
                PhpType::Array(Box::new(PhpType::Mixed)),
            ));
            wide_physical.param_type_exprs.push(None);
            wide_physical.param_attributes.push(Vec::new());
            wide_physical.defaults.push(None);
            wide_physical.ref_params.push(false);
            wide_physical.declared_params.push(false);
            wide_physical.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());
            let mut wide_emitter = Emitter::new(
                crate::codegen_support::platform::Target::parse(target).unwrap(),
            );
            emit_method_adapter(
                &mut wide_emitter,
                "_test_static_source_adapter",
                "_test_static_physical",
                MethodKind::Static,
                &wide_source,
                &wide_physical,
                false,
            )
            .unwrap();
            let wide_asm = wide_emitter.output();
            assert!(wide_asm.contains("from caller stack"), "{target}: {wide_asm}");
            assert!(wide_asm.contains("_test_static_physical"), "{target}: {wide_asm}");
        }
    }
}
