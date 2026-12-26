//! Purpose:
//! Lowers the typed internal-array-pointer runtime targets (`ArrayPtrNext`/`Prev`/`Reset`/
//! `End`, `ArrayPtrKey`, `ArrayPtrValue`) that back PHP's `key`/`current`/`next`/`prev`/
//! `reset`/`end`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays::lower_array_ptr_*()` through the
//!   typed runtime-function dispatch groups.
//!
//! Key details:
//! - The pointer is keyed by the container, so `key`/`current` only marshal the array.
//! - `next`/`prev`/`reset`/`end` move it, so they first separate the by-reference
//!   receiver from any copy that shares it, exactly like `array_pop`.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::platform::Arch;
use crate::codegen_support::sentinels::NULL_SENTINEL;
use crate::names::SYNTHETIC_PLACE_LOCAL_STEM;
use crate::types::PhpType;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Instruction, ValueId};

use super::super::super::{expect_operand, store_if_result};
use super::boxed_mutation::{prepare_boxed_array_receiver, require_non_null_hash_receiver};
use super::ReceiverPlace;

/// Branches past the split when the receiver is the temporary copy of a place nothing else shares.
///
/// `next($o->items)` moves a temporary read from the place and writes it back, so two owners, the
/// place and the temporary, are what PHP sees as one unshared array: splitting it would rewind a
/// pointer past the end that PHP leaves where it is. The pointer then moves on the shared
/// storage itself. Returns the label to place after the split, for such a temporary only.
fn skip_split_for_place_copy(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
) -> Result<Option<String>> {
    let ty = ctx.value_php_type(array)?.codegen_repr();
    if !matches!(ty, PhpType::Mixed | PhpType::Array(_) | PhpType::AssocArray { .. }) {
        return Ok(None);
    }
    let from_place = ReceiverPlace::resolve(ctx, array)?
        .slot()
        .and_then(|slot| ctx.function.locals.get(slot.as_raw() as usize))
        .and_then(|local| local.name.as_deref())
        .is_some_and(|name| name.starts_with(SYNTHETIC_PLACE_LOCAL_STEM));
    if !from_place {
        return Ok(None);
    }
    let split = ctx.next_label("pointer_place_split");
    let held = ctx.next_label("pointer_place_held");
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(array, result)?;
    let boxed = ty == PhpType::Mixed;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if boxed {
                ctx.emitter.instruction(&format!("cbz x0, {split}"));           // a missing cell takes the ordinary path
                ctx.emitter.instruction("ldr x9, [x0]");                        // tag of the boxed temporary
                ctx.emitter.instruction("sub x9, x9, #4");                      // indexed and assoc arrays are tags 4 and 5
                ctx.emitter.instruction("cmp x9, #1");                          // is it either one?
                ctx.emitter.instruction(&format!("b.hi {split}"));              // anything else raises on the ordinary path
                ctx.emitter.instruction("ldr w11, [x0, #-12]");                 // owners of the boxed cell
                ctx.emitter.instruction("ldr x0, [x0, #8]");                    // payload of the boxed temporary
            }
            abi::emit_load_int_immediate(ctx.emitter, "x9", NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // is this the null-container sentinel?
            ctx.emitter.instruction(&format!("b.eq {split}"));                  // it has no header to inspect
            ctx.emitter.instruction(&format!("cbz x0, {split}"));               // nor has a null pointer
            ctx.emitter.instruction("ldr w9, [x0, #-12]");                      // owners of the array
            if boxed {
                ctx.emitter.instruction("add w9, w9, w11");                     // the place may share the cell or only the payload
                ctx.emitter.instruction("cmp w9, #3");                          // only the place and the temporary?
            } else {
                ctx.emitter.instruction("cmp w9, #2");                          // only the place and the temporary?
            }
            ctx.emitter.instruction(&format!("b.ne {split}"));                  // any other count takes the ordinary path
        }
        Arch::X86_64 => {
            if boxed {
                ctx.emitter.instruction("test rax, rax");                       // a missing cell has nothing to read
                ctx.emitter.instruction(&format!("je {split}"));                // keep the ordinary path
                ctx.emitter.instruction("mov r10, QWORD PTR [rax]");            // tag of the boxed temporary
                ctx.emitter.instruction("sub r10, 4");                          // indexed and assoc arrays are tags 4 and 5
                ctx.emitter.instruction("cmp r10, 1");                          // is it either one?
                ctx.emitter.instruction(&format!("ja {split}"));                // anything else raises on the ordinary path
                ctx.emitter.instruction("mov r11d, DWORD PTR [rax - 12]");      // owners of the boxed cell
                ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");        // payload of the boxed temporary
            }
            abi::emit_load_int_immediate(ctx.emitter, "r10", NULL_SENTINEL);
            ctx.emitter.instruction("cmp rax, r10");                            // is this the null-container sentinel?
            ctx.emitter.instruction(&format!("je {split}"));                    // it has no header to inspect
            ctx.emitter.instruction("test rax, rax");                           // a null pointer has none either
            ctx.emitter.instruction(&format!("je {split}"));                    // keep the ordinary path
            if boxed {
                ctx.emitter.instruction("add r11d, DWORD PTR [rax - 12]");      // the place may share the cell or only the payload
                ctx.emitter.instruction("cmp r11d, 3");                         // only the place and the temporary?
            } else {
                ctx.emitter.instruction("cmp DWORD PTR [rax - 12], 2");         // only the place and the temporary?
            }
            ctx.emitter.instruction(&format!("jne {split}"));                   // any other count takes the ordinary path
        }
    }
    // A copy linked to this array by an earlier layout change still counts as shared.
    abi::emit_call_label(ctx.emitter, "__rt_array_cursor_leave");
    abi::emit_jump(ctx.emitter, &held);
    ctx.emitter.label(&split);
    Ok(Some(held))
}

