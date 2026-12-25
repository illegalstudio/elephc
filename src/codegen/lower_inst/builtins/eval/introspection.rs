//! Purpose:
//! Lowers callable, member, class-relation, and object introspection through eval.
//!
//! Called from:
//! - The eval lowering facade and sibling eval support modules.
//!
//! Key details:
//! - Predicate results preserve Mixed boxing and target-aware ABI handling.
//! - Named and dynamic object predicates recover escaped dynamic-object owners without a
//!   callee-local eval context.

use super::*;

/// Lowers a callable-array dispatch through the eval bridge.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_callable_call_array(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    callback: ValueId,
    arg_array: ValueId,
) -> Result<()> {
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    ensure_eval_context(ctx)?;
    store_eval_mixed_operand_at(ctx, callback, EVAL_TEMP_CELL_OFFSET)?;
    store_eval_mixed_operand_at(ctx, arg_array, EVAL_CALLABLE_ARG_ARRAY_OFFSET)?;
    load_eval_context_to_arg(ctx, 0);
    let callback_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, callback_arg, EVAL_TEMP_CELL_OFFSET);
    let arg_array_arg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg_array_arg, EVAL_CALLABLE_ARG_ARRAY_OFFSET);
    let out_arg = abi::int_arg_reg_name(ctx.emitter.target, 3);
    abi::emit_temporary_stack_address(ctx.emitter, out_arg, 0);
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_callable_call_array");
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_eval_status_check(ctx);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, EVAL_RESULT_VALUE_CELL_OFFSET);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    store_if_result(ctx, inst)
}

/// Captures a selected callback's reference flag before native argument effects.
pub(in crate::codegen::lower_inst) fn lower_callable_parameter_is_by_ref(
    ctx: &mut FunctionContext<'_>, inst: &Instruction,
) -> Result<()> {
    let callback = expect_operand(inst, 0)?;
    let name = expect_operand(inst, 1)?;
    let position = expect_operand(inst, 2)?;
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    ensure_eval_context(ctx)?;
    let target = ctx.emitter.target;
    let position_arg = abi::int_arg_reg_name(target, 4);
    ctx.load_value_to_reg(position, position_arg)?;
    let name_pointer = abi::int_arg_reg_name(target, 2);
    let name_length = abi::int_arg_reg_name(target, 3);
    ctx.load_string_value_to_regs(name, name_pointer, name_length)?;
    ctx.load_value_to_reg(callback, abi::int_arg_reg_name(target, 1))?;
    load_eval_context_to_arg(ctx, 0);
    abi::emit_call_label(ctx.emitter, &target.extern_symbol("__elephc_eval_callable_parameter_is_by_ref"));
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    store_if_result(ctx, inst)
}

/// Lowers an `is_callable()` probe through eval dynamic callable metadata.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_is_callable(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    callback: ValueId,
) -> Result<()> {
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    ensure_eval_context(ctx)?;
    store_eval_mixed_operand_at(ctx, callback, EVAL_TEMP_CELL_OFFSET)?;
    load_eval_context_to_arg(ctx, 0);
    let callback_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, callback_arg, EVAL_TEMP_CELL_OFFSET);
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_is_callable");
    abi::emit_call_label(ctx.emitter, &symbol);
    retire_eval_metadata_operand_boxes(ctx, &[(callback, EVAL_TEMP_CELL_OFFSET)])?;
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    box_eval_bool_result_if_mixed(ctx, inst);
    store_if_result(ctx, inst)
}

