//! Purpose:
//! Runtime class-name dispatch for reflection constructors whose target is not a literal.
//!
//! Called from:
//! - `lower_reflection_owner_new` when the first constructor operand is a runtime string.
//!
//! Key details:
//! - Compares the PHP class-name string against the closed-world class/interface/trait/enum
//!   set with `__rt_strcasecmp`, then materializes the existing compile-time metadata for the
//!   matched class. A miss throws php-src's `ReflectionException: Class "X" does not exist`.
//! - The runtime name lives on the temporary outgoing-argument stack for the whole dispatch.

use super::*;

/// Lowers `ReflectionClass($runtimeName)` / `ReflectionEnum($runtimeName)` by name.
///
/// Returns `Ok(false)` when the operand cannot be treated as a runtime class name, leaving the
/// existing literal path (or its diagnostic) to run.
pub(super) fn lower_dynamic_reflection_class_new(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    owner_class_name: &str,
    object_class_name: &str,
) -> Result<bool> {
    if !matches!(owner_class_name, "ReflectionClass" | "ReflectionEnum") {
        return Ok(false);
    }
    let Some(operand) = inst.operands.first().copied() else {
        return Ok(false);
    };
    let operand_type = ctx.value_php_type(operand)?.codegen_repr();
    if !matches!(
        operand_type,
        PhpType::Str | PhpType::Mixed | PhpType::Union(_)
    ) {
        return Ok(false);
    }
    if is_constant_name_operand(ctx, operand) {
        // Literal names stay on the exact metadata path, which also canonicalizes a leading `\`.
        return Ok(false);
    }
    let candidates = reflection_name_dispatch_candidates(ctx);
    if candidates.is_empty() {
        return Ok(false);
    }
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("reflection object_new missing result"))?;
    let fallback_label = ctx.next_label("reflection_name_fallback");
    let non_string_label = ctx.next_label("reflection_name_non_string");
    let done_label = ctx.next_label("reflection_name_done");
    let case_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_name_case"))
        .collect::<Vec<_>>();
    let continue_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_name_next"))
        .collect::<Vec<_>>();

    if !super::super::dynamic_mixed_candidates::emit_generic_dynamic_new_class_string(
        ctx,
        operand,
        &non_string_label,
    )? {
        return Ok(false);
    }
    let (name_ptr, name_len) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, name_ptr, name_len);

    for ((candidate, label), continue_label) in candidates
        .iter()
        .zip(case_labels.iter())
        .zip(continue_labels.iter())
    {
        emit_candidate_name_match(ctx, candidate, label, continue_label);
        ctx.emitter.label(continue_label);
    }
    emit_branch(ctx, &fallback_label);

    for (candidate, label) in candidates.iter().zip(case_labels.iter()) {
        ctx.emitter.label(label);
        if object_class_name == owner_class_name && owner_class_name == "ReflectionEnum" {
            // One shared builder per enum keeps the dispatch small; `ReflectionEnum`'s builder
            // returns a complete `ReflectionEnum`, matching php's enum factory.
            let builder = ctx.shared.request_reflection_class_builder(candidate);
            abi::emit_call_label(ctx.emitter, &builder);
            ctx.store_result_value(result)?;
        } else {
            // `new ReflectionClass(SomeEnum::class)` is a `ReflectionClass`, not the
            // `ReflectionEnum` the shared enum builder (and `getDeclaringClass()`) returns.
            let metadata = if owner_class_name == "ReflectionEnum" {
                reflection_enum_class_metadata_for_name(ctx, candidate)?
            } else {
                reflection_class_metadata_for_name(ctx, candidate)?
            };
            emit_reflection_owner_object(ctx, object_class_name, &metadata)?;
            ctx.store_result_value(result)?;
        }
        emit_branch(ctx, &done_label);
    }

    ctx.emitter.label(&fallback_label);
    emit_class_not_found_exception(ctx, 0, 8);
    ctx.emitter.label(&non_string_label);
    let location = ctx.current_source_location();
    crate::codegen::lower_inst::exceptions::emit_type_error_at(
        ctx,
        &format!("{}::__construct(): Argument #1 ($objectOrClass) must be of type object|string", object_class_name),
        location,
    );
    ctx.emitter.label(&done_label);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(true)
}

