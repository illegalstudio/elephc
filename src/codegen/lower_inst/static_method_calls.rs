//! Purpose:
//! Lowers static, lexical-instance, late-bound, and Fiber static method calls.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;

/// Lowers a direct static-method call on a named class receiver.
///
/// A late-bound `static::` call that can still be overridden checks literal parameters
/// against the runtime called class. Early-bound and final calls keep the resolved signature.
pub(super) fn lower_static_method_call(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let raw_target = method_name_data(ctx, inst)?.to_string();
    // `@this@Class::m` calls Class's instance method on `$this`: the EIR dispatch for a
    // late-bound call whose lexical method is private chose Class already.
    if let Some(target) = raw_target.strip_prefix("@this@") {
        let (receiver_label, method_name) = parse_static_method_target(target)?;
        let receiver = resolve_static_method_receiver(ctx, receiver_label)?;
        return lower_lexical_instance_static_method_call(ctx, inst, receiver.as_str(), method_name);
    }
    let (raw_target, late_private_arms) = split_late_private_dispatch(&raw_target)?;
    let object_static = raw_target.starts_with("@object@");
    // `@forward@Class::m` calls Class's method with `static` forwarded from this frame: the
    // EIR dispatch for a late-bound call whose lexical method is private chose Class already
    // (`ir_lower::expr::private_late_static_calls`).
    let forwarded_static = raw_target.starts_with("@forward@");
    let target = raw_target
        .strip_prefix("@object@")
        .or_else(|| raw_target.strip_prefix("@forward@"))
        .unwrap_or(&raw_target)
        .to_string();
    let adjusted;
    let (inst, object_value) = if object_static {
        let object = *inst.operands.first().ok_or_else(|| {
            CodegenIrError::invalid_module("object static method call without a receiver")
        })?;
        let mut adjusted_inst = inst.clone();
        adjusted_inst.operands = inst.operands[1..].to_vec().into();
        adjusted = adjusted_inst;
        (&adjusted, Some(object))
    } else {
        (inst, None)
    };
    let (receiver_label, method_name) = parse_static_method_target(&target)?;
    // The copy of a closure for the scope-less binding of `Closure::bind($f, null, null)`.
    if matches!(receiver_label, "self" | "static" | "parent") && current_method_class(ctx).is_err() {
        exceptions::emit_error(
            ctx,
            &format!("Cannot access \"{receiver_label}\" when no class scope is active"),
        );
        return Ok(());
    }
    let receiver = resolve_static_method_receiver(ctx, receiver_label)?;
    if is_static_fiber_get_current_call(&receiver, method_name) {
        return lower_static_fiber_get_current(ctx, inst);
    }
    if is_static_fiber_suspend_call(&receiver, method_name) {
        return lower_static_fiber_suspend(ctx, inst);
    }
    if let Some(()) =
        enums::try_lower_enum_static_method(ctx, receiver.as_str(), method_name, inst)?
    {
        return Ok(());
    }
    if !ctx.module.class_infos.contains_key(receiver.as_str())
        && !ctx.module.extern_class_infos.contains_key(receiver.as_str())
        && !ctx.module.packed_class_infos.contains_key(receiver.as_str())
        && !builtins::has_eval_context(ctx)
    {
        exceptions::emit_error(ctx, &format!("Class \"{}\" not found", receiver));
        return Ok(());
    }
    let called_class_id = match object_value {
        Some(object) => CalledClassIdArg::Object(object),
        None if forwarded_static => resolve_static_called_class_arg(ctx, "static", &receiver)?,
        None => resolve_static_called_class_arg(ctx, receiver_label, &receiver)?,
    };
    if let Some(intrinsic) = runtime_backed_static_intrinsic(receiver.as_str(), method_name) {
        return lower_static_runtime_intrinsic(
            ctx,
            inst,
            receiver.as_str(),
            method_name,
            &called_class_id,
            intrinsic,
        );
    }
    let late_bound_static = object_value.is_some()
        || forwarded_static
        || is_late_bound_static_receiver(receiver_label);
    let Some(receiver_info) = ctx.module.class_infos.get(receiver.as_str()) else {
        if builtins::has_eval_context(ctx) {
            return builtins::lower_eval_static_method_call(
                ctx,
                inst,
                receiver.as_str(),
                method_name,
            );
        }
        return Err(CodegenIrError::unsupported(format!(
            "static method call on unknown class {}",
            receiver
        )));
    };
    let method_key = php_symbol_key(method_name);
    let impl_class = receiver_info
        .static_method_impl_classes
        .get(&method_key)
        .map(String::as_str)
        .unwrap_or(receiver.as_str());
    let impl_info = ctx.module.class_infos.get(impl_class).ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "static method implementation on unknown class {}",
            impl_class
        ))
    })?;
    let Some(callee_sig) = impl_info.static_methods.get(&method_key) else {
        if is_lexical_instance_static_receiver(ctx, receiver_label, receiver.as_str())
            && receiver_info.methods.contains_key(&method_key)
        {
            return lower_lexical_instance_static_method_call(
                ctx,
                inst,
                receiver.as_str(),
                method_name,
            );
        }
        // php resolves the call when it runs. A closure is lowered once per scope it may be bound
        // to, and `self::` in the copy for a class without that method is such a call: the
        // closure of `ProgressIndicator` must not stop every other class of the world.
        if !receiver_info.static_methods.contains_key("__callstatic") {
            exceptions::emit_error(
                ctx,
                &format!("Call to undefined method {}::{}()", receiver, method_name),
            );
            return Ok(());
        }
        return Err(CodegenIrError::unsupported(format!(
            "static method call to unknown method {}",
            target
        )));
    };
    if inst.operands.len() != callee_sig.params.len() {
        return Err(CodegenIrError::unsupported(format!(
            "static method call to {} with {} operands for {} params ({})",
            target,
            inst.operands.len(),
            callee_sig.params.len(),
            callee_sig.params.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ")
        )));
    }
    let param_types = callee_sig
        .params
        .iter()
        .map(|(_, ty)| ty.codegen_repr())
        .collect::<Vec<_>>();
    // A forwarded call names the class whose method every called class in its dispatch arm
    // inherits, so it binds that implementation directly and only forwards `static`.
    let dynamic_static_slot = if late_bound_static && !forwarded_static {
        receiver_info.static_vtable_slots.get(&method_key).copied()
    } else {
        None
    };
    let reference_entries = if dynamic_static_slot.is_some() {
        super::reference_return_dispatch::entries(
            ctx, impl_class, &method_key, callee_sig.by_ref_return,
            crate::codegen_support::source_method_adapters::MethodKind::Static,
            !crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(callee_sig),
        )?
    } else { Vec::new() };
    let overridable_late_static = late_bound_static
        && dynamic_static_slot.is_some()
        && !receiver_info.final_static_methods.contains(&method_key);
    if overridable_late_static {
        emit_late_static_literal_parameter_guards(
            ctx,
            receiver.as_str(),
            &method_key,
            &called_class_id,
            &inst.operands,
        )?;
    } else {
        super::direct_calls::emit_literal_declared_parameter_guards(
            ctx,
            &inst.operands,
            &callee_sig.params,
            &format!("{impl_class}::{method_key}"),
        )?;
    }
    // Object-based static calls dispatch through the receiver's runtime class and must not
    // enter the caller's eval late-static override: a native Base object stays on Base::method
    // even while an eval-declared Child override is active.
    let eval_done_label = if late_bound_static
        && object_value.is_none()
        && !forwarded_static
        && ctx.module.required_runtime_features.eval_bridge
    {
        let no_override_label = ctx.next_label("eval_late_static_no_override");
        let done_label = ctx.next_label("eval_late_static_done");
        builtins::lower_eval_native_frame_static_method_call(
            ctx,
            inst,
            receiver.as_str(),
            method_name,
            &no_override_label,
            &done_label,
        )?;
        ctx.emitter.label(&no_override_label);
        Some(done_label)
    } else {
        None
    };
    let call_args = materialize_static_method_call_args_with_refs(
        ctx,
        &called_class_id,
        &inst.operands,
        &param_types,
        &callee_sig.ref_params,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    if let Some(slot) = dynamic_static_slot {
        emit_dynamic_static_method_call_with_abi(
            ctx,
            slot,
            !crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(
                callee_sig,
            ),
            &reference_entries,
            &callee_sig.return_type,
        )?;
    } else if let Some(arms) = late_private_arms.as_deref() {
        emit_late_private_dispatch_call(ctx, impl_class, &method_key, arms);
    } else {
        abi::emit_call_label(ctx.emitter, &static_method_symbol(impl_class, &method_key));
    }
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    store_compiled_call_result(ctx, inst, &callee_sig.return_type, callee_sig.by_ref_return)?;
    // User callees return an owner independent of the caller's materialized Mixed arguments.
    emit_call_arg_temp_cleanups(ctx, &call_args, None)?;
    emit_ref_arg_writebacks_guarding_result(ctx, &call_args, inst.result, false)?;
    if let Some(done_label) = eval_done_label {
        ctx.emitter.label(&done_label);
    }
    Ok(())
}

