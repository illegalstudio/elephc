//! Purpose:
//! Resolves method targets and stores direct or dynamic call results.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;
use crate::codegen::emit::Emitter;

/// Resolves method implementation class, canonical key, return type, and ABI arity.
pub(super) fn resolve_method_call_target(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_name: &str,
    operand_count: usize,
) -> Result<MethodCallTarget> {
    let normalized = class_name.trim_start_matches('\\');
    let class_info = ctx.module.class_infos.get(normalized).ok_or_else(|| {
        CodegenIrError::unsupported(format!("method call on unknown class {}", normalized))
    })?;
    let method_key = php_symbol_key(method_name);
    let callee_sig = class_info.methods.get(&method_key).ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "method call to unknown method {}::{}",
            normalized, method_name
        ))
    })?;
    let physical_args = callee_sig.params.len() + 1;
    let (call_sig, source_abi) = if operand_count == physical_args {
        (
            callee_sig.clone(),
            !crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(
                callee_sig,
            ),
        )
    } else {
        let source = crate::codegen_support::source_method_adapters::source_visible_signature(
            callee_sig,
        )
        .map_err(CodegenIrError::unsupported)?;
        if operand_count != source.params.len() + 1 {
            return Err(CodegenIrError::unsupported(format!(
                "method call to {}::{} with {} operands for {} physical or {} source ABI params",
                normalized,
                method_name,
                operand_count,
                physical_args,
                source.params.len() + 1
            )));
        }
        (source, true)
    };
    if source_abi {
        let actual = class_info.methods.get(&method_key).expect("method signature exists");
        crate::codegen_support::source_method_adapters::plan_method_abi(&call_sig, actual)
            .map_err(CodegenIrError::unsupported)?;
    }
    if operand_count != call_sig.params.len() + 1 {
        return Err(CodegenIrError::unsupported(format!(
            "method call to {}::{} has an unresolved ABI shape",
            normalized, method_name
        )));
    }
    let impl_class = class_info
        .method_impl_classes
        .get(&method_key)
        .cloned()
        .unwrap_or_else(|| normalized.to_string());
    let dynamic_slot = class_info.vtable_slots.get(&method_key).copied();
    let has_direct_body = class_method_already_emitted(ctx, &impl_class, &method_key, false);
    if !has_direct_body && dynamic_slot.is_none() {
        return Err(CodegenIrError::unsupported(format!(
            "method call to {}::{} without an emitted EIR method body",
            impl_class, method_name
        )));
    }
    // Object-argument variance can change the instantiation without an inheritance edge.
    // Scalar arguments cannot widen in place and retain the ordinary final-class proof.
    let fixed_instantiation = crate::generics::dispatch::has_fixed_instantiation(normalized);
    // A final receiver with a fixed instantiation cannot select an override.
    // Keep the vtable fallback when this module has no directly callable EIR body.
    let dynamic_slot = if has_direct_body
        && fixed_instantiation
        && (class_info.is_final || class_info.final_methods.contains(&method_key))
    {
        None
    } else {
        dynamic_slot
    };
    Ok(MethodCallTarget {
        impl_class,
        method_key,
        dynamic_slot,
        params: call_sig
            .params
            .iter()
            .map(|(_, ty)| ty.codegen_repr())
            .collect(),
        ref_params: call_sig.ref_params.clone(),
        return_ty: callee_sig.return_type.clone(),
        by_ref_return: callee_sig.by_ref_return,
        source_abi,
    })
}

/// Resolves the vtable call a receiver-bound callable needs when an override can answer for it.
///
/// PHP binds `$o->m(...)` to the method of the receiver's runtime class. `class_name` is the
/// receiver's static class; the result is `None` when every class it can hold runs the same
/// implementation, so the caller keeps its direct call.
pub(super) fn late_bound_instance_method_target(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_key: &str,
) -> Result<Option<MethodCallTarget>> {
    let normalized = class_name.trim_start_matches('\\');
    let Some(class_info) = ctx.module.class_infos.get(normalized) else {
        return Ok(None);
    };
    let Some(sig) = class_info.methods.get(method_key) else {
        return Ok(None);
    };
    if !class_info.vtable_slots.contains_key(method_key) {
        return Ok(None);
    }
    let static_impl = class_info.method_impl_classes.get(method_key);
    let overridden = !crate::generics::dispatch::has_fixed_instantiation(normalized)
        || ctx.module.class_infos.iter().any(|(name, info)| {
            info.method_impl_classes.get(method_key) != static_impl
                && class_is_same_or_subclass(ctx, name, normalized)
        });
    if !overridden {
        return Ok(None);
    }
    let target = resolve_method_call_target(ctx, normalized, method_key, sig.params.len() + 1)?;
    Ok(target.dynamic_slot.is_some().then_some(target))
}

