//! Purpose:
//! Lowers direct and boxed-Mixed instance method dispatch.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;

/// Reports whether the receiver's static class or interface declares the method, or a class
/// handles undeclared calls through `__call`.
///
/// A narrowed receiver keeps its declared type in EIR, so a method only its narrowed class has
/// is absent here and must dispatch on the runtime class instead.
fn static_receiver_declares_method(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_name: &str,
) -> bool {
    let normalized = class_name.trim_start_matches('\\');
    let method_key = php_symbol_key(method_name);
    if let Some(interface_info) = ctx.module.interface_infos.get(normalized) {
        return interface_info.methods.contains_key(&method_key);
    }
    match ctx.module.class_infos.get(normalized) {
        Some(class_info) => {
            class_info.methods.contains_key(&method_key)
                || class_info.methods.contains_key(&php_symbol_key("__call"))
        }
        None => true,
    }
}

/// Lowers a direct instance-method call on a statically known object receiver.
///
/// Overridable methods check literal `false` and `null` parameters on the runtime
/// implementation. Generic final declarations also select the runtime instantiation's
/// diagnostic name, even though object-only variance preserves literal parameter types.
///
/// An explicit `__toString()` call asks the eval bridge first, like every other string
/// conversion: an eval subclass keeps its compiled parent's class id and vtable.
pub(super) fn lower_method_call(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let method_name = method_name_data(ctx, inst)?.to_string();
    if !typed_tostring_call_needs_eval_probe(ctx, object, &method_name)? {
        return lower_native_method_call(ctx, inst, object, method_name);
    }
    let native_label = ctx.next_label("typed_tostring_native");
    let done_label = ctx.next_label("typed_tostring_done");
    builtins::lower_eval_context_free_method_call(
        ctx, inst, object, &method_name, &native_label, &done_label,
    )?;
    ctx.emitter.label(&native_label);
    lower_native_method_call(ctx, inst, object, method_name)?;
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Returns whether a call is `__toString()` on a receiver whose static class an eval class may
/// extend. Mixed and interface receivers already ask the bridge in their own dispatch, except
/// that Throwable interfaces are lowered as intrinsics.
fn typed_tostring_call_needs_eval_probe(
    ctx: &FunctionContext<'_>,
    object: ValueId,
    method_name: &str,
) -> Result<bool> {
    if !ctx.module.required_runtime_features.eval_bridge
        || php_symbol_key(method_name) != "__tostring"
    {
        return Ok(false);
    }
    let Some((class_name, _)) = objects::nullable_object_receiver_class(ctx, object)? else {
        return Ok(false);
    };
    let class_name = class_name.trim_start_matches('\\');
    let intrinsic = is_throwable_standard_method_call(ctx, class_name, method_name);
    Ok(!class_name.is_empty()
        && (intrinsic || ctx.module.class_infos.contains_key(class_name))
        && super::conversions::object_class_dispatches_tostring(ctx, class_name))
}

/// Lowers the compiled dispatch of an instance-method call on a typed receiver.
fn lower_native_method_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    method_name: String,
) -> Result<()> {
    if let Some((class_name, true)) = objects::nullable_object_receiver_class(ctx, object)? {
        if !class_name.is_empty() {
            if !static_receiver_declares_method(ctx, &class_name, &method_name) {
                // A narrowed nullable receiver (`if ($this->shape instanceof Square)`): dispatch
                // on the runtime class, which still reports a call on null.
                return lower_mixed_method_call(ctx, inst, object, &method_name);
            }
            return lower_nullable_receiver_method_call(ctx, inst, object, &class_name, &method_name);
        }
    }
    let object_ty = ctx.value_php_type(object)?.codegen_repr();
    if matches!(&object_ty, PhpType::Object(name) if name.is_empty()) {
        return lower_mixed_method_call(ctx, inst, object, &method_name);
    }
    if matches!(object_ty, PhpType::Mixed | PhpType::Union(_)) {
        return lower_mixed_method_call(ctx, inst, object, &method_name);
    }
    let PhpType::Object(class_name) = object_ty else {
        // PHP raises a catchable Error naming the runtime type. A static int, string,
        // array, bool, or null used to stop compilation instead.
        super::method_dispatch_errors::emit_static_non_object_method_error(
            ctx, object, &method_name, &object_ty,
        )?;
        return Ok(());
    };
    guard_static_method_receiver(ctx, object, &method_name)?;
    if let Some(state) = fiber_state_predicate(&class_name, &method_name) {
        return lower_fiber_state_predicate(ctx, inst, object, state);
    }
    if let Some(intrinsic) = generator_intrinsic(&class_name, &method_name) {
        return lower_generator_intrinsic(ctx, inst, intrinsic);
    }
    if let Some(intrinsic) = callback_filter_intrinsic(&class_name, &method_name) {
        return lower_callback_filter_accept_intrinsic(ctx, inst, intrinsic);
    }
    if is_fiber_start_call(&class_name, &method_name) {
        return lower_fiber_start(ctx, inst, object);
    }
    if is_fiber_resume_call(&class_name, &method_name) {
        return lower_fiber_resume(ctx, inst, object);
    }
    if is_fiber_throw_call(&class_name, &method_name) {
        return lower_fiber_throw(ctx, inst, object);
    }
    if is_fiber_get_return_call(&class_name, &method_name) {
        return lower_fiber_noarg_runtime_method(ctx, inst, object, "__rt_fiber_get_return");
    }
    if let Some(intrinsic) = runtime_backed_instance_intrinsic(&class_name, &method_name) {
        return lower_instance_runtime_intrinsic(ctx, inst, &class_name, &method_name, intrinsic);
    }
    if is_throwable_standard_method_call(ctx, &class_name, &method_name) {
        return lower_throwable_standard_method(ctx, inst, object, &method_name);
    }
    if !static_receiver_declares_method(ctx, &class_name, &method_name) {
        // The checker accepted a method the receiver's static type does not declare, so the
        // receiver was narrowed (`if ($shape instanceof Square)`). Lowering keeps the slot's
        // declared type, so dispatch on the runtime class, as for an untyped receiver.
        return lower_mixed_method_call(ctx, inst, object, &method_name);
    }
    if ctx
        .module
        .interface_infos
        .contains_key(class_name.trim_start_matches('\\'))
    {
        return lower_interface_method_call(ctx, inst, &class_name, &method_name);
    }
    let target = resolve_method_call_target(ctx, &class_name, &method_name, inst.operands.len())?;
    if super::method_resolution::method_requires_runtime_literal_guards(ctx, &class_name, &target) {
        // An override may widen `false` or `null`. The vtable selects that body, so the
        // guard has to read the runtime class rather than the static base signature.
        let receiver_reg = abi::nested_call_reg(ctx.emitter);
        ctx.load_value_to_reg(object, receiver_reg)?;
        super::method_intrinsics::emit_hierarchy_literal_parameter_guards(
            ctx,
            inst,
            &class_name,
            &method_name,
            receiver_reg,
        )?;
    } else {
        super::method_resolution::emit_method_literal_parameter_guards(
            ctx, &target, &inst.operands[1..],
        )?;
    }
    let mut param_types = Vec::with_capacity(target.params.len() + 1);
    param_types.push(PhpType::Object(class_name));
    param_types.extend(target.params.iter().map(|param| param.codegen_repr()));
    let mut ref_params = Vec::with_capacity(target.ref_params.len() + 1);
    ref_params.push(false);
    ref_params.extend(target.ref_params.iter().copied());
    let call_args = materialize_direct_call_args_with_refs_and_options(
        ctx,
        &inst.operands,
        &param_types,
        &ref_params,
        true,
        crate::codegen::lower_inst::RefArgCellLifetime::CallOnly,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    emit_resolved_method_call(ctx, &target)?;
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    store_method_call_result(ctx, inst, &target)?;
    // User callees return an owner independent of the caller's materialized Mixed arguments.
    emit_call_arg_temp_cleanups(ctx, &call_args, None)?;
    emit_ref_arg_writebacks_guarding_result(ctx, &call_args, inst.result, target.by_ref_return)
}

/// Rejects the raw null-container representation before a static object method dispatch.
pub(super) fn guard_static_method_receiver(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
    method_name: &str,
) -> Result<()> {
    let receiver_reg = abi::symbol_scratch_reg(ctx.emitter);
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    let null_label = ctx.next_label("static_method_receiver_null");
    let done_label = ctx.next_label("static_method_receiver_checked");
    ctx.load_value_to_reg(object, receiver_reg)?;
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        receiver_reg,
        scratch_reg,
        &null_label,
    );
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    emit_method_call_on_null_fatal(ctx, method_name);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Lowers an instance-method call whose receiver is boxed as `Mixed`.
pub(super) fn lower_mixed_method_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    method_name: &str,
) -> Result<()> {
    let mut candidates = mixed_method_candidates(ctx, method_name, inst.operands.len())?;
    select_scope_private_method(ctx, &mut candidates, method_name, inst.operands.len());
    // Eval subclasses keep their native backing class id, so identity must precede that ladder.
    let eval_done_label = if ctx.module.required_runtime_features.eval_bridge {
        let native_label = ctx.next_label("mixed_method_native");
        let eval_done = ctx.next_label("mixed_method_eval_done");
        builtins::lower_eval_context_free_method_call(
            ctx, inst, object, method_name, &native_label, &eval_done,
        )?;
        ctx.emitter.label(&native_label);
        Some(eval_done)
    } else { None };
    // A method declared only by eval has no native candidate. Its owning context
    // must still get the first chance to resolve the call from a context-free frame.
    // Without eval, an empty native ladder is not "on null": the receiver may be a
    // real object (`__call`, or an undefined method) or a non-object mixed value.
    if candidates.is_empty() && builtins::has_eval_context(ctx) {
        builtins::lower_eval_method_call(ctx, inst, object, method_name)?;
        if let Some(label) = eval_done_label { ctx.emitter.label(&label); }
        return Ok(());
    }
    let receiver_reg = abi::nested_call_reg(ctx.emitter);
    let non_object_label = ctx.next_label("mixed_method_non_object");
    let no_match_label = ctx.next_label("mixed_method_no_match");
    let done_label = ctx.next_label("mixed_method_done");
    let match_labels = candidates
        .iter()
        .map(|candidate| {
            ctx.next_label(&format!(
                "mixed_method_{}",
                label_fragment(&candidate.class_name)
            ))
        })
        .collect::<Vec<_>>();

    if matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Object(_)) {
        ctx.load_value_to_reg(object, receiver_reg)?;
    } else {
        ctx.load_value_to_result(object)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        emit_mixed_method_object_payload_or_fatal(ctx, receiver_reg, &non_object_label);
    }
    emit_mixed_method_class_dispatch(
        ctx,
        receiver_reg,
        &candidates,
        &match_labels,
        &no_match_label,
    );

    for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
        ctx.emitter.label(label);
        lower_mixed_method_candidate_call(ctx, inst, receiver_reg, candidate, method_name)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&no_match_label);
    if builtins::has_eval_context(ctx) {
        builtins::lower_eval_method_call(ctx, inst, object, method_name)?;
        abi::emit_jump(ctx.emitter, &done_label);
    } else {
        super::method_dispatch_errors::emit_undefined_or_arity_error(
            ctx, inst, receiver_reg, method_name,
        )?;
    }

    ctx.emitter.label(&non_object_label);
    super::method_dispatch_errors::emit_mixed_non_object_method_fatal(ctx, method_name);

    ctx.emitter.label(&done_label);
    if let Some(label) = eval_done_label { ctx.emitter.label(&label); }
    Ok(())
}

