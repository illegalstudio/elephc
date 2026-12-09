//! Purpose:
//! Answers `is_callable()` for callable arrays naming methods only the calling class can call.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::member_queries::lower_is_callable()`, after the
//!   public runtime lookup, which also serves the entry check of a declared `callable` parameter.
//! - `crate::codegen::lower_inst::objects::outlined_dynamic_property`, which emits the shared
//!   probe bodies a site requests.
//!
//! Key details:
//! - PHP checks callability from the calling scope: inside a class, `[$this, 'privateMethod']`,
//!   a protected method of a related class and `[self::class, 'privateStatic']` are callable.
//!   The runtime `__rt_is_callable_*` helpers only know public methods.
//! - The candidates are the scope-only ones the callable factories and invocations already bind
//!   (`shared_selector::scope_only_*`). A class with none emits nothing, so public-only code and
//!   every function outside a class keep the public lookup unchanged.
//! - A site only checks the array shape, loads the selector block and calls shared bodies: one
//!   per lexical class (the candidate table scan) and one per module (the stamp dispatch of a
//!   closure `Closure::bind` may rebind). Whether a scope has candidates is computed once per
//!   scope, so the cost and the assembly per site do not grow with the number of methods.
//! - The probe runs only after the public lookup answered false, never raises (a malformed
//!   array is simply not callable) and allocates nothing: a receiver row is matched, not bound.

use super::*;

/// Indexed-array value-type stamp of slots holding boxed `Mixed` cells.
const ARRAY_STAMP_MIXED: i64 = 7;
/// Indexed-array value-type stamp of slots holding string pointer/length pairs.
const ARRAY_STAMP_STRING: i64 = 1;
/// Result of the stamp helper when the closure was never rebound at run time.
const SCOPE_PROBE_UNSTAMPED: i64 = 2;
const SCOPE_STAMP_KEY: &str = "scope_is_callable_stamp";
const SCOPE_MATCH_KEY: &str = "scope_is_callable_match";
/// Bytes the stamp helper keeps above its copy of the selector block (16-byte aligned).
const STAMP_HELPER_EXTRA: usize = 16;