/// Compares the pushed runtime name with one candidate and branches on a case-insensitive match.
fn emit_candidate_name_match(
    ctx: &mut FunctionContext<'_>,
    candidate: &str,
    matched_label: &str,
    continue_label: &str,
) {
    emit_name_match_at(ctx, 0, 8, candidate, true, matched_label, continue_label);
}

/// Compares one pushed runtime string at `(ptr_offset, len_offset)` with a literal.
fn emit_name_match_at(
    ctx: &mut FunctionContext<'_>,
    ptr_offset: usize,
    len_offset: usize,
    candidate: &str,
    ignore_case: bool,
    matched_label: &str,
    continue_label: &str,
) {
    let (candidate_label, candidate_len) = ctx.data.add_string(candidate.as_bytes());
    let helper = if ignore_case { "__rt_strcasecmp" } else { "__rt_strcmp" };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", ptr_offset);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", len_offset);
            abi::emit_symbol_address(ctx.emitter, "x3", &candidate_label);
            abi::emit_load_int_immediate(ctx.emitter, "x4", candidate_len as i64);
            abi::emit_call_label(ctx.emitter, helper);
            let nearby = ctx.next_label("reflection_name_match");
            ctx.emitter.instruction("cmp x0, #0");                              // match the runtime name
            ctx.emitter.instruction(&format!("b.eq {}", nearby));               // select this candidate's metadata
            ctx.emitter.instruction(&format!("b {}", continue_label));         // no match: continue with the next candidate
            ctx.emitter.label(&nearby);
            ctx.emitter.instruction(&format!("b {}", matched_label));          // jump to the (possibly distant) candidate body
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", ptr_offset);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", len_offset);
            abi::emit_symbol_address(ctx.emitter, "rdx", &candidate_label);
            abi::emit_load_int_immediate(ctx.emitter, "rcx", candidate_len as i64);
            abi::emit_call_label(ctx.emitter, helper);
            let nearby = ctx.next_label("reflection_name_match");
            ctx.emitter.instruction("cmp rax, 0");                              // match the runtime name
            ctx.emitter.instruction(&format!("je {}", nearby));                 // select this candidate's metadata
            ctx.emitter.instruction(&format!("jmp {}", continue_label));        // no match: continue with the next candidate
            ctx.emitter.label(&nearby);
            ctx.emitter.instruction(&format!("jmp {}", matched_label));         // jump to the (possibly distant) candidate body
        }
    }
}

/// Throws php-src's class-not-found `ReflectionException` for the pushed runtime name.
fn emit_class_not_found_exception(
    ctx: &mut FunctionContext<'_>,
    ptr_offset: usize,
    len_offset: usize,
) {
    emit_reflection_not_found_exception(
        ctx,
        b"Class \"",
        b"\" does not exist",
        ptr_offset,
        len_offset,
    );
}

/// Emits a `ReflectionException` for a missing reflected method by name.
fn emit_method_not_found_exception(
    ctx: &mut FunctionContext<'_>,
    ptr_offset: usize,
    len_offset: usize,
) {
    emit_reflection_not_found_exception(
        ctx,
        b"Method ",
        b"() does not exist",
        ptr_offset,
        len_offset,
    );
}

/// Emits a `ReflectionException` for a missing reflected function by name.
fn emit_function_not_found_exception(
    ctx: &mut FunctionContext<'_>,
    ptr_offset: usize,
    len_offset: usize,
) {
    emit_reflection_not_found_exception(
        ctx,
        b"Function ",
        b"() does not exist",
        ptr_offset,
        len_offset,
    );
}