/// Emits one concrete class branch for a `Mixed` receiver method call.
pub(super) fn lower_mixed_method_candidate_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    receiver_reg: &str,
    candidate: &MixedMethodCandidate,
    method_name: &str,
) -> Result<()> {
    // Built-in Throwables implement the standard Throwable surface through compact intrinsics,
    // not through class vtable slots — those slots stay empty for builtins. Dispatching this
    // candidate dynamically would load a null slot and branch to it, so route it to the same
    // intrinsic the direct-receiver path uses. The receiver payload is already unboxed in
    // `receiver_reg`, which is exactly what `_from_reg` expects.
    if is_throwable_standard_method_call(ctx, &candidate.class_name, method_name) {
        return lower_throwable_standard_method_from_reg(ctx, inst, receiver_reg, method_name);
    }
    // Intrinsic-only builtins (the DateTime family) keep empty native vtable slots.
    // A mixed-receiver call must raise PHP's undefined-method Error instead of
    // branching through a zero slot when the receiver came from unserialize()/eval.
    if let Some(slot) = candidate.target.dynamic_slot {
        guard_dynamic_method_slot(
            ctx,
            receiver_reg,
            slot,
            candidate.target.source_abi,
            &candidate.class_name,
            method_name,
        );
    }
    // Fiber's state predicates are runtime intrinsics with placeholder bodies. Only the
    // matched Fiber branch calls the runtime predicate: other classes declaring a method of
    // the same name (`isRunning()` on a user interface) keep their own branch.
    if let Some(state) = fiber_state_predicate(&candidate.class_name, method_name) {
        emit_fiber_state_predicate_from_reg(ctx, receiver_reg, state);
        return store_method_call_result(ctx, inst, &candidate.target);
    }
    abi::emit_push_reg(ctx.emitter, receiver_reg);
    super::method_resolution::emit_method_literal_parameter_guards(
        ctx, &candidate.target, &inst.operands[1..],
    )?;
    abi::emit_pop_reg(ctx.emitter, receiver_reg);
    let receiver_ty = PhpType::Object(candidate.class_name.clone());
    let mut param_types = Vec::with_capacity(candidate.target.params.len() + 1);
    param_types.push(receiver_ty.clone());
    param_types.extend(
        candidate
            .target
            .params
            .iter()
            .map(|param| param.codegen_repr()),
    );
    let mut ref_params = Vec::with_capacity(candidate.target.ref_params.len() + 1);
    ref_params.push(false);
    ref_params.extend(candidate.target.ref_params.iter().copied());
    let call_args = materialize_method_call_args_with_receiver_reg_and_refs(
        ctx,
        receiver_reg,
        &receiver_ty,
        &inst.operands,
        &param_types,
        &ref_params,
        crate::codegen::lower_inst::RefArgCellLifetime::CallOnly,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    emit_resolved_method_call(ctx, &candidate.target)?;
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    store_method_call_result(ctx, inst, &candidate.target)?;
    // Candidate dispatch creates the same caller-owned coercion cells as concrete dispatch.
    emit_call_arg_temp_cleanups(ctx, &call_args, None)?;
    emit_ref_arg_writebacks_guarding_result(ctx, &call_args, inst.result, candidate.target.by_ref_return)
}

/// Throws PHP's undefined-method Error when the selected vtable slot is null.
///
/// `DateTime`, `DateTimeImmutable` and their siblings expose synthetic methods that the
/// backend lowers as intrinsics for statically known receivers; their native vtable slots
/// stay empty. A mixed receiver reaching one of those slots must fail like an undefined
/// method instead of branching to address zero.
fn guard_dynamic_method_slot(
    ctx: &mut FunctionContext<'_>,
    receiver_reg: &str,
    slot: usize,
    source_abi: bool,
    class_name: &str,
    method_name: &str,
) {
    let arm = ctx.emitter.target.arch == Arch::AArch64;
    let class_id_reg = abi::temp_int_reg(ctx.emitter.target);
    let table_reg = abi::symbol_scratch_reg(ctx.emitter);
    let present = ctx.next_label("mixed_method_slot_present");
    let table = if source_abi {
        "_class_source_vtable_ptrs"
    } else {
        "_class_vtable_ptrs"
    };
    abi::emit_load_from_address(ctx.emitter, class_id_reg, receiver_reg, 0);
    abi::emit_symbol_address(ctx.emitter, table_reg, table);
    if arm {
        ctx.emitter.instruction(&format!(                                       // load the receiving class's source vtable
            "ldr {table_reg}, [{table_reg}, {class_id_reg}, lsl #3]"
        ));
    } else {
        ctx.emitter.instruction(&format!(                                       // load the receiving class's source vtable
            "mov {table_reg}, QWORD PTR [{table_reg} + {class_id_reg} * 8]"
        ));
    }
    abi::emit_load_from_address(ctx.emitter, table_reg, table_reg, slot * 8);
    if arm {
        ctx.emitter.instruction(&format!("cbnz {table_reg}, {present}"));       // a populated slot keeps the normal dispatch
    } else {
        ctx.emitter.instruction(&format!("test {table_reg}, {table_reg}"));     // a populated slot keeps the normal dispatch
        ctx.emitter.instruction(&format!("jnz {present}"));                     // a populated slot keeps the normal dispatch
    }
    super::exceptions::emit_error(
        ctx,
        &format!("Call to undefined method {class_name}::{method_name}()"),
    );
    ctx.emitter.label(&present);
}

/// Returns true when `class_name` is `ancestor` or reaches it through `parent`.
pub(super) fn class_is_same_or_subclass(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    ancestor: &str,
) -> bool {
    let ancestor = ancestor.trim_start_matches('\\');
    let mut current = class_name.trim_start_matches('\\');
    let mut visited = std::collections::HashSet::new();
    while visited.insert(current) {
        if current == ancestor {
            return true;
        }
        match ctx
            .module
            .class_infos
            .get(current)
            .and_then(|info| info.parent.as_deref())
        {
            Some(parent) => current = parent.trim_start_matches('\\'),
            None => return false,
        }
    }
    false
}

/// Returns whether a class's emitted `__toString` can reach the optional elephc-phar bridge.
fn phar_archive_helper_class(ctx: &FunctionContext<'_>, class_name: &str) -> bool {
    let key = class_name.trim_start_matches('\\').to_ascii_lowercase();
    matches!(key.as_str(), "phar" | "phardata" | "pharfileinfo")
        || class_is_same_or_subclass(ctx, class_name, "Phar")
}

/// Collects concrete class-method candidates for a boxed `Mixed` receiver.
pub(super) fn mixed_method_candidates(
    ctx: &FunctionContext<'_>,
    method_name: &str,
    operand_count: usize,
) -> Result<Vec<MixedMethodCandidate>> {
    method_candidates(ctx, method_name, operand_count, None)
}

/// Collects class-method candidates, optionally limited to one inheritance tree.
fn method_candidates(
    ctx: &FunctionContext<'_>,
    method_name: &str,
    operand_count: usize,
    ancestor: Option<&str>,
) -> Result<Vec<MixedMethodCandidate>> {
    let method_key = php_symbol_key(method_name);
    let class_names = ctx.module.class_infos.keys().cloned().collect::<Vec<_>>();
    let mut candidates = Vec::new();
    for class_name in class_names {
        // `Phar::__toString` reaches the optional elephc-phar bridge. A program that never
        // uses Phar does not link that bridge, so including the builtin class in a shared
        // `Mixed` string ladder would leave an undefined symbol at link time.
        if !ctx.module.required_runtime_features.phar_archive
            && phar_archive_helper_class(ctx, &class_name)
        {
            continue;
        }
        if let Some(ancestor) = ancestor {
            if !class_is_same_or_subclass(ctx, &class_name, ancestor) {
                continue;
            }
        }
        let (class_id, params_len, source_count) = {
            let Some(class_info) = ctx.module.class_infos.get(&class_name) else {
                continue;
            };
            let Some(signature) = class_info.methods.get(&method_key) else {
                continue;
            };
            let source_count =
                crate::codegen_support::source_method_adapters::source_visible_signature(signature)
                    .ok()
                    .map(|source| source.params.len() + 1);
            (class_info.class_id, signature.params.len(), source_count)
        };
        if params_len + 1 != operand_count && source_count != Some(operand_count) {
            continue;
        }
        let target = resolve_method_call_target(ctx, &class_name, method_name, operand_count)?;
        candidates.push(MixedMethodCandidate {
            class_id,
            class_name,
            target,
        });
    }
    candidates.sort_by_key(|candidate| candidate.class_id);
    Ok(candidates)
}

/// Routes instances of the calling class to its own private method, as PHP does.
///
/// A private method is not inherited, so a subclass has no candidate of its own (or has an
/// unrelated method of the same name). From the declaring class's scope, such as a closure
/// bound to `$this`, PHP still calls the scope's private method on any instance of it.
fn select_scope_private_method(
    ctx: &FunctionContext<'_>,
    candidates: &mut Vec<MixedMethodCandidate>,
    method_name: &str,
    operand_count: usize,
) {
    let Some(scope) = ctx.defined_class_scope() else { return };
    let key = php_symbol_key(method_name);
    let Some(info) = ctx.module.class_infos.get(scope) else { return };
    let declared_here = info.method_impl_classes.get(&key).is_some_and(|class| class == scope)
        && info.method_declaring_classes.get(&key).is_none_or(|class| class == scope);
    if !declared_here || info.method_visibilities.get(&key) != Some(&crate::parser::ast::Visibility::Private) {
        return;
    }
    if resolve_method_call_target(ctx, scope, method_name, operand_count).is_err() {
        return;
    }
    let scope = scope.to_string();
    let subclasses = ctx.module.class_infos.iter()
        .filter(|(class, _)| class_is_same_or_subclass(ctx, class, &scope))
        .map(|(_, info)| info.class_id)
        .collect::<std::collections::HashSet<_>>();
    candidates.retain(|candidate| !subclasses.contains(&candidate.class_id));
    for class_id in subclasses {
        let Ok(target) = resolve_method_call_target(ctx, &scope, method_name, operand_count) else {
            return;
        };
        candidates.push(MixedMethodCandidate { class_id, class_name: scope.clone(), target });
    }
    candidates.sort_by_key(|candidate| candidate.class_id);
}

/// Preserves the unboxed object payload or routes non-object `Mixed` receivers to fatal.
pub(super) fn emit_mixed_method_object_payload_or_fatal(
    ctx: &mut FunctionContext<'_>,
    receiver_reg: &str,
    no_match_label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #6");                              // require an object payload before method dispatch
            ctx.emitter.instruction(&format!("b.ne {}", no_match_label));       // non-object Mixed receivers cannot call instance methods
            ctx.emitter
                .instruction(&format!("mov {}, x1", receiver_reg)); // preserve the unboxed object payload across argument lowering
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 6");                              // require an object payload before method dispatch
            ctx.emitter.instruction(&format!("jne {}", no_match_label));        // non-object Mixed receivers cannot call instance methods
            ctx.emitter
                .instruction(&format!("mov {}, rdi", receiver_reg)); // preserve the unboxed object payload across argument lowering
        }
    }
}

