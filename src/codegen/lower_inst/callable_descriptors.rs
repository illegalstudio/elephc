//! Purpose:
//! Builds first-class callable descriptors for functions, methods, and captured receivers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;

/// Materializes a first-class callable value as a static descriptor pointer when possible.
pub(super) fn lower_first_class_callable_new(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let target = callable_target_data(ctx, inst)?.to_string();
    let strict_php = instruction_strict_php_profile(inst);
    if emit_static_late_bound_first_class_callable(ctx, &target)? {
        return store_callable_descriptor(ctx, inst);
    }
    if emit_forwarded_static_callable(ctx, inst, &target)? {
        return store_callable_descriptor(ctx, inst);
    }
    if emit_instance_method_first_class_callable(ctx, inst, &target)? {
        return store_callable_descriptor(ctx, inst);
    }
    if let Some(descriptor) = first_class_callable_descriptor(ctx, &target, strict_php)? {
        let owns_string_return = descriptor.owns_string_return;
        let default_scope = if descriptor.kind == callable_descriptor::CALLABLE_DESC_KIND_STATIC_METHOD {
            descriptor.invocation.receiver_name.as_ref().and_then(|receiver| {
                let info = ctx.module.class_infos.get(receiver)?;
                let method = descriptor.invocation.method_name.as_ref()?;
                Some(info.static_method_impl_classes.get(method).unwrap_or(receiver).clone())
            })
        } else { None };
        let invoker_label = descriptor
            .sig
            .as_ref()
            .map(|sig| emit_runtime_callable_invoker_in_class(
                ctx, sig, &[], owns_string_return,
                descriptor.kind != callable_descriptor::CALLABLE_DESC_KIND_BUILTIN
                    && descriptor.kind != callable_descriptor::CALLABLE_DESC_KIND_EXTERN,
                default_scope.as_deref(),
            ));
        let descriptor_label = match descriptor.entry_label.as_deref() {
            Some(entry_label) => {
                callable_descriptor::static_descriptor_with_optional_invoker_meta(
                    ctx.data,
                    entry_label,
                    Some(&target),
                    descriptor.kind,
                    descriptor.sig.as_ref(),
                    &[],
                    &[],
                    descriptor.invocation,
                    invoker_label.as_deref(),
                )
            }
            None => callable_descriptor::static_only_descriptor(
                ctx.data,
                &target,
                descriptor.kind,
                descriptor.invocation,
            ),
        };
        // `f(...)` produces a Closure in PHP and therefore consumes an object
        // handle, exactly like `function () {}` does. Give it the same runtime
        // descriptor storage so the handle can be bound at creation and returned
        // when the descriptor is released — see `lower_closure_new`.
        emit_runtime_closure_descriptor_with_captures(ctx, &descriptor_label, &[], &[])?;
    } else {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    }
    store_callable_descriptor(ctx, inst)
}

/// Returns whether the prelude helpers a builtin's wrapper calls exist in the lowered module,
/// as the ordinary runtime callable table requires (`array_rand`, XML and GMP wrappers forward
/// to prelude functions). A literal name injects and roots them; a recorded name whose helpers
/// are still absent is skipped instead of failing codegen, and invoking it then reports the
/// runtime-only builtin error.
fn declared_callable_wrapper_helpers_present(ctx: &FunctionContext<'_>, key: &str) -> bool {
    crate::builtins::registry::callable_wrapper_prelude_helpers(key).iter().all(|helper| {
        ctx.module.functions.iter().any(|function| php_symbol_key(&function.name) == php_symbol_key(helper))
    })
}