/// Reports whether literal guards need a runtime signature or declaring-class diagnostic.
///
/// Object-only variance preserves final literal parameters, but the actual generic
/// instantiation still supplies the class name in an argument TypeError.
pub(super) fn method_requires_runtime_literal_guards(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    target: &MethodCallTarget,
) -> bool {
    let normalized = class_name.trim_start_matches('\\');
    target.dynamic_slot.is_some()
        && (normalized.contains('<') || ctx.module.class_infos.get(normalized).is_none_or(|class| {
            !class.is_final && !class.final_methods.contains(&target.method_key)
        }))
}

/// Emits an indirect instance call through either the physical or source-ABI vtable.
pub(super) fn emit_dynamic_instance_method_call_with_abi(
    ctx: &mut FunctionContext<'_>,
    slot: usize,
    target: &MethodCallTarget,
) -> Result<()> {
    let reference_entries = super::reference_return_dispatch::entries(
        ctx, &target.impl_class, &target.method_key, target.by_ref_return,
        crate::codegen_support::source_method_adapters::MethodKind::Instance, target.source_abi,
    )?;
    let class_id_reg = abi::temp_int_reg(ctx.emitter.target);
    let dispatch_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(
        ctx.emitter,
        class_id_reg,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        0,
    );
    let table = if target.source_abi {
        "_class_source_vtable_ptrs"
    } else {
        "_class_vtable_ptrs"
    };
    abi::emit_symbol_address(ctx.emitter, dispatch_reg, table);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!(                                   // load the class-specific instance-vtable pointer
                "ldr {}, [{}, {}, lsl #3]",
                dispatch_reg, dispatch_reg, class_id_reg
            ));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!(                                   // load the class-specific instance-vtable pointer
                "mov {}, QWORD PTR [{} + {} * 8]",
                dispatch_reg, dispatch_reg, class_id_reg
            ));
        }
    }
    abi::emit_load_from_address(ctx.emitter, dispatch_reg, dispatch_reg, slot * 8);
    super::reference_return_dispatch::emit_call(ctx, dispatch_reg, &reference_entries, &target.return_ty)
}

/// Calls a resolved target through the ABI selected from its caller-visible signature.
pub(super) fn emit_resolved_method_call(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
) -> Result<()> {
    if let Some(slot) = target.dynamic_slot {
        return emit_dynamic_instance_method_call_with_abi(ctx, slot, target);
    }
    emit_direct_resolved_method_call(ctx, target)
}

/// Calls one statically selected implementation through its validated ABI entry.
pub(super) fn emit_direct_resolved_method_call(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
) -> Result<()> {
    let symbol = if target.source_abi {
        let class_info = ctx.module.class_infos.get(&target.impl_class).ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "source method ABI target on unknown class {}",
                target.impl_class
            ))
        })?;
        let physical = class_info.methods.get(&target.method_key).ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "source method ABI target missing {}::{}",
                target.impl_class, target.method_key
            ))
        })?;
        if crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(physical) {
            crate::codegen_support::source_method_adapters::source_method_entry_symbol(
                &target.impl_class,
                &target.method_key,
                physical,
                crate::codegen_support::source_method_adapters::MethodKind::Instance,
            )
            .map_err(CodegenIrError::unsupported)?
        } else {
            method_symbol(&target.impl_class, &target.method_key)
        }
    } else {
        method_symbol(&target.impl_class, &target.method_key)
    };
    abi::emit_call_label(ctx.emitter, &symbol);
    Ok(())
}

/// Validates an instance method's declared parameters before argument coercion.
pub(super) fn emit_method_literal_parameter_guards(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
    operands: &[ValueId],
) -> Result<()> {
    let signature = ctx.module.class_infos.get(&target.impl_class)
        .and_then(|class| class.methods.get(&target.method_key))
        .ok_or_else(|| CodegenIrError::unsupported(format!(
            "missing declared method signature {}::{}", target.impl_class, target.method_key,
        )))?;
    let parameters = if target.source_abi
        && crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(signature)
    {
        crate::codegen_support::source_method_adapters::source_visible_signature(signature)
            .map_err(CodegenIrError::unsupported)?.params
    } else {
        signature.params.clone()
    };
    super::direct_calls::emit_literal_declared_parameter_guards(
        ctx, operands, &parameters, &format!("{}::{}", target.impl_class, target.method_key),
    )
}

/// Returns true when the current EIR module includes the target class method body.
pub(super) fn class_method_already_emitted(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    ctx.shared.module_callable_index(ctx.module)
        .has_emitted_method(class_name, method_key, is_static)
}

/// Stores a call result, boxing concrete returns for generic EIR result slots.
pub(super) fn store_call_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    return_ty: &PhpType,
) -> Result<()> {
    if let Some(result) = inst.result {
        let result_ty = ctx.value_php_type(result)?;
        // A `?ptr<T>` result boxes by its declared type, so address 0 is PHP null.
        let box_ty = crate::types::mixed_box_php_type(return_ty);
        let return_ty = return_ty.codegen_repr();
        if return_ty == PhpType::Void || result_ty == PhpType::Void {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                0x7fff_ffff_ffff_fffe,
            );
            if matches!(result_ty, PhpType::Mixed | PhpType::Union(_)) {
                emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Void);
            }
            ctx.store_result_value(result)?;
            return Ok(());
        }
        if matches!(result_ty, PhpType::Mixed | PhpType::Union(_)) && return_ty != PhpType::Mixed {
            emit_box_call_result_as_mixed(ctx.emitter, &box_ty);
        }
        ctx.store_result_value(result)?;
    }
    Ok(())
}