/// Splits `@late@Class=id,id;Class=id@static::m` into the call target and the redeclarations
/// that the called class selects (`ir_lower::expr::private_late_static_calls`).
fn split_late_private_dispatch(raw_target: &str) -> Result<(String, Option<Vec<(String, Vec<u64>)>>)> {
    let Some(rest) = raw_target.strip_prefix("@late@") else {
        return Ok((raw_target.to_string(), None));
    };
    let invalid = || CodegenIrError::invalid_module(format!("invalid late private dispatch '{raw_target}'"));
    let (encoded, target) = rest.split_once('@').ok_or_else(invalid)?;
    let mut arms = Vec::new();
    for arm in encoded.split(';') {
        let (class_name, ids) = arm.split_once('=').ok_or_else(invalid)?;
        let ids = ids
            .split(',')
            .map(|id| id.parse::<u64>().map_err(|_| invalid()))
            .collect::<Result<Vec<_>>>()?;
        arms.push((class_name.to_string(), ids));
    }
    Ok((target.to_string(), Some(arms)))
}

/// Calls the scope's private static method, or the same-signature redeclaration the called
/// class selects. The arguments, including the hidden called-class id in the first integer
/// argument register, are already in place, so only the branch target depends on the class.
fn emit_late_private_dispatch_call(
    ctx: &mut FunctionContext<'_>,
    scope_class: &str,
    method_key: &str,
    arms: &[(String, Vec<u64>)],
) {
    let called_class_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let scratch = abi::temp_int_reg(ctx.emitter.target);
    let done_label = ctx.next_label("late_private_done");
    let arm_labels = arms
        .iter()
        .map(|_| ctx.next_label("late_private_arm"))
        .collect::<Vec<_>>();
    // -- branch to the redeclaration the hidden called-class id selects, if any --
    for ((_, class_ids), arm_label) in arms.iter().zip(&arm_labels) {
        for class_id in class_ids {
            abi::emit_load_int_immediate(ctx.emitter, scratch, *class_id as i64);
            ctx.emitter.instruction(&format!("cmp {}, {}", called_class_reg, scratch)); // compare the called-class id with a class that selects a redeclaration
            let branch = match ctx.emitter.target.arch {
                Arch::AArch64 => "b.eq",
                Arch::X86_64 => "je",
            };
            ctx.emitter.instruction(&format!("{} {}", branch, arm_label));      // run that redeclaration for this called class
        }
    }
    // -- every other called class runs the scope's private method, then each arm its own --
    abi::emit_call_label(ctx.emitter, &static_method_symbol(scope_class, method_key));
    for ((class_name, _), arm_label) in arms.iter().zip(&arm_labels) {
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(arm_label);
        abi::emit_call_label(ctx.emitter, &static_method_symbol(class_name, method_key));
    }
    ctx.emitter.label(&done_label);
}