/// Turns a false public `is_callable()` verdict in the integer result register into true when
/// `value` is a callable array naming a method only the lexical class can call.
pub(in crate::codegen) fn emit_scope_is_callable_probe(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    boxed: bool,
) -> Result<()> {
    // A closure `Closure::bind` may rebind at run time carries its scope as a stamp.
    let stamp_slot = ctx.local_slot_by_name(crate::names::CLOSURE_SCOPE_LOCAL);
    let has_candidates = ctx.lexical_class().is_some() && scope_probe_has_candidates(ctx);
    if !has_candidates && stamp_slot.is_none() {
        return Ok(());
    }
    ctx.emitter.comment("is_callable: methods only the calling class scope can call");
    let done = ctx.next_label("scope_is_callable_done");
    let miss = ctx.next_label("scope_is_callable_miss");
    let shaped = ctx.next_label("scope_is_callable_shaped");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &done);
    let source = if boxed {
        CallableArraySource::BoxedArray(value)
    } else {
        CallableArraySource::RawArray(value)
    };
    if boxed {
        ctx.load_value_to_result(value)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp x0, #{}", MIXED_TAG_INDEXED_ARRAY)); // only an indexed array can name a method here
                ctx.emitter.instruction(&format!("b.ne {}", miss));             // any other boxed value keeps the public verdict
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp rax, {}", MIXED_TAG_INDEXED_ARRAY)); // only an indexed array can name a method here
                ctx.emitter.instruction(&format!("jne {}", miss));              // any other boxed value keeps the public verdict
            }
        }
    }
    // -- a malformed array is not callable: test the shape the selector slots would require --
    let array_reg = abi::symbol_scratch_reg(ctx.emitter);
    emit_load_callable_array_base(ctx, &source, array_reg)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {}, {}", array_reg, miss));   // a null array names no method
            ctx.emitter.instruction(&format!("ldr x10, [{}]", array_reg));      // load the array element count
            ctx.emitter.instruction("cmp x10, #2");                             // only [receiver, method] can be callable
            ctx.emitter.instruction(&format!("b.ne {}", miss));                 // another length is not callable
            ctx.emitter.instruction(&format!("ldr x10, [{}, #-8]", array_reg)); // load the packed value-type stamp
            ctx.emitter.instruction("lsr x10, x10, #8");                        // move the value-type byte into the low bits
            ctx.emitter.instruction("and x10, x10, #0x7f");                     // isolate the slot representation
            ctx.emitter.instruction(&format!("cmp x10, #{}", ARRAY_STAMP_MIXED)); // do the slots hold boxed Mixed cells?
            ctx.emitter.instruction(&format!("b.eq {}", shaped));               // read them as Mixed selectors
            ctx.emitter.instruction(&format!("cmp x10, #{}", ARRAY_STAMP_STRING)); // do the slots hold string pairs?
            ctx.emitter.instruction(&format!("b.ne {}", miss));                 // no other slot type can name a method
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {}, {}", array_reg, array_reg)); // a null array names no method
            ctx.emitter.instruction(&format!("je {}", miss));                   // leave before reading its header
            ctx.emitter.instruction(&format!("cmp QWORD PTR [{}], 2", array_reg)); // only [receiver, method] can be callable
            ctx.emitter.instruction(&format!("jne {}", miss));                  // another length is not callable
            ctx.emitter.instruction(&format!("mov r10, QWORD PTR [{} - 8]", array_reg)); // load the packed value-type stamp
            ctx.emitter.instruction("shr r10, 8");                              // move the value-type byte into the low bits
            ctx.emitter.instruction("and r10, 0x7f");                           // isolate the slot representation
            ctx.emitter.instruction(&format!("cmp r10, {}", ARRAY_STAMP_MIXED)); // do the slots hold boxed Mixed cells?
            ctx.emitter.instruction(&format!("je {}", shaped));                 // read them as Mixed selectors
            ctx.emitter.instruction(&format!("cmp r10, {}", ARRAY_STAMP_STRING)); // do the slots hold string pairs?
            ctx.emitter.instruction(&format!("jne {}", miss));                  // no other slot type can name a method
        }
    }
    ctx.emitter.label(&shaped);
    emit_boxed_callable_array_selector_slots(ctx, &source, None)?;
    let matched = ctx.next_label("scope_is_callable_matched");
    let release_miss = ctx.next_label("scope_is_callable_release_miss");
    if let Some(slot) = stamp_slot {
        // The stamped scope answers when the closure was rebound; 2 means it never was.
        let offset = ctx.local_offset(slot)?;
        abi::load_at_offset(ctx.emitter, result, offset);
        emit_scope_probe_helper_call(ctx, SCOPE_STAMP_KEY, DynamicPropHelperKind::ScopeIsCallableStamp, None);
        let unstamped = ctx.next_label("scope_is_callable_unstamped");
        emit_branch_if_result_equals(ctx, SCOPE_PROBE_UNSTAMPED, &unstamped);
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &matched);
        abi::emit_jump(ctx.emitter, &release_miss);
        ctx.emitter.label(&unstamped);
    }
    if has_candidates {
        let scope = ctx.lexical_class().map(str::to_string);
        let key = format!("{}:{}", SCOPE_MATCH_KEY, scope.as_deref().unwrap_or(""));
        emit_scope_probe_helper_call(
            ctx, &key, DynamicPropHelperKind::ScopeIsCallableMatch, scope.as_deref(),
        );
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &matched);
    }
    ctx.emitter.label(&release_miss);
    abi::emit_release_temporary_stack(ctx.emitter, MIXED_SELECTOR_BYTES);
    abi::emit_jump(ctx.emitter, &miss);
    ctx.emitter.label(&matched);
    abi::emit_release_temporary_stack(ctx.emitter, MIXED_SELECTOR_BYTES);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&miss);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&done);
    Ok(())
}