/// Emits class-id branches for every method candidate discovered for a `Mixed` receiver.
pub(super) fn emit_mixed_method_class_dispatch(
    ctx: &mut FunctionContext<'_>,
    receiver_reg: &str,
    candidates: &[MixedMethodCandidate],
    match_labels: &[String],
    no_match_label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("ldr x9, [{}]", receiver_reg)); // load the receiver class id for Mixed method dispatch
            for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
                abi::emit_load_int_immediate(ctx.emitter, "x10", candidate.class_id as i64);
                ctx.emitter.instruction("cmp x9, x10");                         // compare the receiver class id against this method candidate
                ctx.emitter.instruction(&format!("b.eq {}", label));            // call this candidate when the runtime class id matches
            }
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov r11, QWORD PTR [{}]", receiver_reg)); // load the receiver class id for Mixed method dispatch
            for (candidate, label) in candidates.iter().zip(match_labels.iter()) {
                abi::emit_load_int_immediate(ctx.emitter, "r10", candidate.class_id as i64);
                ctx.emitter.instruction("cmp r11, r10");                        // compare the receiver class id against this method candidate
                ctx.emitter.instruction(&format!("je {}", label));              // call this candidate when the runtime class id matches
            }
        }
    }
    abi::emit_jump(ctx.emitter, no_match_label);
}

/// Re-exports the shared label fragmenter so instruction lowering keeps one implementation.
///
/// `crate::names::label_fragment` is documented as deliberately NON-injective — every
/// non-alphanumeric byte collapses to `_`, so `a_b` and `aéb` collide. A second copy here
/// invited use where uniqueness matters; there is now one definition carrying that warning.
pub(super) use crate::names::label_fragment;