/// Builds runtime string dispatch cases for the function names a declared `callable` kept as
/// a string literal (`module.declared_callable_names`).
///
/// Runtime string dispatch only pre-emits wrappers for builtins with a runtime-selected
/// wrapper contract. A literal name was resolved by the checker like a first-class callable,
/// so its static descriptor is built the same way `name(...)` builds it and the string still
/// invokes after it reached the callee as a plain PHP string. User functions are already
/// covered by the ordinary user-function cases.
pub(super) fn declared_callable_name_cases(
    ctx: &mut FunctionContext<'_>,
    candidate_names: Option<&[String]>,
    strict_php: bool,
) -> Result<Vec<crate::codegen_support::callable_dispatch::RuntimeCallableCase>> {
    let names: Vec<String> = ctx.module.declared_callable_names.iter().cloned().collect();
    let mut cases = Vec::new();
    for name in names {
        let key = php_symbol_key(name.trim_start_matches('\\'));
        if candidate_names.is_some_and(|candidates| !candidates.iter().any(|candidate| *candidate == key))
            || ctx.module.functions.iter().any(|function| php_symbol_key(&function.name) == key)
            || crate::builtins::registry::lookup(&key).is_none()
            || !declared_callable_wrapper_helpers_present(ctx, &key)
        {
            continue;
        }
        let Some(descriptor) = first_class_callable_descriptor(ctx, &key, strict_php)? else {
            continue;
        };
        let Some(entry_label) = descriptor.entry_label.clone() else {
            continue;
        };
        let invoker_label = descriptor.sig.as_ref().map(|sig| {
            emit_runtime_callable_invoker_in_class(
                ctx, sig, &[], descriptor.owns_string_return, false, None,
            )
        });
        let descriptor_label = callable_descriptor::static_descriptor_with_optional_invoker_meta(
            ctx.data,
            &entry_label,
            Some(&key),
            descriptor.kind,
            descriptor.sig.as_ref(),
            &[],
            &[],
            descriptor.invocation,
            invoker_label.as_deref(),
        );
        cases.push(crate::codegen_support::callable_dispatch::RuntimeCallableCase {
            label: entry_label,
            descriptor_label,
            php_name: Some(key),
        });
    }
    Ok(cases)
}

/// Keeps descriptor storage and captures while removing object identity for implicit callables.
fn store_callable_descriptor(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let origin = match inst.op {
        Op::CallableValueNew => Some(callable_descriptor::CALLABLE_DESC_ORIGIN_STRING),
        Op::CallableArrayNew => Some(callable_descriptor::CALLABLE_DESC_ORIGIN_ARRAY),
        _ => None,
    };
    if let Some(origin) = origin {
        // The shared constructor leaves its descriptor in the result register. Releasing only
        // its handle preserves the descriptor's owner, captures, and fresh physical identity.
        abi::emit_call_label(ctx.emitter, "__rt_object_handle_release");
        // The runtime copy is private to this value, so it can record the PHP string or array
        // the callable came from, which gettype(), get_class() and `::class` report.
        callable_descriptor::emit_mark_runtime_descriptor_origin(
            ctx.emitter, abi::int_result_reg(ctx.emitter), origin,
        );
    }
    store_if_result(ctx, inst)
}

/// Emits a runtime descriptor for `static::method(...)` first-class callables.
pub(super) fn emit_static_late_bound_first_class_callable(
    ctx: &mut FunctionContext<'_>,
    target: &str,
) -> Result<bool> {
    let Some((receiver_label, method_name)) = target.rsplit_once("::") else {
        return Ok(false);
    };
    if receiver_label.trim_start_matches('\\') != "static" {
        return Ok(false);
    }

    let receiver = resolve_static_method_receiver(ctx, receiver_label)?;
    let called_class_id = resolve_static_called_class_arg(ctx, receiver_label, &receiver)?;
    emit_called_class_static_method_descriptor(
        ctx, target, "static", &receiver, method_name, &called_class_id, true,
    )?;
    Ok(true)
}

/// Emits the descriptor `forward_static_call*()` invokes for a static method callback
/// (`@forward@Class::method`, see `ir_lower::expr::forward_static_calls`).
///
/// The callback's class resolves the method exactly as `call_user_func()` would, so the
/// descriptor binds that implementation without a called-class vtable lookup; its only
/// operand is the called class the method sees as `static`.
fn emit_forwarded_static_callable(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: &str,
) -> Result<bool> {
    let Some(forwarded) = target.strip_prefix("@forward@") else {
        return Ok(false);
    };
    let (receiver, method_name) = forwarded.rsplit_once("::").ok_or_else(|| {
        CodegenIrError::invalid_module(format!("forwarded static callable '{}' has no method", target))
    })?;
    let called_class = inst.operands.first().copied().ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "forwarded static callable '{}' has no called-class operand",
            target
        ))
    })?;
    emit_called_class_static_method_descriptor(
        ctx, forwarded, receiver, receiver, method_name, &CalledClassIdArg::Value(called_class), false,
    )?;
    Ok(true)
}

