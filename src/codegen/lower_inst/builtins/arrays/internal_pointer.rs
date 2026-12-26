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
use crate::types::PhpType;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::Instruction;

use super::super::super::{expect_operand, store_if_result};
use super::boxed_mutation::{prepare_boxed_array_receiver, require_non_null_hash_receiver};
use super::ReceiverPlace;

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
