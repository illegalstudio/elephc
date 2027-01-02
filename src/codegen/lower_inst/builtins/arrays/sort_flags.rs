//! Purpose:
//! Lowers the `$flags` argument of `sort()`, `rsort()`, `asort()` and `arsort()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays` value-sort lowerings.
//!
//! Key details:
//! - `$flags` is a runtime word, so both paths are emitted: a word PHP treats as
//!   `SORT_REGULAR` takes the flagless sort unchanged.
//! - Any other word sorts a hash by value through the compiled comparator of
//!   `ir_lower`. A list is sorted through a temporary hash whose key order is then applied
//!   to its slots, so every slot layout goes through the same path.

use super::*;

/// The `$flags` values PHP maps to a comparison other than `SORT_REGULAR`, ignoring
/// `SORT_FLAG_CASE`: numeric, string, locale string and natural.
const SPECIAL_FLAGS: [i64; 4] = [1, 2, 5, 6];

/// PHP-level name of the comparator `ir_lower` builds for flagged sorts.
const COMPARATOR: &str = "__elephc_internal_sort_flag_compare";

/// Emits `plain` for a flag word meaning `SORT_REGULAR` and `flagged` for any other.
///
/// Both closures receive the instruction without its `$flags` operand. A call that omits the
/// argument emits `plain` alone.
pub(super) fn lower_value_sort(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    plain: impl FnOnce(&mut FunctionContext<'_>, &Instruction) -> Result<()>,
    flagged: impl FnOnce(&mut FunctionContext<'_>, &Instruction, ValueId) -> Result<()>,
) -> Result<()> {
    let Some(flags) = inst.operands.get(1).copied() else {
        return plain(ctx, inst);
    };
    let mut bare = inst.clone();
    bare.operands.truncate(1);
    let flagged_path = ctx.next_label("sort_flagged");
    let done = ctx.next_label("sort_flags_done");
    resolve_int_operand_to_result(ctx, flags, "sort flags")?;
    // -- pick the flagged sort for every family other than SORT_REGULAR --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("and x9, x0, #-9");                         // drop SORT_FLAG_CASE to get the comparison family
            for value in SPECIAL_FLAGS {
                ctx.emitter.instruction(&format!("cmp x9, #{value}"));          // is this a family other than SORT_REGULAR?
                ctx.emitter.instruction(&format!("b.eq {flagged_path}"));       // sort through the flagged comparator
            }
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, rax");                            // copy the flag word
            ctx.emitter.instruction("and r10, -9");                             // drop SORT_FLAG_CASE to get the comparison family
            for value in SPECIAL_FLAGS {
                ctx.emitter.instruction(&format!("cmp r10, {value}"));          // is this a family other than SORT_REGULAR?
                ctx.emitter.instruction(&format!("je {flagged_path}"));         // sort through the flagged comparator
            }
        }
    }
    // Only one branch may hold its source, so each one leaves its own array rewound.
    ctx.sort_source_rewound = false;
    plain(ctx, &bare)?;
    rewind_unheld_branch(ctx, &bare)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&flagged_path);
    ctx.sort_source_rewound = false;
    flagged(ctx, &bare, flags)?;
    rewind_unheld_branch(ctx, &bare)?;
    ctx.emitter.label(&done);
    ctx.sort_source_rewound = true;
    Ok(())
}

/// Rewinds the sorted array of a branch that released no hold, and so ran no user code.
fn rewind_unheld_branch(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if ctx.sort_source_rewound {
        return Ok(());
    }
    crate::codegen::lower_inst::runtime_functions::emit_receiver_rewind(
        ctx,
        expect_operand(inst, 0)?,
        "__rt_array_cursor_compact",
    )
}

/// Calls the flagged hash value sort on the table already in the first argument register.
pub(super) fn emit_flagged_hash_call(
    ctx: &mut FunctionContext<'_>,
    descending: bool,
    flags: ValueId,
) -> Result<()> {
    emit_comparator_once(ctx)?;
    let flags_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    ctx.load_value_to_reg(flags, flags_reg)?;
    let comparator_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_symbol_address(ctx.emitter, comparator_reg, &function_symbol(COMPARATOR));
    let helper = if descending {
        "__rt_hash_arsort_flagged"
    } else {
        "__rt_hash_asort_flagged"
    };
    // -- relink through the flagged sorter --
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Emits the comparator's body out of line the first time a module needs it.
///
/// It cannot be planned during lowering: the wrapper of a callable `sort` is itself built here.
fn emit_comparator_once(ctx: &mut FunctionContext<'_>) -> Result<()> {
    if ctx.shared.sort_flag_comparator {
        return Ok(());
    }
    ctx.shared.sort_flag_comparator = true;
    let mut module = ctx.shared.take_wrapper_module(ctx.module);
    let function = crate::ir_lower::lower_sort_flag_comparator(&mut module);
    crate::ir::validate_function(&function).map_err(|error| {
        CodegenIrError::invalid_module(format!("sort flag comparator: {error:?}"))
    })?;
    ctx.shared.record_generated_runtime_features(&function);
    let scope = ctx.emitter.begin_out_of_line();
    let emitted = crate::codegen::block_emit::emit_synthetic_function_with_label(
        &module,
        &function,
        &function_symbol(COMPARATOR),
        ctx.emitter,
        ctx.data,
        ctx.shared,
        false,
    );
    // Closed on the error path too: the scope holds the caller's text.
    ctx.emitter.end_out_of_line(scope);
    ctx.shared.recycle_wrapper_module(module);
    emitted
}

/// Sorts the list whose pointer is in the result register, in place, under `$flags`.
///
/// The caller holds the list. The temporary hash is guarded too, so a comparison that throws
/// releases it and leaves the list in its original order.
pub(super) fn emit_flagged_list_sort(
    ctx: &mut FunctionContext<'_>,
    descending: bool,
    flags: ValueId,
) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    // -- view the list as a hash the flagged sorter can relink --
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_reg_move(ctx.emitter, arg0, result);
    abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Int),
        value: Box::new(PhpType::Mixed),
    };
    super::sort_hold::emit_hold_result(ctx, &hash_ty);
    // The guard took its own reference, so drop the one the conversion returned.
    super::sort_hold::emit_load_held(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    super::sort_hold::emit_load_held(ctx);
    abi::emit_reg_move(ctx.emitter, arg0, result);
    emit_flagged_hash_call(ctx, descending, flags)?;
    super::sort_hold::emit_load_held(ctx);
    abi::emit_reg_move(ctx.emitter, arg1, result);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        arg0,
        crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE,
    );
    abi::emit_call_label(ctx.emitter, "__rt_array_permute_by_keys");
    super::sort_hold::emit_release_sort_source(ctx);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}