/// Emits a runtime static-method descriptor whose capture is the called class `static` means.
///
/// `late_bound` selects the method by called class through the static vtable (`static::m(...)`);
/// otherwise `receiver`'s own implementation runs with the captured called class.
fn emit_called_class_static_method_descriptor(
    ctx: &mut FunctionContext<'_>,
    target: &str,
    receiver_label: &str,
    receiver: &str,
    method_name: &str,
    called_class_id: &CalledClassIdArg,
    late_bound: bool,
) -> Result<()> {
    let receiver_info = ctx
        .module
        .class_infos
        .get(receiver)
        .ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "late-bound first-class callable '{}' on unknown class '{}'",
                target, receiver
            ))
        })?;
    let method_key = php_symbol_key(method_name);
    let impl_class = receiver_info
        .static_method_impl_classes
        .get(&method_key)
        .cloned()
        .unwrap_or_else(|| receiver.to_string());
    let dynamic_slot = if late_bound {
        receiver_info.static_vtable_slots.get(&method_key).copied()
    } else {
        None
    };
    let sig = ctx
        .module
        .class_infos
        .get(impl_class.as_str())
        .and_then(|class_info| class_info.static_methods.get(&method_key))
        .ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "late-bound first-class callable '{}' with unknown implementation",
                target
            ))
        })?
        .clone();
    let wrapper_sig = crate::codegen::callable_dispatch::static_method_runtime_wrapper_sig(&sig);
    let captures = vec![("called_class_id".to_string(), PhpType::Int, false)];
    let entry_label = emit_static_late_bound_descriptor_entry_wrapper(
        ctx,
        impl_class.as_str(),
        &method_key,
        &wrapper_sig,
        dynamic_slot,
    )?;
    // The late-bound entry wrapper normalizes each selected implementation's
    // string ownership before returning, including borrowed-result overrides.
    let owns_string_return = wrapper_sig.return_type.codegen_repr() == PhpType::Str
        && !wrapper_sig.by_ref_return;
    let invoker_label = emit_runtime_callable_invoker_in_class(
        ctx, &wrapper_sig, &captures, owns_string_return, true, Some(&impl_class),
    );
    let descriptor_label = callable_descriptor::static_descriptor_with_optional_invoker_meta(
        ctx.data,
        &entry_label,
        Some(target),
        callable_descriptor::CALLABLE_DESC_KIND_STATIC_METHOD,
        Some(&wrapper_sig),
        &captures,
        &[],
        callable_descriptor::CallableDescriptorInvocation::method(
            callable_descriptor::CallableDescriptorShape::StaticMethod,
            Some(receiver_label.to_string()),
            method_key.clone(),
        ),
        Some(&invoker_label),
    );
    emit_runtime_descriptor_with_called_class_capture(ctx, &descriptor_label, called_class_id)?;
    crate::codegen_support::runtime::emit_acquire_object_handle(ctx.emitter); // the descriptor consumes an object handle; implicit callables release it in store_callable_descriptor()
    Ok(())
}