/// Emits a `ReflectionException` whose message wraps the pushed runtime name.
fn emit_reflection_not_found_exception(
    ctx: &mut FunctionContext<'_>,
    prefix: &[u8],
    suffix: &[u8],
    ptr_offset: usize,
    len_offset: usize,
) {
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix);
    let (suffix_label, suffix_len) = ctx.data.add_string(suffix);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &prefix_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", prefix_len as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x3", ptr_offset);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x4", len_offset);
            abi::emit_call_label(ctx.emitter, "__rt_concat");
            let (ptr, len) = abi::string_result_regs(ctx.emitter);
            abi::emit_push_reg_pair(ctx.emitter, ptr, len);
            abi::emit_symbol_address(ctx.emitter, "x3", &suffix_label);
            abi::emit_load_int_immediate(ctx.emitter, "x4", suffix_len as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            abi::emit_call_label(ctx.emitter, "__rt_concat");
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rax", &prefix_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", prefix_len as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", ptr_offset);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", len_offset);
            abi::emit_call_label(ctx.emitter, "__rt_concat");
            let (ptr, len) = abi::string_result_regs(ctx.emitter);
            abi::emit_push_reg_pair(ctx.emitter, ptr, len);
            abi::emit_symbol_address(ctx.emitter, "rdi", &suffix_label);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", suffix_len as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdx", 8);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            abi::emit_call_label(ctx.emitter, "__rt_concat");
        }
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    crate::codegen::lower_inst::exceptions::emit_reflection_exception_from_string_result(ctx);
}

/// Emits an unconditional branch for the current target.
fn emit_branch(ctx: &mut FunctionContext<'_>, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("b {}", label)),    // continue the name dispatch
        Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {}", label)),   // continue the name dispatch
    }
}

/// Returns the canonical class-like names a runtime `ReflectionClass` name can select.
fn reflection_name_dispatch_candidates(ctx: &FunctionContext<'_>) -> Vec<String> {
    let spelled = ctx
        .module
        .data
        .strings
        .iter()
        .chain(ctx.module.data.class_names.iter())
        .map(|name| crate::names::php_symbol_key(name.trim_start_matches('\\')))
        .collect::<std::collections::HashSet<_>>();
    let spelled_name = |name: &str| spelled.contains(&crate::names::php_symbol_key(name));
    let mut names = std::collections::BTreeSet::new();
    for (name, info) in &ctx.module.class_infos {
        if !info.is_internal || spelled_name(name) {
            names.insert(name.clone());
        }
    }
    for (name, info) in &ctx.module.interface_infos {
        if info.declaration_span != crate::span::Span::dummy() || spelled_name(name) {
            names.insert(name.clone());
        }
    }
    for name in ctx.module.enum_infos.keys() {
        if spelled_name(name) {
            names.insert(name.clone());
        }
    }
    names.extend(ctx.module.declared_trait_uses.keys().cloned());
    names.extend(ctx.module.declared_trait_methods.keys().cloned());
    names
        .into_iter()
        .filter(|name| !name.is_empty())
        .collect()
}