/// Lowers member-existence introspection through eval dynamic metadata.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_member_exists(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: ValueId,
    member: ValueId,
    name: &str,
) -> Result<()> {
    let lookup_kind = eval_member_lookup_kind(name)?;
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    ensure_eval_context(ctx)?;
    store_eval_mixed_operand_at(ctx, target, EVAL_TEMP_CELL_OFFSET)?;
    store_eval_mixed_operand_at(ctx, member, EVAL_CODE_PTR_OFFSET)?;
    load_eval_context_to_arg(ctx, 0);
    let target_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, target_arg, EVAL_TEMP_CELL_OFFSET);
    let member_arg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_load_temporary_stack_slot(ctx.emitter, member_arg, EVAL_CODE_PTR_OFFSET);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 3),
        lookup_kind,
    );
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_member_exists");
    abi::emit_call_label(ctx.emitter, &symbol);
    retire_eval_metadata_operand_boxes(ctx, &[
        (target, EVAL_TEMP_CELL_OFFSET), (member, EVAL_CODE_PTR_OFFSET),
    ])?;
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    box_eval_bool_result_if_mixed(ctx, inst);
    store_if_result(ctx, inst)
}

/// Lowers class/interface/trait relation introspection through eval dynamic metadata.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_class_relation(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: ValueId,
    name: &str,
) -> Result<()> {
    let relation_kind = eval_class_relation_kind(name)?;
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    ensure_eval_context(ctx)?;
    store_eval_mixed_operand_at(ctx, target, EVAL_TEMP_CELL_OFFSET)?;
    load_eval_context_to_arg(ctx, 0);
    let target_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, target_arg, EVAL_TEMP_CELL_OFFSET);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 2),
        relation_kind,
    );
    let out_arg = abi::int_arg_reg_name(ctx.emitter.target, 3);
    abi::emit_temporary_stack_address(ctx.emitter, out_arg, 0);
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_class_relation");
    abi::emit_call_label(ctx.emitter, &symbol);
    retire_eval_metadata_operand_boxes(ctx, &[(target, EVAL_TEMP_CELL_OFFSET)])?;
    emit_eval_status_check(ctx);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, EVAL_RESULT_VALUE_CELL_OFFSET);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    store_if_result(ctx, inst)
}

/// Converts a borrowed boxed object through its eval owner and retires the discarded text.
///
/// The caller has already checked stringability and rooted the operand. The owning context
/// takes precedence over native carrier metadata, so an eval override runs exactly once.
pub(in crate::codegen::lower_inst::builtins) fn emit_discarded_object_string_context(
    ctx: &mut FunctionContext<'_>,
    object: ValueId,
) -> Result<()> {
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    for offset in [0, EVAL_RESULT_VALUE_CELL_OFFSET, EVAL_RESULT_ERROR_OFFSET] {
        abi::emit_store_to_sp(ctx.emitter, scratch, offset);
    }
    let value_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    ctx.load_value_to_reg(object, value_arg)?;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), 0);
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_string_context");
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_eval_status_check(ctx);
    abi::emit_load_temporary_stack_slot(ctx.emitter, abi::int_result_reg(ctx.emitter), EVAL_RESULT_VALUE_CELL_OFFSET);
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    Ok(())
}

