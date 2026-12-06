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
    emit_class_not_found_exception(ctx);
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
    let (candidate_label, candidate_len) = ctx.data.add_string(candidate.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            abi::emit_symbol_address(ctx.emitter, "x3", &candidate_label);
            abi::emit_load_int_immediate(ctx.emitter, "x4", candidate_len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_strcasecmp");
            let nearby = ctx.next_label("reflection_name_match");
            ctx.emitter.instruction("cmp x0, #0");                              // match the case-insensitive class name
            ctx.emitter.instruction(&format!("b.eq {}", nearby));               // select this candidate's metadata
            ctx.emitter.instruction(&format!("b {}", continue_label));         // no match: continue with the next candidate
            ctx.emitter.label(&nearby);
            ctx.emitter.instruction(&format!("b {}", matched_label));          // jump to the (possibly distant) candidate body
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 8);
            abi::emit_symbol_address(ctx.emitter, "rdx", &candidate_label);
            abi::emit_load_int_immediate(ctx.emitter, "rcx", candidate_len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_strcasecmp");
            let nearby = ctx.next_label("reflection_name_match");
            ctx.emitter.instruction("cmp rax, 0");                              // match the case-insensitive class name
            ctx.emitter.instruction(&format!("je {}", nearby));                 // select this candidate's metadata
            ctx.emitter.instruction(&format!("jmp {}", continue_label));        // no match: continue with the next candidate
            ctx.emitter.label(&nearby);
            ctx.emitter.instruction(&format!("jmp {}", matched_label));         // jump to the (possibly distant) candidate body
        }
    }
}

/// Throws php-src's class-not-found `ReflectionException` for the pushed runtime name.
fn emit_class_not_found_exception(ctx: &mut FunctionContext<'_>) {
    let (prefix_label, prefix_len) = ctx.data.add_string(b"Class \"");
    let (suffix_label, suffix_len) = ctx.data.add_string(b"\" does not exist");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &prefix_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", prefix_len as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x3", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x4", 8);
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
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 8);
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
