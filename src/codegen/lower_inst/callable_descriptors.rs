//! Purpose:
//! Builds first-class callable descriptors for functions, methods, and captured receivers.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;
use crate::parser::ast::Visibility;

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
        let invoker_label = descriptor.sig.as_ref().map(|sig| {
            if descriptor.kind == callable_descriptor::CALLABLE_DESC_KIND_BUILTIN {
                emit_runtime_builtin_callable_invoker(ctx, sig, owns_string_return)
            } else {
                emit_runtime_callable_invoker_in_class(
                    ctx, sig, &[], owns_string_return,
                    descriptor.kind != callable_descriptor::CALLABLE_DESC_KIND_EXTERN,
                    default_scope.as_deref(),
                )
            }
        });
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
    literal_builtin_name_cases(ctx, names, candidate_names, strict_php)
}

/// Builds runtime string dispatch cases for the builtins of a FINITE candidate-name set.
///
/// When reachability proves every name a runtime callable can hold (`$f = $c ? 'a' : 'b'`),
/// each builtin among them is linked exactly as `name(...)` links it, whether or not it has a
/// generic runtime wrapper contract (issue #1493). An open name set never reaches here, so a
/// program does not carry a wrapper for every builtin. The callback hosts are left out: their
/// runtime-selected form is lowered back to the host itself (`call_user_func` through a name).
pub(super) fn candidate_builtin_name_cases(
    ctx: &mut FunctionContext<'_>,
    candidate_names: &[String],
    strict_php: bool,
) -> Result<Vec<crate::codegen_support::callable_dispatch::RuntimeCallableCase>> {
    let names = candidate_names
        .iter()
        .filter(|name| {
            !matches!(
                crate::builtins::call_user_func_equivalent(name.as_str()),
                "call_user_func" | "call_user_func_array"
            ) && crate::builtins::registry::lookup(name).is_some_and(|definition| {
                    !matches!(
                        definition.spec.semantics.callable,
                        crate::builtins::semantics::BuiltinCallablePolicy::DirectOnly(_)
                    )
                })
        })
        .cloned()
        .collect();
    literal_builtin_name_cases(ctx, names, Some(candidate_names), strict_php)
}

/// Builds first-class-style builtin descriptor cases for literal builtin names.
///
/// A name the program defines itself, a name outside `candidate_names`, and a builtin whose
/// prelude helpers are absent are skipped.
fn literal_builtin_name_cases(
    ctx: &mut FunctionContext<'_>,
    names: Vec<String>,
    candidate_names: Option<&[String]>,
    strict_php: bool,
) -> Result<Vec<crate::codegen_support::callable_dispatch::RuntimeCallableCase>> {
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
            emit_runtime_builtin_callable_invoker(ctx, sig, descriptor.owns_string_return)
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
    emit_receiver_bound_method_descriptor(
        ctx,
        receiver,
        &normalized_class,
        method_name,
        &method_key,
        &impl_class,
        &sig,
        &format!("instance first-class callable '{}'", target),
    )?;
    // `$o->m(...)` is a Closure in PHP and consumes an object handle. The acquire
    // sits here rather than inside the shared descriptor helper because that helper
    // also builds the internal adapter for calling an `__invoke`-able object, and
    // `$obj()` creates no Closure in PHP.
    crate::codegen_support::runtime::emit_acquire_object_handle(ctx.emitter);
    Ok(true)
}

/// One implementation an object of a narrower class runs instead of its static class's own.
pub(super) struct InstanceMethodOverride {
    /// Class whose method body runs.
    pub(super) impl_class: String,
    /// Runtime classes that select this body.
    class_ids: Vec<u64>,
}

/// Lists the implementations a receiver typed `class_name` can select besides that class's own.
///
/// The list is empty for a private method, which PHP binds to the declaring class whatever the
/// receiver is, and for a method no emitted subclass overrides. Object-argument variance lets a
/// generic receiver hold a sibling instantiation, so those siblings count as subclasses too.
pub(super) fn instance_method_overrides(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_key: &str,
) -> Vec<InstanceMethodOverride> {
    let class_name = class_name.trim_start_matches('\\');
    let Some(static_info) = ctx.module.class_infos.get(class_name) else {
        return Vec::new();
    };
    if static_info.method_visibilities.get(method_key) == Some(&Visibility::Private) {
        return Vec::new();
    }
    let own_impl = static_info.method_impl_classes.get(method_key).map_or(class_name, String::as_str);
    let generic_base = (!crate::generics::dispatch::has_fixed_instantiation(class_name))
        .then(|| class_name.split('<').next())
        .flatten();
    let mut selected = std::collections::BTreeMap::<&str, Vec<u64>>::new();
    for (candidate, info) in &ctx.module.class_infos {
        if info.is_abstract {
            continue;
        }
        let Some(impl_class) = info.method_impl_classes.get(method_key) else {
            continue;
        };
        let compatible = super::method_dispatch::class_is_same_or_subclass(ctx, candidate, class_name)
            || generic_base.is_some_and(|base| descends_from_instantiation(ctx, candidate, base));
        if compatible && impl_class != own_impl && class_method_body_exists(ctx, impl_class, method_key) {
            selected.entry(impl_class.as_str()).or_default().push(info.class_id);
        }
    }
    selected
        .into_iter()
        .map(|(impl_class, mut class_ids)| {
            class_ids.sort_unstable();
            InstanceMethodOverride { impl_class: impl_class.to_string(), class_ids }
        })
        .collect()
}