/// Lowers `ReflectionMethod($runtimeClass, $runtimeMethod)` by name.
///
/// Returns `Ok(false)` when the operands are not runtime strings, leaving the literal path or
/// its diagnostic to run.
pub(super) fn lower_dynamic_reflection_method_new(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    owner_class_name: &str,
    object_class_name: &str,
) -> Result<bool> {
    if owner_class_name != "ReflectionMethod" {
        return Ok(false);
    }
    if let [name_operand] = inst.operands.as_slice() {
        return lower_dynamic_reflection_method_from_full_name(ctx, inst, *name_operand, object_class_name);
    }
    let (Some(class_operand), Some(method_operand)) =
        (inst.operands.first().copied(), inst.operands.get(1).copied())
    else {
        return Ok(false);
    };
    if !is_runtime_string_operand(ctx, class_operand)? || !is_runtime_string_operand(ctx, method_operand)? {
        return Ok(false);
    }
    if is_constant_name_operand(ctx, class_operand) && is_constant_name_operand(ctx, method_operand) {
        return Ok(false);
    }
    let candidates = reflection_method_dispatch_candidates(ctx)?;
    if candidates.is_empty() {
        return Ok(false);
    }
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("reflection object_new missing result"))?;
    let class_non_string = ctx.next_label("reflection_method_class_non_string");
    let method_non_string = ctx.next_label("reflection_method_name_non_string");
    let fallback = ctx.next_label("reflection_method_fallback");
    let done = ctx.next_label("reflection_method_done");
    let case_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_method_case"))
        .collect::<Vec<_>>();
    let continue_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_method_next"))
        .collect::<Vec<_>>();

    if !super::super::dynamic_mixed_candidates::emit_generic_dynamic_new_class_string(
        ctx,
        class_operand,
        &class_non_string,
    )? {
        return Ok(false);
    }
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr, len);
    if !super::super::dynamic_mixed_candidates::emit_generic_dynamic_new_class_string(
        ctx,
        method_operand,
        &method_non_string,
    )? {
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        return Ok(false);
    }
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr, len);

    for ((candidate, label), continue_label) in candidates
        .iter()
        .zip(case_labels.iter())
        .zip(continue_labels.iter())
    {
        let after_method = ctx.next_label("reflection_method_name_matches");
        // Method names are case-insensitive, as are class names.
        emit_name_match_at(
            ctx,
            0,
            8,
            &candidate.member.name,
            true,
            &after_method,
            continue_label,
        );
        ctx.emitter.label(&after_method);
        emit_name_match_at(
            ctx,
            16,
            24,
            &candidate.class_name,
            true,
            label,
            continue_label,
        );
        ctx.emitter.label(continue_label);
    }
    emit_branch(ctx, &fallback);

    for (candidate, label) in candidates.iter().zip(case_labels.iter()) {
        ctx.emitter.label(label);
        let metadata =
            reflection_method_owner_metadata_with_statics(ctx, candidate.member.clone())?;
        emit_reflection_owner_object(ctx, object_class_name, &metadata)?;
        ctx.store_result_value(result)?;
        emit_branch(ctx, &done);
    }

    ctx.emitter.label(&fallback);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_class_not_found_exception(ctx, 16, 24);
    ctx.emitter.label(&class_non_string);
    emit_type_error(ctx, "ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be of type object|string");
    ctx.emitter.label(&method_non_string);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_type_error(ctx, "ReflectionMethod::__construct(): Argument #2 ($method) must be of type ?string");
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(true)
}

/// Lowers `ReflectionMethod("Class::method")` and `createFromMethodName()` by full name.
fn lower_dynamic_reflection_method_from_full_name(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    operand: ValueId,
    object_class_name: &str,
) -> Result<bool> {
    if !is_runtime_string_operand(ctx, operand)? || is_constant_name_operand(ctx, operand) {
        return Ok(false);
    }
    let candidates = reflection_method_dispatch_candidates(ctx)?;
    if candidates.is_empty() {
        return Ok(false);
    }
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("reflection object_new missing result"))?;
    let fallback = ctx.next_label("reflection_method_full_fallback");
    let non_string = ctx.next_label("reflection_method_full_non_string");
    let done = ctx.next_label("reflection_method_full_done");
    let case_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_method_full_case"))
        .collect::<Vec<_>>();
    let continue_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_method_full_next"))
        .collect::<Vec<_>>();

    if !super::super::dynamic_mixed_candidates::emit_generic_dynamic_new_class_string(
        ctx,
        operand,
        &non_string,
    )? {
        return Ok(false);
    }
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr, len);
    for ((candidate, label), continue_label) in candidates
        .iter()
        .zip(case_labels.iter())
        .zip(continue_labels.iter())
    {
        let full_name = format!("{}::{}", candidate.class_name, candidate.member.name);
        emit_name_match_at(ctx, 0, 8, &full_name, true, label, continue_label);
        ctx.emitter.label(continue_label);
    }
    emit_branch(ctx, &fallback);

    for (candidate, label) in candidates.iter().zip(case_labels.iter()) {
        ctx.emitter.label(label);
        let metadata =
            reflection_method_owner_metadata_with_statics(ctx, candidate.member.clone())?;
        emit_reflection_owner_object(ctx, object_class_name, &metadata)?;
        ctx.store_result_value(result)?;
        emit_branch(ctx, &done);
    }

    ctx.emitter.label(&fallback);
    emit_method_not_found_exception(ctx, 0, 8);
    ctx.emitter.label(&non_string);
    let location = ctx.current_source_location();
    crate::codegen::lower_inst::exceptions::emit_type_error_at(
        ctx,
        "ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be of type object|string",
        location,
    );
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(true)
}