/// Emits a runtime descriptor for receiver-bound `object::method` first-class callables.
///
/// The receiver's runtime class selects the method, so each override gets its own descriptor.
pub(super) fn emit_instance_method_first_class_callable(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: &str,
) -> Result<bool> {
    let Some((receiver_label, method_name)) = target.rsplit_once("::") else {
        return Ok(false);
    };
    if receiver_label.trim_start_matches('\\') != "object" {
        return Ok(false);
    }
    let receiver = inst.operands.first().copied().ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "instance first-class callable '{}' has no receiver operand",
            target
        ))
    })?;
    let receiver_ty = ctx.value_php_type(receiver)?;
    let PhpType::Object(class_name) = receiver_ty.codegen_repr() else {
        return Err(CodegenIrError::unsupported(format!(
            "instance first-class callable '{}' with receiver PHP type {:?}",
            target, receiver_ty
        )));
    };
    let normalized_class = class_name.trim_start_matches('\\').to_string();
    let method_key = php_symbol_key(method_name);
    let class_info = ctx
        .module
        .class_infos
        .get(normalized_class.as_str())
        .ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "instance first-class callable '{}' with unknown receiver class '{}'",
                target, normalized_class
            ))
        })?;
    let sig = class_info
        .methods
        .get(&method_key)
        .ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "instance first-class callable '{}' with unknown method",
                target
            ))
        })?
        .clone();
    let impl_class = class_info
        .method_impl_classes
        .get(&method_key)
        .cloned()
        .unwrap_or_else(|| normalized_class.clone());
    // Only resume has the ordinary descriptor ABI among the bodyless Fiber instance methods.
    // Start needs its dedicated argument array; state predicates need a hidden state operand.
    let has_descriptor_wrapper = IntrinsicCall::instance_method(&impl_class, &method_key)
        .is_some_and(|intrinsic| intrinsic.kind() == IntrinsicCallKind::FiberResume);
    let has_base = class_method_body_exists(ctx, &impl_class, &method_key) || has_descriptor_wrapper;
    let overrides = method_overrides(ctx, &normalized_class, &method_key);
    if !has_base && overrides.is_empty() {
        return Err(CodegenIrError::unsupported(format!(
            "instance first-class callable '{}' without emitted method body",
            target
        )));
    }
    // Templates are emitted before the class dispatch: they contain their own wrapper code.
    let mut override_labels = Vec::with_capacity(overrides.len());
    let mut override_templates = Vec::with_capacity(overrides.len());
    for selected in &overrides {
        let template = emit_instance_method_descriptor_template(
            ctx, &selected.impl_class, &selected.impl_class, &method_key, method_name, &selected.sig,
        )?;
        override_templates.push((template, PhpType::Object(selected.impl_class.clone())));
        override_labels.push(ctx.next_label("callable_override"));
    }
    let base_template = if has_base {
        Some(emit_instance_method_descriptor_template(
            ctx, &normalized_class, &impl_class, &method_key, method_name, &sig,
        )?)
    } else {
        None
    };
    let done_label = ctx.next_label("callable_override_done");
    if !overrides.is_empty() {
        emit_branch_to_selected_override(ctx, receiver, &overrides, &override_labels)?;
    }
    if let Some(template) = base_template {
        let receiver_ty = PhpType::Object(normalized_class.clone());
        emit_runtime_descriptor_with_receiver_capture(ctx, &template, receiver, &receiver_ty)?;
        if !overrides.is_empty() {
            abi::emit_jump(ctx.emitter, &done_label);
        }
    } else {
        // Every instantiable compiled subclass branched away above.
        exceptions::emit_error(
            ctx, &format!("Cannot call abstract method {normalized_class}::{method_name}()"),
        );
    }
    for ((template, receiver_ty), label) in override_templates.iter().zip(&override_labels) {
        ctx.emitter.label(label);
        emit_runtime_descriptor_with_receiver_capture(ctx, template, receiver, receiver_ty)?;
        abi::emit_jump(ctx.emitter, &done_label);
    }
    if !overrides.is_empty() {
        ctx.emitter.label(&done_label);
    }
    // `$o->m(...)` is a Closure in PHP and consumes an object handle. The acquire
    // sits here rather than inside the shared descriptor helper because that helper
    // also builds the internal adapter for calling an `__invoke`-able object, and
    // `$obj()` creates no Closure in PHP.
    crate::codegen_support::runtime::emit_acquire_object_handle(ctx.emitter);
    Ok(true)
}

/// Emits the static descriptor template of one instance method for a captured receiver.
fn emit_instance_method_descriptor_template(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    impl_class: &str,
    method_key: &str,
    method_name: &str,
    sig: &FunctionSig,
) -> Result<String> {
    let receiver_ty = PhpType::Object(class_name.to_string());
    let captures = vec![("receiver".to_string(), receiver_ty, false)];
    let entry_label =
        emit_instance_method_descriptor_entry_wrapper(ctx, impl_class, method_key, sig)?;
    let owns_string_return = crate::codegen::runtime_callable_invoker::method_returns_owned_string(
        ctx.module, impl_class, method_key, false,
    );
    let invoker_label = emit_runtime_callable_invoker_in_class(
        ctx, sig, &captures, owns_string_return, true, Some(impl_class),
    );
    let declared_name = format!(
        "{}::{}",
        impl_class,
        super::callables::declared_method_name(ctx, impl_class, class_name, method_key, method_name),
    );
    Ok(callable_descriptor::static_descriptor_with_optional_invoker_meta(
        ctx.data,
        &entry_label,
        Some(&declared_name),
        callable_descriptor::CALLABLE_DESC_KIND_FIRST_CLASS,
        Some(sig),
        &captures,
        &[],
        callable_descriptor::CallableDescriptorInvocation::method(
            callable_descriptor::CallableDescriptorShape::InstanceMethod,
            Some(class_name.to_string()),
            method_name,
        ),
        Some(&invoker_label),
    ))
}