/// Returns whether `class_name` is, or extends, an instantiation of the generic class `base`.
fn descends_from_instantiation(ctx: &FunctionContext<'_>, class_name: &str, base: &str) -> bool {
    let mut current = Some(class_name);
    let mut visited = std::collections::HashSet::new();
    while let Some(name) = current.filter(|name| visited.insert(*name)) {
        if name.split_once('<').is_some_and(|(prefix, _)| prefix == base) {
            return true;
        }
        current = ctx.module.class_infos.get(name).and_then(|info| info.parent.as_deref());
    }
    false
}

/// Leaves a runtime descriptor bound to `receiver` in the integer result register.
///
/// PHP resolves the method from the receiver's runtime class when the callable is created, so
/// each override contributes its own descriptor: its signature, defaults and return ownership
/// belong to the body that runs. `impl_class` and `sig` describe the static class's method,
/// which every other receiver binds; without a body (an abstract declaration) no other
/// receiver can exist.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_receiver_bound_method_descriptor(
    ctx: &mut FunctionContext<'_>,
    receiver: ValueId,
    class_name: &str,
    method_name: &str,
    method_key: &str,
    impl_class: &str,
    sig: &FunctionSig,
    owner: &str,
) -> Result<()> {
    let overrides = instance_method_overrides(ctx, class_name, method_key);
    // Only resume has the ordinary descriptor ABI among the bodyless Fiber instance methods.
    // Start needs its dedicated argument array; state predicates need a hidden state operand.
    let has_own_entry = class_method_body_exists(ctx, impl_class, method_key)
        || IntrinsicCall::instance_method(impl_class, method_key)
            .is_some_and(|intrinsic| intrinsic.kind() == IntrinsicCallKind::FiberResume);
    if !has_own_entry && overrides.is_empty() {
        return Err(CodegenIrError::unsupported(format!("{} without emitted method body", owner)));
    }
    let own_template = if has_own_entry {
        Some(super::callables::runtime_instance_method_descriptor_template(
            ctx, class_name, method_name, method_key, impl_class, sig,
        )?)
    } else {
        None
    };
    let receiver_ty = PhpType::Object(class_name.to_string());
    if let (Some(template), true) = (&own_template, overrides.is_empty()) {
        return emit_runtime_descriptor_with_receiver_capture(
            ctx, &template.descriptor_label, receiver, &receiver_ty,
        );
    }

    let mut arms = Vec::with_capacity(overrides.len());
    for selected in &overrides {
        let selected_sig = ctx
            .module
            .class_infos
            .get(&selected.impl_class)
            .and_then(|info| info.methods.get(method_key))
            .cloned()
            .ok_or_else(|| {
                CodegenIrError::unsupported(format!(
                    "{} with unknown override '{}::{}'",
                    owner, selected.impl_class, method_name
                ))
            })?;
        let template = super::callables::runtime_instance_method_descriptor_template(
            ctx, &selected.impl_class, method_name, method_key, &selected.impl_class, &selected_sig,
        )?;
        arms.push((template.descriptor_label, ctx.next_label("callable_override")));
    }

    // -- select the descriptor template from the receiver's runtime class --
    let result_reg = abi::int_result_reg(ctx.emitter);
    let class_id_reg = abi::symbol_scratch_reg(ctx.emitter);
    let compare_reg = abi::secondary_scratch_reg(ctx.emitter);
    let own_label = ctx.next_label("callable_override_none");
    let selected_label = ctx.next_label("callable_override_selected");
    ctx.load_value_to_result(receiver)?;
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter, result_reg, compare_reg, &own_label,
    );
    abi::emit_load_from_address(ctx.emitter, class_id_reg, result_reg, 0);
    for (selected, (_, label)) in overrides.iter().zip(&arms) {
        for class_id in &selected.class_ids {
            abi::emit_load_int_immediate(ctx.emitter, compare_reg, *class_id as i64);
            ctx.emitter.instruction(&format!("cmp {}, {}", class_id_reg, compare_reg)); // does the receiver's runtime class select this override?
            abi::emit_branch_if_equal_wide(ctx.emitter, label);
        }
    }
    ctx.emitter.label(&own_label);
    if let Some(template) = &own_template {
        abi::emit_symbol_address(ctx.emitter, result_reg, &template.descriptor_label);
        abi::emit_jump(ctx.emitter, &selected_label);
    } else {
        super::callables::emit_runtime_callable_array_no_match_abort(ctx);
    }
    for (descriptor_label, label) in &arms {
        ctx.emitter.label(label);
        abi::emit_symbol_address(ctx.emitter, result_reg, descriptor_label);
        abi::emit_jump(ctx.emitter, &selected_label);
    }
    ctx.emitter.label(&selected_label);
    emit_runtime_descriptor_with_receiver_capture_from_result(ctx, receiver, &receiver_ty)
}