/// Lowers a direct static-method call against a class declared by a previous eval fragment.
pub(super) fn lower_eval_static_method_call(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let target = method_name_data(ctx, inst)?.to_string();
    let (receiver_label, method_name) = parse_static_method_target(&target)?;
    let receiver = resolve_static_method_receiver(ctx, receiver_label)?;
    builtins::lower_eval_static_method_call(ctx, inst, receiver.as_str(), method_name)
}

/// Lowers `self::method()` or `parent::method()` when it targets an instance method.
pub(super) fn lower_lexical_instance_static_method_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    receiver: &str,
    method_name: &str,
) -> Result<()> {
    let this_slot = ctx.local_slot_by_name("this").ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "lexical instance method static call without this in {}",
            ctx.function.name
        ))
    })?;
    let mut target =
        resolve_method_call_target(ctx, receiver, method_name, inst.operands.len() + 1)?;
    target.dynamic_slot = None;
    if objects::lower_builtin_throwable_parent_constructor_call(
        ctx,
        inst,
        &target.impl_class,
        method_name,
        this_slot,
    )? {
        return Ok(());
    }
    super::method_resolution::emit_method_literal_parameter_guards(ctx, &target, &inst.operands)?;
    let receiver_ty = PhpType::Object(receiver.to_string());
    let mut param_types = Vec::with_capacity(target.params.len() + 1);
    param_types.push(receiver_ty.clone());
    param_types.extend(target.params.iter().map(|param| param.codegen_repr()));
    let mut ref_params = Vec::with_capacity(target.ref_params.len() + 1);
    ref_params.push(false);
    ref_params.extend(target.ref_params.iter().copied());
    // Parent constructors share the same managed default-cell policy as fixed construction.
    let ref_cell_lifetime = if method_name.eq_ignore_ascii_case("__construct") {
        constructor_ref_cell_lifetime(ctx, receiver)
    } else {
        RefArgCellLifetime::for_callee(ctx, method_name)
    };
    let call_args = materialize_method_call_args_with_receiver_local_and_refs(
        ctx,
        this_slot,
        &receiver_ty,
        &inst.operands,
        &param_types,
        &ref_params,
        ref_cell_lifetime,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    emit_direct_resolved_method_call(ctx, &target)?;
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    store_method_call_result(ctx, inst, &target)?;
    // The callee's parameter shadows keep any returned Mixed value independently owned.
    emit_call_arg_temp_cleanups(ctx, &call_args, None)?;
    emit_ref_arg_writebacks_guarding_result(ctx, &call_args, inst.result, target.by_ref_return)
}

