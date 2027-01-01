//! Purpose:
//! Converts the value of a boxed `mixed` cell in place before a descriptor invoker binds it to a
//! by-reference `int`, `float`, `string` or `bool` parameter, as PHP's coercive mode does.
//!
//! Called from:
//! - `super::push_invoker_ref_storage_address()`, for boxed caller storage.
//!
//! Key details:
//! - The conversion and its `TypeError` come from `owned_value_args::coerce()`, the by-value path.
//! - The cell keeps its identity, so the caller's array entry sees the converted value.
//! - A value that already has the declared tag is left untouched.
//! - A cell a typed property still holds is never converted: the call raises the `TypeError`.

use crate::codegen_support::runtime_value_tag;

use super::{abi, owned_value_args, scalar_param_args, Arch, DataSection, Emitter, InvokerEmitContext, PhpType};

/// Rewrites the cell addressed by the slot in `storage_reg` when its value is not of the declared
/// scalar type. `storage_reg` still holds the slot address afterwards.
pub(super) fn coerce_boxed_scalar_cell(
    storage_reg: &str,
    target_ty: Option<&PhpType>,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    let Some(target) = target_ty.map(PhpType::codegen_repr) else {
        return;
    };
    if !matches!(target, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool) {
        return;
    }
    let tag = runtime_value_tag(&target);
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    let converted = ctx.next_label("invoker_ref_cell_converted");
    let not_string = ctx.next_label("invoker_ref_cell_not_string");
    let released = ctx.next_label("invoker_ref_cell_released");

    abi::emit_push_reg(emitter, storage_reg);
    abi::emit_load_from_address(emitter, result, storage_reg, 0);
    abi::emit_load_from_address(emitter, scratch, result, 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {scratch}, #{tag}"));             // does the cell already hold the declared type?
            emitter.instruction(&format!("b.eq {converted}"));                  // then it is bound as it is
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {scratch}, {tag}"));              // does the cell already hold the declared type?
            emitter.instruction(&format!("je {converted}"));                    // then it is bound as it is
        }
    }
    // -- a cell a typed property holds keeps its type: PHP refuses the argument instead --
    let free = ctx.next_label("invoker_ref_cell_unconstrained");
    abi::emit_push_reg(emitter, result);
    abi::emit_reg_move(emitter, abi::int_arg_reg_name(emitter.target, 0), storage_reg);
    abi::emit_call_label(emitter, "__rt_property_reference_constrained");
    abi::emit_branch_if_int_result_zero(emitter, &free);
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    scalar_param_args::emit_unconditional_refusal(emitter, ctx, data);
    emitter.label(&free);
    abi::emit_pop_reg(emitter, result);
    abi::emit_load_temporary_stack_slot(emitter, storage_reg, 0);
    // -- convert the borrowed cell like a by-value argument --
    abi::emit_push_reg(emitter, result);
    let (pushed, _) = owned_value_args::coerce(emitter, ctx, data, &PhpType::Mixed, Some(&target));
    abi::emit_push_result_value(emitter, &pushed);
    // -- release the replaced payload --
    abi::emit_load_temporary_stack_slot(emitter, result, 16);
    abi::emit_load_from_address(emitter, scratch, result, 0);
    abi::emit_load_from_address(emitter, result, result, 8);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {scratch}, #1"));                 // is the replaced value a string?
            emitter.instruction(&format!("b.ne {not_string}"));                 // other payloads are objects or inline scalars
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {scratch}, 1"));                  // is the replaced value a string?
            emitter.instruction(&format!("jne {not_string}"));                  // other payloads are objects or inline scalars
        }
    }
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    abi::emit_jump(emitter, &released);
    emitter.label(&not_string);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {scratch}, #6"));                 // a Stringable object converts to a string
            emitter.instruction(&format!("b.ne {released}"));                   // inline scalars own nothing
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {scratch}, 6"));                  // a Stringable object converts to a string
            emitter.instruction(&format!("jne {released}"));                    // inline scalars own nothing
        }
    }
    abi::emit_call_label(emitter, "__rt_decref_object");
    emitter.label(&released);
    // -- publish the converted value in the same cell --
    abi::emit_load_temporary_stack_slot(emitter, result, 16);
    abi::emit_load_temporary_stack_slot(emitter, scratch, 0);
    abi::emit_store_to_address(emitter, scratch, result, 8);
    if target == PhpType::Str {
        abi::emit_load_temporary_stack_slot(emitter, scratch, 8);
        abi::emit_store_to_address(emitter, scratch, result, 16);
    } else {
        abi::emit_store_zero_to_address(emitter, result, 16);
    }
    abi::emit_load_int_immediate(emitter, scratch, i64::from(tag));
    abi::emit_store_to_address(emitter, scratch, result, 0);
    abi::emit_release_temporary_stack(emitter, 32);
    emitter.label(&converted);
    abi::emit_pop_reg(emitter, storage_reg);
}