/// Whether the lexical class has a scope-only method the probe can name; computed once per scope.
fn scope_probe_has_candidates(ctx: &mut FunctionContext<'_>) -> bool {
    let scope = ctx.lexical_class().map(str::to_string);
    if let Some(known) = ctx.shared.scope_probe_candidates_cached(scope.as_deref()) {
        return known;
    }
    let found = !shared_selector::scope_only_instance_targets(ctx).is_empty()
        || !shared_selector::scope_only_static_cases(ctx, None).is_empty();
    ctx.shared.remember_scope_probe_candidates(scope.as_deref(), found);
    found
}

/// Calls the keyed shared probe helper, requesting its body on first use.
fn emit_scope_probe_helper_call(
    ctx: &mut FunctionContext<'_>,
    key: &str,
    kind: DynamicPropHelperKind,
    scope: Option<&str>,
) {
    let label = ctx.keyed_global_label(key, key.split(':').next().unwrap_or(key));
    ctx.shared.request_dynamic_prop_helper(key, &label, kind, scope);
    abi::emit_call_label(ctx.emitter, &label);
}

/// Branches to `label` when the integer result register equals `value`.
fn emit_branch_if_result_equals(ctx: &mut FunctionContext<'_>, value: i64, label: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("cmp {}, #{}", result, value)), // is this the answer?
        Arch::X86_64 => ctx.emitter.instruction(&format!("cmp {}, {}", result, value)), // is this the answer?
    }
    abi::emit_branch_if_equal_wide(ctx.emitter, label);
}

/// Opens a probe helper: prologue, nested-call register save, and a private copy of the caller's
/// selector block on the temporary stack with `extra` bytes reserved above it (the stamp, which
/// arrives in the integer result register, is kept there).
fn begin_probe_helper(
    ctx: &mut FunctionContext<'_>,
    frame_size: usize,
    saved_nested_offset: usize,
    label: &str,
    extra: usize,
) {
    ctx.emitter.blank();
    ctx.emitter.comment(&format!("--- shared is_callable scope probe: {} ---", label));
    ctx.emitter.label(label);
    abi::emit_frame_prologue(ctx.emitter, frame_size);
    let nested = abi::nested_call_reg(ctx.emitter);
    abi::store_at_offset(ctx.emitter, nested, saved_nested_offset);
    abi::emit_reserve_temporary_stack(ctx.emitter, MIXED_SELECTOR_BYTES + extra);
    if extra > 0 {
        let result = abi::int_result_reg(ctx.emitter);
        abi::emit_store_to_sp(ctx.emitter, result, MIXED_SELECTOR_BYTES);
    }
    for offset in (0..MIXED_SELECTOR_BYTES).step_by(8) {
        let source = frame_size + MIXED_SELECTOR_BYTES + extra + offset;
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("ldr x9, [sp, #{}]", source)); // read the caller's selector word
                ctx.emitter.instruction(&format!("str x9, [sp, #{}]", offset)); // keep it where the search expects it
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", source)); // read the caller's selector word
                ctx.emitter.instruction(&format!("mov QWORD PTR [rsp + {}], r10", offset)); // keep it where the search expects it
            }
        }
    }
}

/// Closes a probe helper: releases the copy, restores the nested-call register and returns.
fn end_probe_helper(
    ctx: &mut FunctionContext<'_>,
    frame_size: usize,
    saved_nested_offset: usize,
    extra: usize,
) {
    abi::emit_release_temporary_stack(ctx.emitter, MIXED_SELECTOR_BYTES + extra);
    let nested = abi::nested_call_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, nested, saved_nested_offset);
    abi::emit_frame_restore(ctx.emitter, frame_size);
    abi::emit_return(ctx.emitter);
}