/// Lowers `next`/`prev`/`reset`/`end`: separate the receiver, move its pointer with the
/// `__rt_array_ptr_seek` mode, then box the value it landed on.
pub(super) fn lower_array_ptr_seek(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    mode: i64,
    name: &str,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let array = expect_operand(inst, 0)?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    // -- separate the receiver from the copies that share it --
    let held_by_place = skip_split_for_place_copy(ctx, array)?;
    match ctx.value_php_type(array)?.codegen_repr() {
        PhpType::Mixed => {
            prepare_boxed_array_receiver(ctx, array, name)?;
            ctx.load_value_to_reg(array, arg0)?;
            abi::emit_call_label(ctx.emitter, "__rt_array_ptr_unshare");
        }
        PhpType::AssocArray { .. } => {
            require_non_null_hash_receiver(ctx, array, name)?;
            let receiver = ReceiverPlace::resolve(ctx, array)?;
            receiver.require_writable(name)?;
            receiver.prepare_consuming_storeback(ctx, array)?;
            super::sort_dispatch::ensure_unique_hash_sort_source(ctx, array)?;
            receiver.store_back_after_consuming_split(ctx, array)?;
        }
        PhpType::Array(_) => {
            let receiver = ReceiverPlace::resolve(ctx, array)?;
            let unique = receiver.prepare_ref_cell_consuming_split(ctx, array)?;
            super::sort_dispatch::ensure_unique_sort_source(ctx, array)?;
            receiver.store_back_after_consuming_split(ctx, array)?;
            if let Some(label) = unique {
                ctx.emitter.label(&label);
            }
        }
        // A branch copy where the local is statically `null`: PHP throws there.
        PhpType::Void | PhpType::Never => {
            crate::codegen::lower_inst::exceptions::emit_type_error(
                ctx,
                &format!("{name}(): Argument #1 ($array) must be of type array, null given"),
            );
            return Ok(());
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "{name} for PHP type {other:?}"
            )))
        }
    }
    if let Some(label) = held_by_place {
        ctx.emitter.label(&label);
    }
    ctx.load_value_to_reg(array, arg0)?;
    abi::emit_load_int_immediate(ctx.emitter, arg1, mode);
    abi::emit_call_label(ctx.emitter, "__rt_array_ptr_seek");
    ctx.load_value_to_reg(array, arg0)?;
    abi::emit_call_label(ctx.emitter, "__rt_array_ptr_value");
    store_if_result(ctx, inst)
}

/// Lowers `ArrayPtrKey`: `(container) -> boxed Mixed key`.
///
/// An out-of-range cursor boxes canonical null inside the helper, which is exactly what
/// PHP's `key()` returns once the internal pointer has run off either end.
pub(super) fn lower_array_ptr_key(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_array_ptr_read(ctx, inst, "array_ptr_key", "__rt_array_ptr_key")
}

/// Lowers `ArrayPtrValue`: `(container) -> boxed Mixed value`.
///
/// An out-of-range cursor boxes `false` inside the helper, matching PHP's return value
/// for `current()` and for a `next`/`prev`/`reset`/`end` that ran out of elements.
pub(super) fn lower_array_ptr_value(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_array_ptr_read(ctx, inst, "array_ptr_value", "__rt_array_ptr_value")
}

/// Marshals the container and calls one of the two boxing read helpers.
fn lower_array_ptr_read(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    symbol: &str,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let container = expect_operand(inst, 0)?;
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(container, arg0)?;
    abi::emit_call_label(ctx.emitter, symbol);
    store_if_result(ctx, inst)
}