/// Boxes a compiled PHP return while retiring only the owner its callee transfers.
///
/// Runtime intrinsics do not publish the private PHP marker and keep using
/// `store_call_result`. Consume the marker before boxing calls can clobber it.
pub(super) fn store_compiled_call_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    return_ty: &PhpType,
    by_ref_return: bool,
) -> Result<()> {
    if by_ref_return {
        if let Some(result) = inst.result {
            if ctx.call_result_transfers_reference(result) {
                // EIR retains the PHP payload type here, then AdoptRefCellPtr consumes this word.
                ctx.store_int_result_value(result)?;
            } else {
                // Erased dispatch can discover a reference-returning implementation only now.
                // Its caller requested a value, so retire the cell after acquiring a snapshot.
                let result_ty = ctx.value_php_type(result)?;
                super::reference_return_dispatch::emit_value_snapshot(ctx, return_ty, &result_ty)?;
                ctx.store_result_value(result)?;
            }
        } else {
            crate::codegen::runtime_callable_invoker::reference_return::emit_boxed_reference_return(
                ctx.emitter, return_ty,
            );
            abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        }
        return Ok(());
    }
    let Some(result) = inst.result else { return Ok(()); };
    let result_ty = ctx.value_php_type(result)?;
    let representation = return_ty.codegen_repr();
    if (representation == PhpType::Mixed
        || !matches!(result_ty, PhpType::Mixed | PhpType::Union(_)))
        && result_ty.codegen_repr() == representation
        && (representation.is_refcounted() || matches!(representation, PhpType::Str | PhpType::Callable))
    {
        // Method-call temporaries own their result even when no ABI boxing is
        // needed. A borrowed static-property return must survive later writes.
        let owned = ctx.next_label("compiled_return_already_owned");
        crate::codegen_support::abi::emit_branch_if_php_return_owned(ctx.emitter, &owned);
        if representation == PhpType::Str {
            abi::emit_call_label(ctx.emitter, "__rt_str_persist");
        } else {
            abi::emit_incref_if_refcounted(ctx.emitter, &representation);
        }
        ctx.emitter.label(&owned);
        return ctx.store_result_value(result);
    }
    if !matches!(result_ty, PhpType::Mixed | PhpType::Union(_))
        || representation == PhpType::Mixed
        || !(representation.is_refcounted() || matches!(representation, PhpType::Str | PhpType::Callable))
    {
        return store_call_result(ctx, inst, return_ty);
    }
    let owned = ctx.next_label("compiled_return_box_owned");
    let done = ctx.next_label("compiled_return_box_done");
    let box_ty = crate::types::mixed_box_php_type(return_ty);
    crate::codegen_support::emit_box_current_php_return_as_mixed(
        ctx.emitter, &box_ty, &owned, &done,
    );
    ctx.store_result_value(result)
}

/// Boxes a call's concrete result for a generic EIR slot.
///
/// The callee hands its caller an owned reference to a heap result, so the box takes that
/// reference over rather than retaining a second one: a method a narrowed receiver's
/// static type does not declare (`if ($shape instanceof Square) { $shape->grow() }`)
/// dispatches through a `Mixed` slot, and the retained copy kept the returned object
/// alive after the box was released, so it was never destructed. Strings keep the
/// copying box, since a returned string may be persistent data the box must not own.
fn emit_box_call_result_as_mixed(emitter: &mut Emitter, return_ty: &PhpType) {
    if matches!(
        return_ty,
        PhpType::Object(_) | PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Callable
    ) {
        emit_box_current_owned_value_as_mixed(emitter, return_ty);
    } else {
        emit_box_current_value_as_mixed(emitter, return_ty);
    }
}

/// Stores a resolved method call's result, honoring by-reference returns.
///
/// A by-reference-returning method hands back a single-word reference-cell pointer in the
/// integer result register (the method body's `Terminator::Return` placed it there), so the
/// result is stored single-word rather than split by the declared `Str`/`Float` return type.
pub(super) fn store_method_call_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: &MethodCallTarget,
) -> Result<()> {
    store_compiled_call_result(ctx, inst, &target.return_ty, target.by_ref_return)
}

/// Resolves an instruction data immediate as a method name.
pub(super) fn method_name_data<'a>(ctx: &'a FunctionContext<'_>, inst: &Instruction) -> Result<&'a str> {
    let data = expect_data(inst)?;
    ctx.module
        .data
        .strings
        .get(data.as_raw() as usize)
        .map(String::as_str)
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))
}