/// One class/member pair selected by a runtime ReflectionMethod constructor.
struct DynamicReflectionMethodCandidate {
    class_name: String,
    member: ReflectionListedMember,
}

/// Returns every class/interface/trait method a runtime ReflectionMethod name can select.
fn reflection_method_dispatch_candidates(
    ctx: &FunctionContext<'_>,
) -> Result<Vec<DynamicReflectionMethodCandidate>> {
    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for class_name in reflection_name_dispatch_candidates(ctx) {
        if let Some((resolved_name, info)) = resolve_reflection_class(ctx, &class_name) {
            for method_name in reflection_class_method_names(ctx, resolved_name) {
                if !seen.insert((php_symbol_key(resolved_name), php_symbol_key(&method_name))) {
                    continue;
                }
                if let Some(member) =
                    reflection_class_method_member(ctx, resolved_name, info, &method_name)?
                {
                    candidates.push(DynamicReflectionMethodCandidate {
                        class_name: resolved_name.to_string(),
                        member,
                    });
                }
            }
        }
        if let Some(interface_name) = resolve_reflection_interface(ctx, &class_name) {
            if let Some(info) = ctx.module.interface_infos.get(interface_name) {
                let method_names = reflection_interface_method_names(ctx, interface_name);
                for member in
                    reflection_interface_method_members(ctx, info, interface_name, &method_names)?
                {
                    if seen.insert((php_symbol_key(interface_name), php_symbol_key(&member.name))) {
                        candidates.push(DynamicReflectionMethodCandidate {
                            class_name: interface_name.to_string(),
                            member,
                        });
                    }
                }
            }
        }
        if let Some(trait_name) = resolve_reflection_trait(ctx, &class_name) {
            if let Some(methods) = ctx.module.declared_trait_methods.get(trait_name) {
                let method_names = reflection_trait_method_names(ctx, trait_name);
                for member in
                    reflection_trait_method_members(ctx, methods, trait_name, &method_names)?
                {
                    if seen.insert((php_symbol_key(trait_name), php_symbol_key(&member.name))) {
                        candidates.push(DynamicReflectionMethodCandidate {
                            class_name: trait_name.to_string(),
                            member,
                        });
                    }
                }
            }
        }
    }
    Ok(candidates)
}