/// Emits the shared per-scope body: 1 in the integer result register when the selector block
/// matches an instance or static method only `scope` can call, else 0.
pub(in crate::codegen) fn emit_scope_match_helper(
    module: &crate::ir::Module,
    emitter: &mut crate::codegen_support::emit::Emitter,
    data: &mut crate::codegen::data_section::DataSection,
    shared: &mut crate::codegen::shared_state::SharedCodegenState,
    label: &str,
    scope: Option<&str>,
) -> Result<()> {
    let mut function = crate::codegen::shared_helper::helper_function(label, PhpType::Callable);
    function.lexical_class = scope.map(str::to_string);
    let layout = crate::codegen::frame::layout_for_function(&function, emitter.target, false, false, false);
    let saved_nested_offset = layout.frame_size - 8;
    let frame_size = layout.frame_size + 16;
    let mut ctx = FunctionContext::new(
        module, &function, emitter, data, shared, layout, false, false, false, None,
    );
    begin_probe_helper(&mut ctx, frame_size, saved_nested_offset, label, 0);
    let instance_targets = shared_selector::scope_only_instance_targets(&ctx);
    let static_cases = shared_selector::scope_only_static_cases(&mut ctx, None);
    let result = abi::int_result_reg(ctx.emitter);
    let matched = ctx.next_label("scope_is_callable_matched");
    let end = ctx.next_label("scope_is_callable_end");
    let static_label = ctx.next_label("scope_is_callable_static");
    selector_tables::emit_instance_target_table_match(
        &mut ctx,
        &instance_targets,
        selector_tables::ReceiverSelector::CallableArray,
        &matched,
        &static_label,
    )?;
    ctx.emitter.label(&static_label);
    for case in static_cases.iter() {
        let next = ctx.next_label("scope_is_callable_static_next");
        emit_branch_if_mixed_static_case_mismatch(&mut ctx, case, &next);
        abi::emit_jump(ctx.emitter, &matched);
        ctx.emitter.label(&next);
    }
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    abi::emit_jump(ctx.emitter, &end);
    ctx.emitter.label(&matched);
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    ctx.emitter.label(&end);
    end_probe_helper(&mut ctx, frame_size, saved_nested_offset, 0);
    Ok(())
}