/// Resolves an object's class name through its owning eval context when one exists.
///
/// The object payload pointer is expected in the architecture's integer result register
/// (`x0`/`rax`) and is restored there on the fallback path so the compiled class-name tables
/// can answer for ordinary AOT objects. A successful lookup leaves the PHP string in the
/// target's string result registers and jumps to `done_label`; `fallback_label` continues the
/// caller's table lookup.
pub(in crate::codegen::lower_inst::builtins) fn emit_context_free_object_class_name(
    ctx: &mut FunctionContext<'_>,
    lookup_kind: i64,
    fallback_label: &str,
    done_label: &str,
    parent_boxed: bool,
) {
    let arch = ctx.emitter.target.arch;
    let status_reg = abi::int_result_reg(ctx.emitter);
    let found_label = ctx.next_label("eval_dynamic_class_found");
    let not_found_label = ctx.next_label("eval_dynamic_class_not_found");
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    abi::emit_store_to_sp(ctx.emitter, status_reg, EVAL_TEMP_CELL_OFFSET);
    abi::emit_reg_move(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        status_reg,
    );
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 1),
        lookup_kind,
    );
    abi::emit_temporary_stack_address(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 2),
        0,
    );
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_dynamic_object_class_name");
    abi::emit_call_label(ctx.emitter, &symbol);
    match arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {status_reg}, #0"));          // status 0 resolves an eval-declared class
            ctx.emitter.instruction(&format!("b.eq {found_label}"));            // publish the eval class name
            ctx.emitter.instruction(&format!("cmp {status_reg}, #1"));          // status 1 means no owning eval context
            ctx.emitter.instruction(&format!("b.eq {not_found_label}"));        // restore the object and fall back
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {status_reg}, 0"));           // status 0 resolves an eval-declared class
            ctx.emitter.instruction(&format!("je {found_label}"));              // publish the eval class name
            ctx.emitter.instruction(&format!("cmp {status_reg}, 1"));           // status 1 means no owning eval context
            ctx.emitter.instruction(&format!("je {not_found_label}"));          // restore the object and fall back
        }
    }
    emit_eval_status_check(ctx);
    abi::emit_jump(ctx.emitter, &not_found_label);

    ctx.emitter.label(&not_found_label);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        status_reg,
        EVAL_TEMP_CELL_OFFSET,
    );
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    abi::emit_jump(ctx.emitter, fallback_label);

    ctx.emitter.label(&found_label);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        status_reg,
        EVAL_RESULT_VALUE_CELL_OFFSET,
    );
    if parent_boxed {
        // `get_parent_class()` answers `string|false`: the bridge cell is the result unless
        // its name is empty.
        emit_eval_class_cell_empty_as_false(ctx);
    } else {
        emit_owned_eval_class_name_string(ctx);
    }
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    abi::emit_jump(ctx.emitter, done_label);
}

/// Turns a bridge class-name cell in the result register into `string|false`.
///
/// A non-empty name keeps the cell as the result. An empty name means "no parent": the cell is
/// released and PHP `false` is boxed instead.
fn emit_eval_class_cell_empty_as_false(ctx: &mut FunctionContext<'_>) {
    let empty_label = ctx.next_label("eval_class_cell_empty");
    let done_label = ctx.next_label("eval_class_cell_done");
    let result_reg = abi::int_result_reg(ctx.emitter);
    let (_, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {len_reg}, {empty_label}"));  // an empty class name means no parent
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {len_reg}, {len_reg}"));     // an empty class name means no parent
            ctx.emitter.instruction(&format!("jz {empty_label}"));              // answer false instead of the empty string
        }
    }
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&empty_label);
    abi::emit_pop_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    ctx.emitter.label(&done_label);
}

/// Transfers boxed class-name results or detaches native strings before retiring their bridge cell.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_object_class_name(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    name: &str,
) -> Result<()> {
    let lookup_kind = eval_class_lookup_kind(name)?;
    let non_object_label = ctx.next_label("eval_object_class_non_object");
    let done_label = ctx.next_label("eval_object_class_done");
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    ensure_eval_context(ctx)?;
    store_eval_object_operand(ctx, object)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_eval_unboxed_not_object(ctx, &non_object_label);
    load_eval_context_to_arg(ctx, 0);
    let object_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, object_arg, EVAL_TEMP_CELL_OFFSET);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 2),
        lookup_kind,
    );
    let out_arg = abi::int_arg_reg_name(ctx.emitter.target, 3);
    abi::emit_temporary_stack_address(ctx.emitter, out_arg, 0);
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_object_class_name");
    abi::emit_call_label(ctx.emitter, &symbol);
    retire_eval_metadata_operand_boxes(ctx, &[(object, EVAL_TEMP_CELL_OFFSET)])?;
    emit_eval_status_check(ctx);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, EVAL_RESULT_VALUE_CELL_OFFSET);
    let boxed_result = inst.result_php_type.codegen_repr() == PhpType::Mixed;
    let parent_boxed = boxed_result && name == "get_parent_class";
    if parent_boxed {
        emit_eval_class_cell_empty_as_false(ctx);
    } else if !boxed_result {
        emit_owned_eval_class_name_string(ctx);
    }
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&non_object_label);
    retire_eval_metadata_operand_boxes(ctx, &[(object, EVAL_TEMP_CELL_OFFSET)])?;
    if parent_boxed {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    } else {
        emit_eval_string_result(ctx, b"");
        if boxed_result {
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
        }
    }

    ctx.emitter.label(&done_label);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    store_if_result(ctx, inst)
}