/// Lowers `ReflectionFunction($runtimeName)` by name.
///
/// Returns `Ok(false)` when the operand is not a runtime string, leaving the literal path or
/// its diagnostic to run.
pub(super) fn lower_dynamic_reflection_function_new(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    owner_class_name: &str,
    object_class_name: &str,
) -> Result<bool> {
    if owner_class_name != "ReflectionFunction" {
        return Ok(false);
    }
    let Some(operand) = inst.operands.first().copied() else {
        return Ok(false);
    };
    if !is_runtime_string_operand(ctx, operand)? || is_constant_name_operand(ctx, operand) {
        return Ok(false);
    }
    let mut seen = std::collections::HashSet::new();
    let mut candidates = Vec::new();
    let mut names = ctx
        .module
        .functions
        .iter()
        .filter(|function| !function.flags.is_closure)
        .map(|function| function.name.trim_start_matches('\\').to_string())
        .collect::<Vec<_>>();
    names.extend(
        reflection_only_internal_function_names()
            .iter()
            .map(|name| (*name).to_string()),
    );
    for name in names {
        if name.is_empty()
            || name.starts_with("__elephc_")
            || name.starts_with("{closure")
            || !seen.insert(crate::names::php_symbol_key(&name))
        {
            continue;
        }
        if let Ok(metadata) = reflection_function_metadata_for_name(ctx, &name) {
            if metadata.reflected_name.is_some() {
                candidates.push((name, metadata));
            }
        }
    }
    if candidates.is_empty() {
        return Ok(false);
    }
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("reflection object_new missing result"))?;
    let fallback = ctx.next_label("reflection_function_fallback");
    let non_string = ctx.next_label("reflection_function_non_string");
    let done = ctx.next_label("reflection_function_done");
    let case_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_function_case"))
        .collect::<Vec<_>>();
    let continue_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_function_next"))
        .collect::<Vec<_>>();

    if !super::super::dynamic_mixed_candidates::emit_generic_dynamic_new_class_string(
        ctx,
        operand,
        &non_string,
    )? {
        return Ok(false);
    }
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr, len);
    for ((candidate, label), continue_label) in candidates
        .iter()
        .zip(case_labels.iter())
        .zip(continue_labels.iter())
    {
        emit_name_match_at(ctx, 0, 8, &candidate.0, true, label, continue_label);
        ctx.emitter.label(continue_label);
    }
    emit_branch(ctx, &fallback);

    for ((_, metadata), label) in candidates.iter().zip(case_labels.iter()) {
        ctx.emitter.label(label);
        emit_reflection_owner_object(ctx, object_class_name, metadata)?;
        ctx.store_result_value(result)?;
        emit_branch(ctx, &done);
    }

    ctx.emitter.label(&fallback);
    emit_function_not_found_exception(ctx, 0, 8);
    ctx.emitter.label(&non_string);
    let location = ctx.current_source_location();
    crate::codegen::lower_inst::exceptions::emit_type_error_at(
        ctx,
        "ReflectionFunction::__construct(): Argument #1 ($function) must be of type Closure|string",
        location,
    );
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(true)
}

/// Lowers `ReflectionProperty($runtimeClass, $runtimeProperty)` by name.
///
/// Returns `Ok(false)` when the operands are not runtime strings, leaving the literal path (or
/// its diagnostic) to run.
pub(super) fn lower_dynamic_reflection_property_new(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    owner_class_name: &str,
) -> Result<bool> {
    if owner_class_name != "ReflectionProperty" {
        return Ok(false);
    }
    let (Some(class_operand), Some(property_operand)) =
        (inst.operands.first().copied(), inst.operands.get(1).copied())
    else {
        return Ok(false);
    };
    if !is_runtime_string_operand(ctx, class_operand)? || !is_runtime_string_operand(ctx, property_operand)? {
        return Ok(false);
    }
    if is_constant_name_operand(ctx, class_operand) && is_constant_name_operand(ctx, property_operand) {
        return Ok(false);
    }
    let candidates = reflection_property_dispatch_candidates(ctx);
    if candidates.is_empty() {
        return Ok(false);
    }
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("reflection object_new missing result"))?;
    let class_non_string = ctx.next_label("reflection_property_class_non_string");
    let property_non_string = ctx.next_label("reflection_property_name_non_string");
    let fallback = ctx.next_label("reflection_property_fallback");
    let done = ctx.next_label("reflection_property_done");
    let case_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_property_case"))
        .collect::<Vec<_>>();
    let continue_labels = candidates
        .iter()
        .map(|_| ctx.next_label("reflection_property_next"))
        .collect::<Vec<_>>();

    if !super::super::dynamic_mixed_candidates::emit_generic_dynamic_new_class_string(
        ctx,
        class_operand,
        &class_non_string,
    )? {
        return Ok(false);
    }
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr, len);
    if !super::super::dynamic_mixed_candidates::emit_generic_dynamic_new_class_string(
        ctx,
        property_operand,
        &property_non_string,
    )? {
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        return Ok(false);
    }
    let (ptr, len) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr, len);

    for ((candidate, label), continue_label) in candidates
        .iter()
        .zip(case_labels.iter())
        .zip(continue_labels.iter())
    {
        let after_property = ctx.next_label("reflection_property_name_matches");
        emit_name_match_at(
            // Property names are case-sensitive; the class name is not.
            ctx,
            0,
            8,
            &candidate.property_name,
            false,
            &after_property,
            continue_label,
        );
        ctx.emitter.label(&after_property);
        emit_name_match_at(
            ctx,
            16,
            24,
            &candidate.class_name,
            true,
            label,
            continue_label,
        );
        ctx.emitter.label(continue_label);
    }
    emit_branch(ctx, &fallback);

    for (candidate, label) in candidates.iter().zip(case_labels.iter()) {
        ctx.emitter.label(label);
        emit_reflection_member_object(ctx, "ReflectionProperty", &candidate.member)?;
        ctx.store_result_value(result)?;
        emit_branch(ctx, &done);
    }

    ctx.emitter.label(&fallback);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_class_not_found_exception(ctx, 0, 8);
    ctx.emitter.label(&class_non_string);
    emit_type_error(ctx, "ReflectionProperty::__construct(): Argument #1 ($class) must be of type object|string");
    ctx.emitter.label(&property_non_string);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_type_error(ctx, "ReflectionProperty::__construct(): Argument #2 ($property) must be of type string");
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    Ok(true)
}