/// Emits late-static dispatch through either the physical or source-ABI table.
pub(super) fn emit_dynamic_static_method_call_with_abi(
    ctx: &mut FunctionContext<'_>,
    slot: usize,
    source_abi: bool,
    reference_entries: &[super::reference_return_dispatch::ReferenceReturnEntry],
    return_ty: &PhpType,
) -> Result<()> {
    let hidden_called_class_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let class_id_scratch = abi::temp_int_reg(ctx.emitter.target);
    let dispatch_scratch = abi::symbol_scratch_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("mov {}, {}", class_id_scratch, hidden_called_class_reg)); // preserve the forwarded called-class id across static-vtable address materialization
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, {}", class_id_scratch, hidden_called_class_reg)); // preserve the forwarded called-class id across static-vtable address materialization
        }
    }
    let table = if source_abi {
        "_class_source_static_vtable_ptrs"
    } else {
        "_class_static_vtable_ptrs"
    };
    abi::emit_symbol_address(ctx.emitter, dispatch_scratch, table);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr {}, [{}, {}, lsl #3]", dispatch_scratch, dispatch_scratch, class_id_scratch)); // load the class-specific static-vtable pointer from the global table
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{} + {} * 8]", dispatch_scratch, dispatch_scratch, class_id_scratch)); // load the class-specific static-vtable pointer from the global table
        }
    }
    abi::emit_load_from_address(ctx.emitter, dispatch_scratch, dispatch_scratch, slot * 8);
    super::reference_return_dispatch::emit_call(ctx, dispatch_scratch, reference_entries, return_ty)
}

/// Lowers static `Fiber::suspend($value = null)` through the shared runtime helper.
pub(super) fn lower_static_fiber_suspend(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = fiber_single_optional_arg(ctx, &inst.operands, "Fiber::suspend")?;
    emit_optional_mixed_arg(ctx, value)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter)); // preserve the boxed suspend value for target-specific argument loading
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0)); // pass the boxed suspend value as runtime helper argument 1
    // The same park a `yield` gets, for the same reason: this call switches
    // stacks rather than returning, so the frame stays open across whatever the
    // fiber's caller does next and is read as that work's caller.
    let value_arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let result_reg = abi::int_result_reg(ctx.emitter);
    crate::codegen::frame::emit_instr_suspend(ctx, &[value_arg]);
    abi::emit_call_label(ctx.emitter, "__rt_fiber_suspend");
    crate::codegen::frame::emit_instr_resume(ctx, &[result_reg]);
    store_if_result(ctx, inst)
}