/// Copies a bridge string payload and releases its owned cell without invalidating the copy.
fn emit_owned_eval_class_name_string(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_eval_unboxed_string_result(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        EVAL_RESULT_VALUE_CELL_OFFSET + 16,
    );
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
}

/// Lowers object/class relation predicates through the eval bridge.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_object_is_a(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    target_class: &str,
    exclude_self: bool,
) -> Result<()> {
    let false_label = ctx.next_label("eval_object_is_a_false");
    let done_label = ctx.next_label("eval_object_is_a_done");
    let has_persistent_context = has_eval_context(ctx);
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    if has_persistent_context {
        ensure_eval_context(ctx)?;
    }
    store_eval_object_operand(ctx, object)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_eval_unboxed_not_object(ctx, &false_label);
    if has_persistent_context {
        load_eval_context_to_arg(ctx, 0);
    } else {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
    }
    let object_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, object_arg, EVAL_TEMP_CELL_OFFSET);
    let (target_label, target_len) = ctx.data.add_string(target_class.as_bytes());
    let target_arg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_symbol_address(ctx.emitter, target_arg, &target_label);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 3),
        target_len as i64,
    );
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 4),
        i64::from(exclude_self),
    );
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_object_is_a");
    abi::emit_call_label(ctx.emitter, &symbol);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&false_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);

    ctx.emitter.label(&done_label);
    retire_eval_metadata_operand_boxes(ctx, &[(object, EVAL_TEMP_CELL_OFFSET)])?;
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    store_if_result(ctx, inst)
}

/// Lowers object/class relation predicates whose target is a runtime string or object cell.
pub(in crate::codegen::lower_inst::builtins) fn lower_eval_object_is_a_dynamic(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    object: ValueId,
    target: ValueId,
    exclude_self: bool,
) -> Result<()> {
    let false_label = ctx.next_label("eval_object_is_a_dynamic_false");
    let invalid_label = ctx.next_label("eval_object_is_a_dynamic_invalid");
    let done_label = ctx.next_label("eval_object_is_a_dynamic_done");
    let has_persistent_context = has_eval_context(ctx);
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    if has_persistent_context {
        ensure_eval_context(ctx)?;
    }
    store_eval_mixed_operand_at(ctx, object, EVAL_TEMP_CELL_OFFSET)?;
    store_eval_mixed_operand_at(ctx, target, EVAL_CODE_PTR_OFFSET)?;
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        EVAL_CODE_PTR_OFFSET,
    );
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_validate_eval_dynamic_instanceof_target(ctx, &invalid_label);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        EVAL_TEMP_CELL_OFFSET,
    );
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_if_eval_unboxed_not_object(ctx, &false_label);
    if has_persistent_context {
        load_eval_context_to_arg(ctx, 0);
    } else {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), 0);
    }
    let object_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, object_arg, EVAL_TEMP_CELL_OFFSET);
    let target_arg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_load_temporary_stack_slot(ctx.emitter, target_arg, EVAL_CODE_PTR_OFFSET);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 3),
        i64::from(exclude_self),
    );
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_object_is_a_dynamic");
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_branch_if_eval_c_int_negative(ctx, &invalid_label);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&false_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&invalid_label);
    retire_eval_metadata_operand_boxes(ctx, &[
        (object, EVAL_TEMP_CELL_OFFSET), (target, EVAL_CODE_PTR_OFFSET),
    ])?;
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    abi::emit_call_label(ctx.emitter, "__rt_instanceof_invalid_target");

    ctx.emitter.label(&done_label);
    retire_eval_metadata_operand_boxes(ctx, &[
        (object, EVAL_TEMP_CELL_OFFSET), (target, EVAL_CODE_PTR_OFFSET),
    ])?;
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES);
    store_if_result(ctx, inst)
}