/// One class/property pair selected by a runtime ReflectionProperty constructor.
struct DynamicReflectionPropertyCandidate {
    class_name: String,
    property_name: String,
    member: ReflectionListedMember,
}

/// Returns every class property a runtime `ReflectionProperty` name can select.
fn reflection_property_dispatch_candidates(
    ctx: &FunctionContext<'_>,
) -> Vec<DynamicReflectionPropertyCandidate> {
    let mut candidates = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for class_name in reflection_name_dispatch_candidates(ctx) {
        let Some(info) = ctx.module.class_infos.get(&class_name) else {
            continue;
        };
        for (property_name, _) in info
            .properties
            .iter()
            .chain(info.static_properties.iter())
        {
            if info.is_internal && property_name.starts_with("__") {
                continue;
            }
            if !seen.insert((class_name.clone(), property_name.clone())) {
                continue;
            }
            if let Some(member) =
                reflection_class_property_member(ctx, &class_name, info, property_name)
            {
                candidates.push(DynamicReflectionPropertyCandidate {
                    class_name: class_name.clone(),
                    property_name: property_name.clone(),
                    member,
                });
            }
        }
    }
    candidates
}

/// Returns whether an operand is a compile-time `ConstStr` / `ConstClassName` value.
fn is_constant_name_operand(ctx: &FunctionContext<'_>, value: ValueId) -> bool {
    let Some(value_ref) = ctx.function.value(value) else {
        return false;
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return false;
    };
    ctx.function
        .instruction(inst)
        .is_some_and(|instruction| matches!(instruction.op, Op::ConstStr | Op::ConstClassName))
}

/// Returns whether an operand is a runtime string (or boxed runtime value) name.
fn is_runtime_string_operand(ctx: &FunctionContext<'_>, operand: ValueId) -> Result<bool> {
    Ok(matches!(
        ctx.value_php_type(operand)?.codegen_repr(),
        PhpType::Str | PhpType::Mixed | PhpType::Union(_)
    ))
}

/// Emits the reflection constructor TypeError at the current source location.
fn emit_type_error(ctx: &mut FunctionContext<'_>, message: &str) {
    let location = ctx.current_source_location();
    crate::codegen::lower_inst::exceptions::emit_type_error_at(ctx, message, location);
}