/// Emits the shared stamp dispatch: the stamp (integer result register) names a class the closure
/// was rebound to; 1 when that class's callable-array search finds the selector block's method,
/// 0 when it does not, 2 when no class carries the stamp. One body per module.
pub(in crate::codegen) fn emit_scope_stamp_helper(
    module: &crate::ir::Module,
    emitter: &mut crate::codegen_support::emit::Emitter,
    data: &mut crate::codegen::data_section::DataSection,
    shared: &mut crate::codegen::shared_state::SharedCodegenState,
    label: &str,
) -> Result<()> {
    let function = crate::codegen::shared_helper::helper_function(label, PhpType::Callable);
    let layout = crate::codegen::frame::layout_for_function(&function, emitter.target, false, false, false);
    let saved_nested_offset = layout.frame_size - 8;
    let frame_size = layout.frame_size + 16;
    let mut ctx = FunctionContext::new(
        module, &function, emitter, data, shared, layout, false, false, false, None,
    );
    begin_probe_helper(&mut ctx, frame_size, saved_nested_offset, label, STAMP_HELPER_EXTRA);
    let mut classes: Vec<(u64, String)> = ctx
        .module
        .class_infos
        .iter()
        .filter(|(_, info)| class_chain_has_non_public_method(&ctx, info))
        .map(|(name, info)| (info.class_id, name.trim_start_matches('\\').to_string()))
        .collect();
    classes.sort();
    let stamp = match ctx.emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    };
    let result = abi::int_result_reg(ctx.emitter);
    let found = ctx.next_label("scope_is_callable_stamped_done");
    let miss = ctx.next_label("scope_is_callable_stamped_miss");
    let end = ctx.next_label("scope_is_callable_end");
    for (class_id, class_name) in classes {
        let next = ctx.next_label("scope_is_callable_stamp_next");
        abi::emit_load_temporary_stack_slot(ctx.emitter, stamp, MIXED_SELECTOR_BYTES);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                // `cmp` takes a 12-bit immediate, and a large world has more classes than that.
                abi::emit_load_int_immediate(ctx.emitter, "x11", (class_id + 1) as i64);
                ctx.emitter.instruction(&format!("cmp {}, x11", stamp));         // is the closure bound to this class at run time?
                ctx.emitter.instruction(&format!("b.ne {}", next));             // another scope: keep looking
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {}, {}", stamp, class_id + 1)); // is the closure bound to this class at run time?
                ctx.emitter.instruction(&format!("jne {}", next));              // another scope: keep looking
            }
        }
        emit_shared_callable_array_lookup_call(&mut ctx, &CallableResolverMiss::Ignore, Some(&class_name));
        abi::emit_jump(ctx.emitter, &found);
        ctx.emitter.label(&next);
    }
    abi::emit_load_int_immediate(ctx.emitter, result, SCOPE_PROBE_UNSTAMPED);
    abi::emit_jump(ctx.emitter, &end);
    ctx.emitter.label(&found);
    let flag_reg = runtime_descriptor_owned_flag_reg(&ctx);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #{}", flag_reg, CALLABLE_ARRAY_LOOKUP_MISS)); // did the bound scope find a method?
            ctx.emitter.instruction(&format!("b.eq {}", miss));                 // nothing matched in the bound scope
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, {}", flag_reg, CALLABLE_ARRAY_LOOKUP_MISS)); // did the bound scope find a method?
            ctx.emitter.instruction(&format!("je {}", miss));                   // nothing matched in the bound scope
        }
    }
    abi::emit_load_int_immediate(ctx.emitter, result, 1);
    abi::emit_jump(ctx.emitter, &end);
    ctx.emitter.label(&miss);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&end);
    end_probe_helper(&mut ctx, frame_size, saved_nested_offset, STAMP_HELPER_EXTRA);
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::platform::Target;

    /// The closure-scope stamp dispatch loads a class id into a register before comparing it on
    /// AArch64. `cmp` takes a 12-bit immediate, and the Symfony demo's class ids pass 4095: the
    /// assembler rejected the emitted `cmp x9, #<id>` with `expected compatible register, symbol
    /// or integer in range [0, 4095]`.
    #[test]
    fn stamp_dispatch_compares_the_scope_id_through_a_register() {
        let source = "<?php \
            class ScopeProbeWorld { private function secret(): string { return 's'; } } \
            $fn = function (string $scope, object $o): bool { return is_callable([$o, 'secret']); }; \
            $bound = \\Closure::bind($fn, null, $argc > 0 ? 'ScopeProbeWorld' : 'Other');";
        for target in ["linux-aarch64", "macos-aarch64", "ios-arm64", "ios-sim-arm64"] {
            let module = crate::ir_lower::tests::lower_source_at_for_target(
                source,
                std::path::Path::new("main.php"),
                std::path::Path::new("."),
                Target::parse(target).unwrap(),
            );
            let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
                .expect("the scope probe compiles");
            let helper = assembly
                .split_once("--- shared is_callable scope probe: ")
                .unwrap_or_else(|| panic!("{target}: the stamp helper is emitted"))
                .1;
            // Only the stamp dispatch: the shared lookup's returned flag is compared against a
            // small tag after the class ladder, and that compare legitimately uses an immediate.
            let dispatch = helper
                .split("bl _eir_shared_callable_array_lookup_")
                .next()
                .unwrap_or(helper);
            assert!(
                dispatch.contains("cmp x9, x11"),
                "{target}: the scope id goes through a register:\n{dispatch}"
            );
            assert!(
                !dispatch.contains("cmp x9, #"),
                "{target}: no immediate class-id compare:\n{dispatch}"
            );
        }
    }
}