/// Lowers static `Fiber::getCurrent()` through the shared runtime helper.
pub(super) fn lower_static_fiber_get_current(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if !inst.operands.is_empty() {
        return Err(CodegenIrError::unsupported(
            "Fiber::getCurrent with EIR arguments",
        ));
    }
    abi::emit_call_label(ctx.emitter, "__rt_fiber_get_current");
    store_if_result(ctx, inst)
}

/// Returns true when a static method call targets PHP's built-in `Fiber::getCurrent`.
pub(super) fn is_static_fiber_get_current_call(receiver: &str, method_name: &str) -> bool {
    php_symbol_key(receiver.trim_start_matches('\\')) == "fiber"
        && php_symbol_key(method_name) == "getcurrent"
}

/// Returns true when a static method call targets PHP's built-in `Fiber::suspend`.
pub(super) fn is_static_fiber_suspend_call(receiver: &str, method_name: &str) -> bool {
    php_symbol_key(receiver.trim_start_matches('\\')) == "fiber"
        && php_symbol_key(method_name) == "suspend"
}

/// Resolves the hidden called-class id argument for a static method call.
pub(super) fn resolve_static_called_class_arg(
    ctx: &FunctionContext<'_>,
    receiver_label: &str,
    receiver: &str,
) -> Result<CalledClassIdArg> {
    let receiver_label = receiver_label.trim_start_matches('\\');
    if matches!(receiver_label, "self" | "parent" | "static") {
        if let Some(slot) = ctx.local_slot_by_name(crate::names::CALLED_CLASS_ID_LOCAL) {
            return Ok(CalledClassIdArg::Local(slot));
        }
        if let Some(slot) = ctx.local_slot_by_name("this") {
            return Ok(CalledClassIdArg::ThisObject(slot));
        }
    }
    let class_info = ctx.module.class_infos.get(receiver).ok_or_else(|| {
        CodegenIrError::unsupported(format!("static method call on unknown class {}", receiver))
    })?;
    Ok(CalledClassIdArg::Immediate(class_info.class_id))
}

/// Resolves lexical `self` and `parent` receivers for static method calls.
pub(super) fn resolve_static_method_receiver(ctx: &FunctionContext<'_>, receiver: &str) -> Result<String> {
    let receiver = receiver.trim_start_matches('\\');
    match receiver {
        "self" => current_method_class(ctx).map(str::to_string),
        "parent" => {
            let class_name = current_method_class(ctx)?;
            ctx.module
                .class_infos
                .get(class_name)
                .and_then(|class| class.parent.clone())
                .ok_or_else(|| {
                    CodegenIrError::unsupported(format!(
                        "parent static method call outside class with parent for {}",
                        ctx.function.name
                    ))
                })
        }
        "static" => current_method_class(ctx).map(str::to_string),
        _ => Ok(receiver.to_string()),
    }
}

/// Checks literal parameters against the called class of an overridable `static::` call.
///
/// The method that lexically contains `static::` may declare `false` or `null` while the
/// runtime called class widens that parameter. Classes outside the lexical class's tree
/// are ignored. Final and early-bound calls do not use this path.
fn emit_late_static_literal_parameter_guards(
    ctx: &mut FunctionContext<'_>,
    ancestor: &str,
    method_key: &str,
    called_class_id: &CalledClassIdArg,
    operands: &[ValueId],
) -> Result<()> {
    if !ctx.module.class_infos.get(ancestor.trim_start_matches('\\'))
        .and_then(|class| class.static_methods.get(method_key))
        .is_some_and(|signature| super::super::literal_method_index::has_literal_parameters(&signature.params))
    {
        return Ok(());
    }
    let indexed = ctx.shared.literal_methods.candidates(
        ctx.module, method_key, true, operands.len(),
    );
    let candidates = indexed.iter().filter(|candidate|
        super::method_dispatch::class_is_same_or_subclass(ctx, &candidate.class_name, ancestor)
    ).collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(());
    }

    let class_id_reg = abi::nested_call_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, class_id_reg);
    super::direct_calls::materialize_called_class_id(ctx, called_class_id)?;
    abi::emit_reg_move(ctx.emitter, class_id_reg, abi::int_result_reg(ctx.emitter));
    let done = ctx.next_label("late_static_literal_done");
    let labels = candidates
        .iter()
        .map(|_| ctx.next_label("late_static_literal_class"))
        .collect::<Vec<_>>();
    // -- select the declared parameter contract from the late-bound called class --
    let compare_reg = abi::secondary_scratch_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            for (candidate, label) in candidates.iter().zip(&labels) {
                abi::emit_load_int_immediate(ctx.emitter, compare_reg, candidate.class_id as i64);
                ctx.emitter.instruction(&format!("cmp {}, {}", class_id_reg, compare_reg)); // compare the late-bound called-class id with this implementation
                ctx.emitter.instruction(&format!("b.eq {}", label));            // check this class when the called class matches
            }
        }
        Arch::X86_64 => {
            for (candidate, label) in candidates.iter().zip(&labels) {
                abi::emit_load_int_immediate(ctx.emitter, compare_reg, candidate.class_id as i64);
                ctx.emitter.instruction(&format!("cmp {}, {}", class_id_reg, compare_reg)); // compare the late-bound called-class id with this implementation
                ctx.emitter.instruction(&format!("je {}", label));              // check this class when the called class matches
            }
        }
    }
    abi::emit_jump(ctx.emitter, &done);
    for (candidate, label) in candidates.iter().zip(&labels) {
        ctx.emitter.label(label);
        super::direct_calls::emit_literal_declared_parameter_guards(
            ctx,
            operands,
            &candidate.params,
            &candidate.callable_name,
        )?;
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&done);
    abi::emit_pop_reg(ctx.emitter, class_id_reg);
    Ok(())
}

/// Returns true for the late-bound static receiver spelling.
pub(super) fn is_late_bound_static_receiver(receiver: &str) -> bool {
    receiver.trim_start_matches('\\') == "static"
}

/// Returns true when static-call syntax names `self`, `parent`, the current class, or an ancestor.
pub(super) fn is_lexical_instance_static_receiver(
    ctx: &FunctionContext<'_>,
    receiver_label: &str,
    resolved_receiver: &str,
) -> bool {
    if matches!(receiver_label.trim_start_matches('\\'), "self" | "parent") {
        return true;
    }
    // A rebindable closure with a bound `$this` forwards it to any class's instance method:
    // `parent::m()` in such a closure is lowered to `Parent::m()` for the bound scope's parent.
    if builtins::eval::has_runtime_closure_scope(ctx) && ctx.local_slot_by_name("this").is_some() {
        return true;
    }
    let Ok(mut current) = current_method_class(ctx) else {
        return false;
    };
    loop {
        if php_symbol_key(current) == php_symbol_key(resolved_receiver) {
            return true;
        }
        let Some(parent) = ctx
            .module
            .class_infos
            .get(current)
            .and_then(|class_info| class_info.parent.as_deref())
        else {
            return false;
        };
        current = parent;
    }
}

/// Returns the lexical class recorded for a closure or encoded in a class-method function name.
pub(super) fn current_method_class<'a>(ctx: &'a FunctionContext<'_>) -> Result<&'a str> {
    if let Some(lexical_class) = ctx.function.lexical_class.as_deref() {
        return Ok(lexical_class);
    }
    ctx.function
        .name
        .rsplit_once("::")
        .map(|(class_name, _)| class_name)
        .ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "lexical static method receiver outside class method {}",
                ctx.function.name
            ))
        })
}

/// Splits an EIR static-method call label into class receiver and method name.
pub(super) fn parse_static_method_target(target: &str) -> Result<(&str, &str)> {
    target.rsplit_once("::").ok_or_else(|| {
        CodegenIrError::invalid_module(format!("invalid static method target '{}'", target))
    })
}
