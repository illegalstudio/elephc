//! Purpose:
//! Lowers basic associative-array hash allocation, length reads, lookups, and writes
//! for the Phase 04 EIR backend.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Hash writes may copy-on-write or grow the table, so the returned pointer is written back
//!   to the source SSA slot and to the place the receiver was READ from (`ReceiverPlace`): a
//!   plain frame slot for a local, the reference cell for a by-reference parameter.
//! - `HashGetForWrite` is a lookup that also WRITES: it separates the container the
//!   matching entry holds and republishes it into that entry's value slot, whose
//!   address comes from `__rt_hash_get`'s entry-address output (issue #580).
//! - Value reads dereference boxed invoker markers retained by variadic array promotion.
//! - `DescriptorArgSet` / `DescriptorArgKeyExists` share every one of those mechanics with
//!   `HashSet` / `array_key_exists` and differ in exactly one place: the key is materialized
//!   WITHOUT `__rt_hash_normalize_key`. A descriptor argument container keys parameter NAMES,
//!   where `"12"` means `$12`, not position 12. Ordinary array writes keep PHP normalization.

use crate::codegen::{
    abi, emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed,
    REFERENCE_CELL_VALUE_TAG,
};
use crate::codegen::callable_invoker_args::{
    ARRAY_GLOBAL_REF_CELL_TAG, ARRAY_LOCAL_REF_CELL_TAG, INVOKER_ARG_REF_CELL_TAG,
};
use crate::codegen::platform::Arch;
use crate::ir::{Immediate, Instruction, ValueId};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::receiver_place::ReceiverPlace;
use super::{
    emit_mixed_string_for_persistent_store, expect_operand, load_value_to_first_int_arg,
    store_if_result,
};
use crate::codegen::{CodegenIrError, Result};

/// Lowers associative-array allocation through the shared runtime constructor.
pub(super) fn lower_hash_new(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let capacity = (expect_capacity(inst)? * 2).max(16);
    let value_tag = hash_value_type_tag(&inst.result_php_type)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", capacity as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x1", value_tag);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", capacity as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", value_tag);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_new");
    store_if_result(ctx, inst)
}

/// Lowers an associative-array length read by loading the hash count header.
pub(super) fn lower_hash_len(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    require_hash(ctx.load_value_to_result(hash)?, inst)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let null_label = ctx.next_label("hash_len_null");
    let done_label = ctx.next_label("hash_len_done");
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        result_reg,
        scratch_reg,
        &null_label,
    );
    abi::emit_load_from_address(ctx.emitter, result_reg, result_reg, 0);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    super::exceptions::emit_error(
        ctx,
        "Only arrays and Traversables can be unpacked, null given",
    );
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers associative-array widening to boxed Mixed entry payloads.
///
/// Null and in-band null-container-sentinel inputs (missed hash reads that a
/// branch merge forwards, issue #549) pass through unconverted so the
/// helper's entry iteration never dereferences the sentinel (issue #533
/// convention).
pub(super) fn lower_hash_to_mixed(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expects exactly one operand",
            inst.op.name()
        )));
    }
    let hash = expect_operand(inst, 0)?;
    require_hash(ctx.value_php_type(hash)?.codegen_repr(), inst)?;
    require_hash_to_mixed_result(&inst.result_php_type.codegen_repr(), inst)?;
    let helper = "__rt_hash_to_mixed";
    let done = ctx.next_label("hash_to_mixed_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(hash, "x0")?;
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // null containers have no entries to box
            abi::emit_load_int_immediate(ctx.emitter, "x9", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // does the hash carry the in-band null-container sentinel?
            ctx.emitter.instruction(&format!("b.eq {}", done));                 // missed-read sentinels pass through unconverted
            abi::emit_call_label(ctx.emitter, helper);
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(hash, "rdi")?;
            ctx.emitter.instruction("mov rax, rdi");                            // default to passing null/sentinel containers through unconverted
            ctx.emitter.instruction("test rdi, rdi");                           // null containers have no entries to box
            ctx.emitter.instruction(&format!("je {}", done));                   // keep the null container as the passthrough result
            abi::emit_load_int_immediate(ctx.emitter, "r10", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp rdi, r10");                            // does the hash carry the in-band null-container sentinel?
            ctx.emitter.instruction(&format!("je {}", done));                   // missed-read sentinels pass through unconverted
            abi::emit_call_label(ctx.emitter, helper);
        }
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers an associative-array lookup with PHP null-sentinel fallback on misses.
pub(super) fn lower_hash_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    warn_on_missing: bool,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let value_ty = assoc_value_type(&ctx.value_php_type(hash)?, inst)?;
    require_hash_get_result(&value_ty, inst)?;
    let result_ty = inst.result_php_type.codegen_repr();
    if result_ty == PhpType::Mixed && value_ty != PhpType::Mixed {
        // The shared getter boxes typed hash hits and keeps a missing key as null.
        return super::arrays::lower_array_get_runtime_mixed(
            ctx, inst, hash, key, warn_on_missing, false,
        );
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            lower_hash_get_aarch64(
                ctx,
                inst,
                hash,
                key,
                &value_ty,
                &result_ty,
                warn_on_missing,
                false,
                false,
            )
        }
        Arch::X86_64 => {
            lower_hash_get_x86_64(
                ctx,
                inst,
                hash,
                key,
                &value_ty,
                &result_ty,
                warn_on_missing,
                false,
                false,
            )
        }
    }
}

/// Lowers `HashGetForWrite`: the same lookup as `hash_get`, missing-key warning and
/// null-container sentinel fallback included, but the found element is copy-on-write separated
/// in place and returned without a caller reference.
///
/// This is the hash-receiver counterpart of `arrays::lower_array_get_for_write`, and it exists
/// for the same reason (issue #580): a by-reference `foreach` mutates the container it iterates,
/// `iter_start` reaches that through the ensure-unique helpers, and the plain `hash_get` read
/// hands the loop the parent's container PLUS a reference of its own — refcount 2, so the loop
/// copied, wrote into the copy and dropped it.
///
/// The two receiver kinds differ only in how the element slot is addressed. An indexed receiver
/// computes it with pointer arithmetic; a hash entry has to be probed for, so the address comes
/// from `__rt_hash_get`'s entry-address output (`x4` / `r8`), which the probe already builds.
/// Everything downstream is identical: split the container the slot holds, store the unique
/// pointer straight back into that slot, hand the result out BORROWED — the entry owns it.
/// Boxed `Mixed` entries instead retain their owning cell for the nested-write path, which later
/// republishes replacements into the matching entry.
pub(super) fn lower_hash_get_for_write(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let value_ty = assoc_value_type(&ctx.value_php_type(hash)?, inst)?;
    require_hash_get_result(&value_ty, inst)?;
    let result_ty = inst.result_php_type.codegen_repr();
    let key_already_diagnosed = matches!(inst.immediate, Some(Immediate::Bool(true)));
    if matches!(result_ty, PhpType::Mixed) {
        return match ctx.emitter.target.arch {
            Arch::AArch64 => lower_hash_get_aarch64(
                ctx,
                inst,
                hash,
                key,
                &value_ty,
                &result_ty,
                true,
                true,
                key_already_diagnosed,
            ),
            Arch::X86_64 => lower_hash_get_x86_64(
                ctx,
                inst,
                hash,
                key,
                &value_ty,
                &result_ty,
                true,
                true,
                key_already_diagnosed,
            ),
        };
    }
    let helper = super::arrays::array_get_for_write_cow_helper(&value_ty).ok_or_else(|| {
        CodegenIrError::unsupported(format!("hash_get_for_write value PHP type {:?}", value_ty))
    })?;
    super::arrays::separate_get_for_write_receiver(ctx, hash, "__rt_hash_ensure_unique")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_hash_get_for_write_aarch64(ctx, inst, hash, key, &result_ty, helper, key_already_diagnosed),
        Arch::X86_64 => lower_hash_get_for_write_x86_64(ctx, inst, hash, key, &result_ty, helper, key_already_diagnosed),
    }
}

/// Lowers the copy-on-write hash element fetch for AArch64 targets.
///
/// `__rt_hash_get` leaves the matching entry address in `x4` (0 on a miss), so the split works
/// straight on the entry's value slot at `+24`. The slot address is spilled across the helper
/// call because `x4` is caller-saved. The unconditional store back is what keeps the refcounts
/// balanced: the ensure-unique helpers drop one reference from a shared original, and the entry
/// is exactly the owner giving that reference up in exchange for the fresh clone.
fn lower_hash_get_for_write_aarch64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash: ValueId,
    key: ValueId,
    result_ty: &PhpType,
    helper: &str,
    key_already_diagnosed: bool,
) -> Result<()> {
    if key_already_diagnosed {
        materialize_hash_key_aarch64_after_first(ctx, key)?;
    } else {
        materialize_hash_key_aarch64(ctx, key)?;
    }
    ctx.load_value_to_reg(hash, "x0")?;
    let miss = ctx.next_label("hash_get_fw_miss");
    let null_receiver = ctx.next_label("hash_get_fw_null_recv");
    let fallback = ctx.next_label("hash_get_fw_fallback");
    let done = ctx.next_label("hash_get_fw_done");
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        "x0",
        "x9",
        &null_receiver,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction(&format!("cbz x0, {}", miss));                      // branch to the null fallback when the associative lookup misses
    ctx.emitter.instruction("add x4, x4, #24");                                 // address the matching entry's value slot
    abi::emit_push_reg(ctx.emitter, "x4");                                       // preserve the entry value-slot address across the copy-on-write helper call
    abi::emit_load_from_address(ctx.emitter, "x0", "x4", 0);
    abi::emit_call_label(ctx.emitter, helper);
    abi::emit_pop_reg(ctx.emitter, "x4");                                        // restore the entry value-slot address after the copy-on-write helper call
    abi::emit_store_to_address(ctx.emitter, "x0", "x4", 0);
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the miss fallback after separating the hash element
    ctx.emitter.label(&miss);
    emit_undefined_hash_key_warning_aarch64(ctx, key)?;
    abi::emit_jump(ctx.emitter, &fallback);
    ctx.emitter.label(&null_receiver);
    super::arrays::emit_array_offset_on_null_warning(ctx);
    ctx.emitter.label(&fallback);
    emit_hash_get_miss(ctx, result_ty, false);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers the copy-on-write hash element fetch for x86_64 targets. Mirrors the AArch64 shape,
/// reading the matching entry address from `__rt_hash_get`'s `r8` output.
fn lower_hash_get_for_write_x86_64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash: ValueId,
    key: ValueId,
    result_ty: &PhpType,
    helper: &str,
    key_already_diagnosed: bool,
) -> Result<()> {
    if key_already_diagnosed {
        materialize_hash_key_x86_64_after_first(ctx, key)?;
    } else {
        materialize_hash_key_x86_64(ctx, key)?;
    }
    ctx.load_value_to_reg(hash, "rdi")?;
    let miss = ctx.next_label("hash_get_fw_miss");
    let null_receiver = ctx.next_label("hash_get_fw_null_recv");
    let fallback = ctx.next_label("hash_get_fw_fallback");
    let done = ctx.next_label("hash_get_fw_done");
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        "rdi",
        "r9",
        &null_receiver,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction("test rax, rax");                                   // check whether the associative lookup found a matching key
    ctx.emitter.instruction(&format!("jz {}", miss));                           // branch to the null fallback when the associative lookup misses
    ctx.emitter.instruction("add r8, 24");                                      // address the matching entry's value slot
    abi::emit_push_reg(ctx.emitter, "r8");                                       // preserve the entry value-slot address across the copy-on-write helper call
    abi::emit_load_from_address(ctx.emitter, "rdi", "r8", 0);
    abi::emit_call_label(ctx.emitter, helper);
    abi::emit_pop_reg(ctx.emitter, "r8");                                        // restore the entry value-slot address after the copy-on-write helper call
    abi::emit_store_to_address(ctx.emitter, "rax", "r8", 0);
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the miss fallback after separating the hash element
    ctx.emitter.label(&miss);
    emit_undefined_hash_key_warning_x86_64(ctx, key)?;
    abi::emit_jump(ctx.emitter, &fallback);
    ctx.emitter.label(&null_receiver);
    super::arrays::emit_array_offset_on_null_warning(ctx);
    ctx.emitter.label(&fallback);
    emit_hash_get_miss(ctx, result_ty, false);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers an associative-array insert/update through the shared hash runtime helper.
pub(super) fn lower_hash_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_hash_set_with_replacement(ctx, inst, false)
}

/// Lowers an associative-array insert that detaches an existing reference binding.
pub(super) fn lower_hash_set_value(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    lower_hash_set_with_replacement(ctx, inst, true)
}

/// Shared `HashSet`/`HashSetValue` lowering; `replace_binding` selects the runtime helper.
fn lower_hash_set_with_replacement(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    replace_binding: bool,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    let hash_ty = ctx.value_php_type(hash)?;
    require_hash(hash_ty.clone(), inst)?;
    let storage_value_ty = assoc_value_type(&hash_ty, inst)?;
    let value_ty = require_supported_hash_value(
        hash_payload_value_type(ctx, value, &ctx.value_php_type(value)?, &storage_value_ty)?,
        &storage_value_ty,
        inst,
    )?;
    let normalization = if matches!(inst.immediate, Some(Immediate::Bool(true))) {
        HashKeyNormalization::PhpAlreadyDiagnosed
    } else {
        HashKeyNormalization::Php
    };
    if let Some(property) = super::objects::in_place_property_container(ctx, hash)? {
        // The property lent its own separated table: nothing is retained for the helper, and
        // only a relocated table is published back.
        let reload = hash_key_materialization_may_run_user_code(ctx, key)?.then_some(&property);
        match ctx.emitter.target.arch {
            Arch::AArch64 => lower_hash_set_aarch64_reloading(ctx, hash, key, value, &value_ty, &storage_value_ty, normalization, reload, replace_binding)?,
            Arch::X86_64 => lower_hash_set_x86_64_reloading(ctx, hash, key, value, &value_ty, &storage_value_ty, normalization, reload, replace_binding)?,
        }
        return property.publish_relocated(ctx, hash);
    }
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    let in_place = in_place_property_write(ctx, inst, &receiver)?;
    if in_place.is_none() {
        receiver.prepare_consuming_storeback(ctx, hash)?;
    }
    if in_place == Some(InPlaceProperty::RoundTrip) {
        ctx.load_value_to_reg(hash, abi::int_result_reg(ctx.emitter))?;
        abi::emit_incref_if_refcounted(ctx.emitter, &hash_ty.codegen_repr());
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 if replace_binding => lower_hash_set_aarch64_replacing(ctx, hash, key, value, &value_ty, &storage_value_ty, normalization)?,
        Arch::X86_64 if replace_binding => lower_hash_set_x86_64_replacing(ctx, hash, key, value, &value_ty, &storage_value_ty, normalization)?,
        Arch::AArch64 => lower_hash_set_aarch64_with(ctx, hash, key, value, &value_ty, &storage_value_ty, normalization)?,
        Arch::X86_64 => lower_hash_set_x86_64_with(ctx, hash, key, value, &value_ty, &storage_value_ty, normalization)?,
    }
    ctx.store_result_value(hash)?;
    match (in_place, &receiver) {
        (Some(InPlaceProperty::Direct), ReceiverPlace::Property { object, slot }) => {
            super::objects::store_in_place_container_property_owner(ctx, *object, slot, hash)?;
        }
        (Some(InPlaceProperty::RoundTrip), _) => {
            receiver.store_back_value(ctx, hash)?;
            ctx.load_value_to_reg(hash, abi::int_result_reg(ctx.emitter))?;
            abi::emit_decref_if_refcounted(ctx.emitter, &hash_ty.codegen_repr());
        }
        _ => receiver.store_back_container_writeback(ctx, hash)?,
    }
    ctx.writeback_global_array_source(hash)?;
    Ok(())
}

/// Classifies an in-place property write, or `None` for an ordinary `HashSet`.
///
/// `$this->p[$k] = $v` used to retain the property's container before writing into it, so the
/// write always saw two owners and copied the whole table -- once per element written, which
/// made a loop filling a property quadratic. The lowering now hands over the borrowed read and
/// marks the instruction, and the property's own reference is the one the mutation consumes,
/// exactly as for a local variable.
fn in_place_property_write(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
    receiver: &ReceiverPlace,
) -> Result<Option<InPlaceProperty>> {
    if !matches!(inst.immediate, Some(Immediate::InPlacePropertyWrite)) {
        return Ok(None);
    }
    let ReceiverPlace::Property { slot, .. } = receiver else {
        return Err(CodegenIrError::unsupported(
            "in-place property hash_set whose receiver is not a declared property".to_string(),
        ));
    };
    if !slot.holds_container_directly() || super::builtins::has_eval_context(ctx) {
        return Ok(Some(InPlaceProperty::RoundTrip));
    }
    Ok(Some(InPlaceProperty::Direct))
}

/// Lowers `HashEntrySetReference`: binds one hash entry to a live managed reference cell.
///
/// The entry may already belong to another reference set, so the write must DETACH it instead
/// of writing through its cell. `__rt_hash_set_value` is the bucket-replacing sibling that
/// performs that detachment, keeps an existing key's insertion position, and inserts a missing
/// key at the end. The caller's cell is retained for the table before the helper stores it.
pub(super) fn lower_hash_reference_set(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let cell = expect_operand(inst, 2)?;
    require_hash(ctx.value_php_type(hash)?, inst)?;
    if let Some(property) = super::objects::in_place_property_container(ctx, hash)? {
        // The property lent its own separated table, so only a relocated table is published back.
        let reload = hash_key_materialization_may_run_user_code(ctx, key)?.then_some(&property);
        match ctx.emitter.target.arch {
            Arch::AArch64 => lower_hash_reference_set_aarch64(ctx, hash, key, cell, reload)?,
            Arch::X86_64 => lower_hash_reference_set_x86_64(ctx, hash, key, cell, reload)?,
        }
        return property.publish_relocated(ctx, hash);
    }
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    receiver.prepare_consuming_storeback(ctx, hash)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_hash_reference_set_aarch64(ctx, hash, key, cell, None)?,
        Arch::X86_64 => lower_hash_reference_set_x86_64(ctx, hash, key, cell, None)?,
    }
    // Growth and copy-on-write can relocate the table, so the operand SSA carries the pointer
    // the helper returned and the receiver republishes it.
    ctx.store_result_value(hash)?;
    receiver.store_back_container_writeback(ctx, hash)?;
    ctx.writeback_global_array_source(hash)?;
    Ok(())
}

/// Emits the AArch64 reference-entry write through `__rt_hash_set_value`.
fn lower_hash_reference_set_aarch64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    cell: ValueId,
    reload: Option<&super::objects::InPlacePropertyContainer>,
) -> Result<()> {
    // Snapshot the borrowed cell and the table before key materialization can run a warning
    // handler. Their SSA homes may be caller-saved, and the key helpers and `__rt_incref`
    // clobber those registers.
    abi::emit_reserve_temporary_stack(ctx.emitter, 32);
    ctx.load_value_to_reg(cell, "x0")?;
    abi::emit_store_to_sp(ctx.emitter, "x0", 0);
    ctx.load_value_to_reg(hash, "x0")?;
    abi::emit_store_to_sp(ctx.emitter, "x0", 8);
    materialize_hash_key_aarch64(ctx, key)?;
    // The key pair is pushed below the reserved snapshot area, so the saved cell and table
    // move up by one 16-byte slot until the pair is popped.
    abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
    if let Some(property) = reload {
        property.reload(ctx, hash)?;
        // The reload replaced the property's table pointer in the hash operand.
        ctx.load_value_to_reg(hash, "x0")?;
        abi::emit_store_to_sp(ctx.emitter, "x0", 24);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_load_temporary_stack_slot(ctx.emitter, "x3", 16);
    abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 24);
    abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
    abi::emit_load_int_immediate(ctx.emitter, "x4", 0);
    abi::emit_load_int_immediate(ctx.emitter, "x5", REFERENCE_CELL_VALUE_TAG as i64);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    abi::emit_call_label(ctx.emitter, "__rt_hash_set_value");
    Ok(())
}

/// Emits the x86_64 reference-entry write through `__rt_hash_set_value`.
fn lower_hash_reference_set_x86_64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    cell: ValueId,
    reload: Option<&super::objects::InPlacePropertyContainer>,
) -> Result<()> {
    // Snapshot the borrowed cell and the table before key materialization can run a warning
    // handler. Their SSA homes may be caller-saved, and the key helpers and `__rt_incref`
    // clobber those registers.
    abi::emit_reserve_temporary_stack(ctx.emitter, 32);
    ctx.load_value_to_reg(cell, "rax")?;
    abi::emit_store_to_sp(ctx.emitter, "rax", 0);
    ctx.load_value_to_reg(hash, "rdi")?;
    abi::emit_store_to_sp(ctx.emitter, "rdi", 8);
    materialize_hash_key_x86_64(ctx, key)?;
    // The key pair is pushed below the reserved snapshot area, so the saved cell and table
    // move up by one 16-byte slot until the pair is popped.
    abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
    if let Some(property) = reload {
        property.reload(ctx, hash)?;
        // The reload replaced the property's table pointer in the hash operand.
        ctx.load_value_to_reg(hash, "rdi")?;
        abi::emit_store_to_sp(ctx.emitter, "rdi", 24);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 16);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_load_temporary_stack_slot(ctx.emitter, "rcx", 16);
    abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 24);
    abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
    abi::emit_load_int_immediate(ctx.emitter, "r8", 0);
    abi::emit_load_int_immediate(ctx.emitter, "r9", REFERENCE_CELL_VALUE_TAG as i64);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    abi::emit_call_label(ctx.emitter, "__rt_hash_set_value");
    Ok(())
}

/// Returns whether materializing `key` as a hash key can run user code.
///
/// A raw integer and a string normalize silently. A float, a nullable scalar or a boxed value
/// can report a conversion diagnostic, and a warning handler may then replace the container the
/// write was about to use.
fn hash_key_materialization_may_run_user_code(
    ctx: &FunctionContext<'_>,
    key: ValueId,
) -> Result<bool> {
    let key_ty = ctx.value_php_type(key)?.codegen_repr();
    if matches!(key_ty, PhpType::Int | PhpType::Bool | PhpType::Str) {
        return Ok(false);
    }
    // Checked integer arithmetic reports a boxed PHP type while carrying a raw integer.
    let raw_integer = ctx.value_ir_type(key)? == crate::ir::IrType::I64
        && matches!(key_ty, PhpType::Mixed | PhpType::Union(_));
    Ok(!raw_integer)
}

/// Whether a hash key goes through PHP's numeric-string normalization.
///
/// `Php` is every ordinary array and hash write. `RawString` exists only for descriptor
/// argument containers, whose string keys are parameter names rather than PHP array keys.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HashKeyNormalization {
    /// `__rt_hash_normalize_key` decides: a numeric string becomes an integer key.
    Php,
    /// Normalize again without repeating a float diagnostic already emitted by this access.
    PhpAlreadyDiagnosed,
    /// A string key stays a string key, byte for byte.
    RawString,
}

/// Lowers a descriptor-invoker argument write, keeping numeric-string keys as names.
///
/// Identical to [`lower_hash_set`] apart from the key materialization, write-back included:
/// `__rt_hash_set` persists a newly inserted string key and may grow the table, so the pointer
/// it returns is stored back into the receiver's SSA slot AND into the frame slot the container
/// was published in. A descriptor container is read through that published slot on every
/// insertion, so a grown table that was not written back would be lost.
pub(super) fn lower_descriptor_arg_set(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    let hash_ty = ctx.value_php_type(hash)?;
    require_hash(hash_ty.clone(), inst)?;
    let storage_value_ty = assoc_value_type(&hash_ty, inst)?;
    let value_ty = require_supported_hash_value(
        hash_payload_value_type(ctx, value, &ctx.value_php_type(value)?, &storage_value_ty)?,
        &storage_value_ty,
        inst,
    )?;
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    receiver.prepare_consuming_storeback(ctx, hash)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_hash_set_aarch64_with(
            ctx, hash, key, value, &value_ty, &storage_value_ty, HashKeyNormalization::RawString,
        )?,
        Arch::X86_64 => lower_hash_set_x86_64_with(
            ctx, hash, key, value, &value_ty, &storage_value_ty, HashKeyNormalization::RawString,
        )?,
    }
    ctx.store_result_value(hash)?;
    receiver.store_back_container_writeback(ctx, hash)?;
    ctx.writeback_global_array_source(hash)?;
    Ok(())
}

/// Lowers a raw `array_key_exists` probe over a descriptor-invoker argument container.
///
/// The probe must read the same key space [`lower_descriptor_arg_set`] writes, otherwise a
/// duplicate-name guard would report the NAME `"12"` absent from a container that carries it,
/// because the probe normalized it to the integer key 12.
pub(super) fn lower_descriptor_arg_key_exists(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    require_hash(ctx.value_php_type(hash)?, inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            materialize_hash_key_aarch64_with(ctx, key, HashKeyNormalization::RawString)?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            ctx.load_value_to_reg(hash, "x0")?;
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_call_label(ctx.emitter, "__rt_hash_get");
        }
        Arch::X86_64 => {
            materialize_hash_key_x86_64_with(ctx, key, HashKeyNormalization::RawString)?;
            abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.load_value_to_reg(hash, "rdi")?;
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_call_label(ctx.emitter, "__rt_hash_get");
        }
    }
    // `__rt_hash_get` returns the found flag in the integer result register, which is exactly
    // the Bool this op produces. The borrowed payload registers are deliberately discarded.
    store_if_result(ctx, inst)
}

/// Lowers PHP's duplicate-name refusal, naming the key the caller actually supplied.
///
/// The name is a run-time value, so the message is composed by
/// `__rt_throw_named_parameter_overwrite`, the helper the callable invoker's prevalidation walk
/// already calls. It publishes `_exc_value` and tail-jumps to `__rt_throw_current`, which is the
/// same unwinder `Terminator::Throw` enters: the `Error` is catchable in this very frame, and
/// `__rt_exception_cleanup_frames` retires the descriptor's published owner records on the way.
///
/// The key is materialized through the descriptor key space, so a numeric-looking NAME reaches
/// the message unchanged. Only the string arm is reachable, because the duplicate guard sits on
/// the named branch of the unpack walk, and there a string key leaves the pointer in the key_lo
/// register and the byte length in key_hi.
pub(super) fn lower_throw_named_parameter_overwrite(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let key = expect_operand(inst, 0)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            materialize_hash_key_aarch64_with(ctx, key, HashKeyNormalization::RawString)?;
            ctx.emitter.instruction("mov x0, x1");                              // key_lo is the parameter-name pointer
            ctx.emitter.instruction("mov x1, x2");                              // key_hi is its byte length
            abi::emit_call_label(ctx.emitter, "__rt_throw_named_parameter_overwrite");
        }
        Arch::X86_64 => {
            materialize_hash_key_x86_64_with(ctx, key, HashKeyNormalization::RawString)?;
            ctx.emitter.instruction("mov rdi, rsi");                            // key_lo is the parameter-name pointer
            ctx.emitter.instruction("mov rsi, rdx");                            // key_hi is its byte length
            abi::emit_call_label(ctx.emitter, "__rt_throw_named_parameter_overwrite");
        }
    }
    Ok(())
}

/// Lowers `unset($hash[$key])` for associative arrays through the shared hash-unset helper.
///
/// Publishes a unique table before the removal can invoke a throwing or reentrant destructor.
/// The runtime's returned pointer must not be written back after such a callback: PHP may have
/// replaced the receiver meanwhile. A missing key remains a runtime no-op.
pub(super) fn lower_hash_unset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let hash_ty = ctx.value_php_type(hash)?;
    require_hash(hash_ty.clone(), inst)?;
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    receiver.prepare_consuming_storeback(ctx, hash)?;
    ctx.load_value_to_reg(hash, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_ensure_unique");
    ctx.store_result_value(hash)?;
    receiver.store_back_container_writeback(ctx, hash)?;
    ctx.writeback_global_array_source(hash)?;
    if matches!(ctx.value_php_type(key)?.codegen_repr(), PhpType::Float | PhpType::Mixed) {
        ctx.load_value_to_result(hash)?;
        super::offset_unset::lower_array_unset_with_key_diagnostics(ctx, key)?;
        return store_unset_result(ctx, inst);
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            materialize_hash_key_aarch64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            ctx.load_value_to_reg(hash, "x0")?;
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_call_label(ctx.emitter, "__rt_hash_unset");
        }
        Arch::X86_64 => {
            materialize_hash_key_x86_64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.load_value_to_reg(hash, "rdi")?;
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_call_label(ctx.emitter, "__rt_hash_unset");
        }
    }
    store_unset_result(ctx, inst)
}

/// Stores the runtime collection flag (a removed value that may own a graph) while leaving the
/// legacy hash-pointer result unused.
pub(super) fn store_unset_result(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.result.is_none() { return Ok(()); }
    // -- materialize the boolean result returned alongside the retired table pointer --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // a removed value that may own a graph reports one
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdx");                            // consume the per-call flag before any later helper can clobber it
        }
    }
    super::store_if_result(ctx, inst)
}

/// Lowers `$hash[] = $value` runtime fallback appends for associative arrays.
pub(super) fn lower_hash_append(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let value = expect_operand(inst, 1)?;
    if let Some(property) = super::objects::in_place_property_container(ctx, hash)? {
        // Same in-place contract as `lower_hash_set`: no helper owner, publish-only write-back.
        append_one_value_to_hash(ctx, hash, value, inst, &ReceiverPlace::Opaque, false)?;
        return property.publish_relocated(ctx, hash);
    }
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    append_one_value_to_hash(ctx, hash, value, inst, &receiver, false)?;
    ctx.store_result_value(hash)?;
    receiver.store_back_container_writeback(ctx, hash)?;
    ctx.writeback_global_array_source(hash)?;
    Ok(())
}

/// Appends one value at PHP's next automatic integer key: the `$hash[] = $value` primitive,
/// without the receiver bookkeeping around it.
///
/// Shared with `array_push()` so both forms retain PHP append history and target parity.
/// The receiver owner is prepared only after checking the next key, so an exhausted index
/// cannot leak a reference. The caller publishes each result before inserting the next value.
pub(super) fn append_one_value_to_hash(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    value: ValueId,
    inst: &Instruction,
    receiver: &ReceiverPlace,
    repeated: bool,
) -> Result<()> {
    let hash_ty = ctx.value_php_type(hash)?;
    require_hash(hash_ty.clone(), inst)?;
    let storage_value_ty = assoc_value_type(&hash_ty, inst)?;
    let value_ty = require_supported_hash_value(
        hash_payload_value_type(ctx, value, &ctx.value_php_type(value)?, &storage_value_ty)?,
        &storage_value_ty,
        inst,
    )?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_hash_append_aarch64(ctx, hash, value, &value_ty, &storage_value_ty, receiver, repeated),
        Arch::X86_64 => lower_hash_append_x86_64(ctx, hash, value, &value_ty, &storage_value_ty, receiver, repeated),
    }
}

/// Lowers associative+associative array union through the shared hash helper.
pub(super) fn lower_hash_union(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let left = expect_operand(inst, 0)?;
    let right = expect_operand(inst, 1)?;
    require_hash(ctx.value_php_type(left)?, inst)?;
    require_hash(ctx.value_php_type(right)?, inst)?;
    let result_value_ty = require_hash_union_result(&inst.result_php_type.codegen_repr(), inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(left, "x0")?;
            ctx.load_value_to_reg(right, "x1")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(left, "rdi")?;
            ctx.load_value_to_reg(right, "rsi")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_union");
    convert_hash_union_result_to_mixed_if_needed(ctx, &result_value_ty);
    store_if_result(ctx, inst)
}

/// Lowers associative+indexed array union through the shared hash helper.
pub(super) fn lower_hash_array_union(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let left = expect_operand(inst, 0)?;
    let right = expect_operand(inst, 1)?;
    require_hash(ctx.value_php_type(left)?, inst)?;
    require_indexed_union_array_operand(ctx.value_php_type(right)?, inst)?;
    let result_value_ty = require_hash_union_result(&inst.result_php_type.codegen_repr(), inst)?;
    // The right operand's `array<mixed>` type does NOT promise indexed storage — it is what a
    // declared `array` parameter carries, and that holds string keys. Assuming indexed here
    // renumbered them: `['a'=>1] + $right` answered `a,0` where php answers `a,b`.
    // A gradual right operand goes to the helper that dispatches on its runtime storage itself;
    // a typed indexed one asks `__rt_heap_kind` here, because a runtime-promoted list is a hash.
    // (The merge kept BOTH paths, so the indexed result was handed to a second union call whose
    // right operand was a stale register: `$hash + $list` crashed.)
    if crate::codegen::lower_inst::arrays::array_union_operand_is_gradual(
        &ctx.value_php_type(right)?,
    ) {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.load_value_to_reg(left, "x0")?;
                ctx.load_value_to_reg(right, "x1")?;
            }
            Arch::X86_64 => {
                ctx.load_value_to_reg(left, "rdi")?;
                ctx.load_value_to_reg(right, "rsi")?;
            }
        }
        abi::emit_call_label(ctx.emitter, "__rt_array_union_gradual");
        convert_hash_union_result_to_mixed_if_needed(ctx, &result_value_ty);
        return store_if_result(ctx, inst);
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let hash_right = ctx.next_label("hash_array_union_hash_right");
            let done = ctx.next_label("hash_array_union_runtime_done");
            ctx.load_value_to_reg(right, "x0")?;
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #3");                              // detect a runtime-promoted right array
            ctx.emitter.instruction(&format!("b.eq {hash_right}"));             // two hash operands use the associative helper
            ctx.load_value_to_reg(left, "x0")?;
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_call_label(ctx.emitter, "__rt_hash_array_union");
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the fresh hash result in x0
            ctx.emitter.label(&hash_right);
            ctx.load_value_to_reg(left, "x0")?;
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_call_label(ctx.emitter, "__rt_hash_union");
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            let hash_right = ctx.next_label("hash_array_union_hash_right");
            let done = ctx.next_label("hash_array_union_runtime_done");
            ctx.load_value_to_reg(right, "rax")?;
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp rax, 3");                              // detect a runtime-promoted right array
            ctx.emitter.instruction(&format!("je {hash_right}"));               // two hash operands use the associative helper
            ctx.load_value_to_reg(left, "rdi")?;
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_call_label(ctx.emitter, "__rt_hash_array_union");
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the fresh hash result in rax
            ctx.emitter.label(&hash_right);
            ctx.load_value_to_reg(left, "rdi")?;
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_call_label(ctx.emitter, "__rt_hash_union");
            ctx.emitter.label(&done);
        }
    }
    convert_hash_union_result_to_mixed_if_needed(ctx, &result_value_ty);
    store_if_result(ctx, inst)
}

/// Lowers associative-array spread (`[...$source]`) into a hash destination through the shared
/// runtime helper. The helper reindexes integer-keyed source entries to fresh sequential keys
/// derived from the destination's current largest integer key, preserves string keys, and
/// overwrites duplicate destination entries. The possibly-reallocated destination pointer is
/// written back to the destination operand's SSA slot and source local, mirroring `lower_hash_set`.
pub(super) fn lower_hash_spread(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let dest = expect_operand(inst, 0)?;
    let source = expect_operand(inst, 1)?;
    require_hash(ctx.value_php_type(dest)?, inst)?;
    require_hash(ctx.value_php_type(source)?, inst)?;
    let receiver = ReceiverPlace::resolve(ctx, dest)?;
    receiver.prepare_consuming_storeback(ctx, dest)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(dest, "x0")?;
            ctx.load_value_to_reg(source, "x1")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(dest, "rdi")?;
            ctx.load_value_to_reg(source, "rsi")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_spread");
    ctx.store_result_value(dest)?;
    receiver.store_back_container_writeback(ctx, dest)?;
    ctx.writeback_global_array_source(dest)?;
    Ok(())
}

/// Lowers an associative-array lookup for AArch64 targets.
fn lower_hash_get_aarch64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash: ValueId,
    key: ValueId,
    value_ty: &PhpType,
    result_ty: &PhpType,
    warn_on_missing: bool,
    for_write: bool,
    key_already_diagnosed: bool,
) -> Result<()> {
    if key_already_diagnosed {
        materialize_hash_key_aarch64_after_first(ctx, key)?;
    } else {
        materialize_hash_key_aarch64(ctx, key)?;
    }
    ctx.load_value_to_reg(hash, "x0")?;
    let miss = ctx.next_label("hash_get_miss");
    let null_receiver = ctx.next_label("hash_get_null_recv");
    let fallback = ctx.next_label("hash_get_fallback");
    let done = ctx.next_label("hash_get_done");
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        "x0",
        "x9",
        &null_receiver,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction(&format!("cbz x0, {}", miss));                      // branch to the null fallback when the associative lookup misses
    if for_write && matches!(value_ty, PhpType::Mixed) {
        emit_hash_get_mixed_for_write_aarch64(ctx, hash, key)?;
    } else {
        emit_hash_get_success_aarch64(ctx, value_ty, result_ty, false)?;
    }
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the miss fallback after materializing the hash value
    ctx.emitter.label(&miss);
    if warn_on_missing {
        emit_undefined_hash_key_warning_aarch64(ctx, key)?;
    }
    abi::emit_jump(ctx.emitter, &fallback);
    ctx.emitter.label(&null_receiver);
    if warn_on_missing {
        super::arrays::emit_array_offset_on_null_warning(ctx);
    }
    ctx.emitter.label(&fallback);
    emit_hash_get_miss(ctx, result_ty, !warn_on_missing);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers an associative-array lookup for x86_64 targets.
fn lower_hash_get_x86_64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash: ValueId,
    key: ValueId,
    value_ty: &PhpType,
    result_ty: &PhpType,
    warn_on_missing: bool,
    for_write: bool,
    key_already_diagnosed: bool,
) -> Result<()> {
    if key_already_diagnosed {
        materialize_hash_key_x86_64_after_first(ctx, key)?;
    } else {
        materialize_hash_key_x86_64(ctx, key)?;
    }
    ctx.load_value_to_reg(hash, "rdi")?;
    let miss = ctx.next_label("hash_get_miss");
    let null_receiver = ctx.next_label("hash_get_null_recv");
    let fallback = ctx.next_label("hash_get_fallback");
    let done = ctx.next_label("hash_get_done");
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        "rdi",
        "r9",
        &null_receiver,
    );
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction("test rax, rax");                                   // check whether the associative lookup found a matching key
    ctx.emitter.instruction(&format!("jz {}", miss));                           // branch to the null fallback when the associative lookup misses
    if for_write && matches!(value_ty, PhpType::Mixed) {
        emit_hash_get_mixed_for_write_x86_64(ctx, hash, key)?;
    } else {
        emit_hash_get_success_x86_64(ctx, value_ty, result_ty, false)?;
    }
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the miss fallback after materializing the hash value
    ctx.emitter.label(&miss);
    if warn_on_missing {
        emit_undefined_hash_key_warning_x86_64(ctx, key)?;
    }
    abi::emit_jump(ctx.emitter, &fallback);
    ctx.emitter.label(&null_receiver);
    if warn_on_missing {
        super::arrays::emit_array_offset_on_null_warning(ctx);
    }
    ctx.emitter.label(&fallback);
    emit_hash_get_miss(ctx, result_ty, !warn_on_missing);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers an associative-array write for AArch64 targets.
pub(super) fn lower_hash_set_aarch64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
) -> Result<()> {
    lower_hash_set_aarch64_with(
        ctx, hash, key, value, value_ty, storage_value_ty, HashKeyNormalization::Php,
    )
}

/// Lowers an associative-array write for AArch64 targets under a chosen key normalization.
pub(super) fn lower_hash_set_aarch64_with(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    normalization: HashKeyNormalization,
) -> Result<()> {
    lower_hash_set_aarch64_reloading(
        ctx, hash, key, value, value_ty, storage_value_ty, normalization, None, false,
    )
}

/// Lowers an AArch64 associative-array write that replaces an existing reference binding.
pub(super) fn lower_hash_set_aarch64_replacing(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    normalization: HashKeyNormalization,
) -> Result<()> {
    lower_hash_set_aarch64_reloading(
        ctx, hash, key, value, value_ty, storage_value_ty, normalization, None, true,
    )
}

/// Lowers an AArch64 associative-array write, re-reading an in-place property receiver after
/// the key conversion when `reload` names one.
fn lower_hash_set_aarch64_reloading(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    normalization: HashKeyNormalization,
    reload: Option<&super::objects::InPlacePropertyContainer>,
    replace_binding: bool,
) -> Result<()> {
    let value_ty = &hash_payload_value_type(ctx, value, value_ty, storage_value_ty)?;
    materialize_hash_key_aarch64_with(ctx, key, normalization)?;
    abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
    if let Some(property) = reload {
        property.reload(ctx, hash)?;
    }
    materialize_hash_value_aarch64(ctx, value, value_ty, storage_value_ty)?;
    abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
    ctx.load_value_to_reg(hash, "x0")?;
    abi::emit_load_int_immediate(ctx.emitter, "x5", hash_set_value_tag(value_ty, storage_value_ty));
    let staged = super::ownership::stage_string_byte_view(ctx, key, "x1", "x2");
    let helper = if replace_binding { "__rt_hash_set_value" } else { "__rt_hash_set" };
    abi::emit_call_label(ctx.emitter, helper);
    super::ownership::release_string_byte_stage(ctx, staged);
    Ok(())
}

/// Lowers an associative-array append for AArch64 targets.
pub(super) fn lower_hash_append_aarch64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    receiver: &ReceiverPlace,
    repeated: bool,
) -> Result<()> {
    let value_ty = &hash_payload_value_type(ctx, value, value_ty, storage_value_ty)?;
    ctx.emitter.instruction("sub sp, sp, #32");                                 // reserve temporary slots for the hash pointer and computed append key
    ctx.load_value_to_reg(hash, "x0")?;
    ctx.emitter.instruction("str x0, [sp, #0]");                                // preserve the hash pointer across value materialization
    abi::emit_call_label(ctx.emitter, "__rt_hash_next_index");
    ctx.emitter.instruction("str x0, [sp, #8]");                                // preserve the checked next index before acquiring a value owner
    if repeated {
        receiver.reprepare_consuming_storeback(ctx, hash)?;
    } else {
        receiver.prepare_consuming_storeback(ctx, hash)?;
    }
    materialize_hash_value_aarch64(ctx, value, value_ty, storage_value_ty)?;
    ctx.emitter.instruction("ldr x0, [sp, #0]");                                // pass the hash pointer to hash_set
    ctx.emitter.instruction("ldr x1, [sp, #8]");                                // pass the computed integer append key
    abi::emit_load_int_immediate(ctx.emitter, "x2", -1);
    abi::emit_load_int_immediate(ctx.emitter, "x5", hash_set_value_tag(value_ty, storage_value_ty));
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    ctx.emitter.instruction("add sp, sp, #32");                                 // release append temporaries
    Ok(())
}

/// Lowers an associative-array write for x86_64 targets.
pub(super) fn lower_hash_set_x86_64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
) -> Result<()> {
    lower_hash_set_x86_64_with(
        ctx, hash, key, value, value_ty, storage_value_ty, HashKeyNormalization::Php,
    )
}

/// Lowers an associative-array write for x86_64 targets under a chosen key normalization.
pub(super) fn lower_hash_set_x86_64_with(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    normalization: HashKeyNormalization,
) -> Result<()> {
    lower_hash_set_x86_64_reloading(
        ctx, hash, key, value, value_ty, storage_value_ty, normalization, None, false,
    )
}

/// Lowers an x86_64 associative-array write that replaces an existing reference binding.
pub(super) fn lower_hash_set_x86_64_replacing(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    normalization: HashKeyNormalization,
) -> Result<()> {
    lower_hash_set_x86_64_reloading(
        ctx, hash, key, value, value_ty, storage_value_ty, normalization, None, true,
    )
}

/// Lowers an x86_64 associative-array write, re-reading an in-place property receiver after
/// the key conversion when `reload` names one.
fn lower_hash_set_x86_64_reloading(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    normalization: HashKeyNormalization,
    reload: Option<&super::objects::InPlacePropertyContainer>,
    replace_binding: bool,
) -> Result<()> {
    let value_ty = &hash_payload_value_type(ctx, value, value_ty, storage_value_ty)?;
    materialize_hash_key_x86_64_with(ctx, key, normalization)?;
    abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
    if let Some(property) = reload {
        property.reload(ctx, hash)?;
    }
    materialize_hash_value_x86_64(ctx, value, value_ty, storage_value_ty)?;
    abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
    ctx.load_value_to_reg(hash, "rdi")?;
    abi::emit_load_int_immediate(ctx.emitter, "r9", hash_set_value_tag(value_ty, storage_value_ty));
    let staged = super::ownership::stage_string_byte_view(ctx, key, "rsi", "rdx");
    let helper = if replace_binding { "__rt_hash_set_value" } else { "__rt_hash_set" };
    abi::emit_call_label(ctx.emitter, helper);
    super::ownership::release_string_byte_stage(ctx, staged);
    Ok(())
}

/// Lowers an associative-array append for x86_64 targets.
pub(super) fn lower_hash_append_x86_64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
    receiver: &ReceiverPlace,
    repeated: bool,
) -> Result<()> {
    let value_ty = &hash_payload_value_type(ctx, value, value_ty, storage_value_ty)?;
    ctx.emitter.instruction("sub rsp, 32");                                     // reserve aligned slots for the hash pointer and computed append key
    ctx.load_value_to_reg(hash, "rdi")?;
    ctx.emitter.instruction("mov QWORD PTR [rsp], rdi");                        // preserve the hash pointer across value materialization
    abi::emit_call_label(ctx.emitter, "__rt_hash_next_index");
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");                    // preserve the checked next index before acquiring a value owner
    if repeated {
        receiver.reprepare_consuming_storeback(ctx, hash)?;
    } else {
        receiver.prepare_consuming_storeback(ctx, hash)?;
    }
    materialize_hash_value_x86_64(ctx, value, value_ty, storage_value_ty)?;
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                        // pass the hash pointer to hash_set
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // pass the computed integer append key
    abi::emit_load_int_immediate(ctx.emitter, "rdx", -1);
    abi::emit_load_int_immediate(ctx.emitter, "r9", hash_set_value_tag(value_ty, storage_value_ty));
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    ctx.emitter.instruction("add rsp, 32");                                     // release append temporaries
    Ok(())
}



/// Materializes an EIR value as a PHP-normalized hash key for AArch64.
pub(super) fn materialize_hash_key_aarch64(ctx: &mut FunctionContext<'_>, key: ValueId) -> Result<()> {
    materialize_hash_key_aarch64_with(ctx, key, HashKeyNormalization::Php)
}

/// Rebuilds an AArch64 hash key after the same access has diagnosed its float conversion.
pub(super) fn materialize_hash_key_aarch64_after_first(ctx: &mut FunctionContext<'_>, key: ValueId) -> Result<()> {
    materialize_hash_key_aarch64_with(ctx, key, HashKeyNormalization::PhpAlreadyDiagnosed)
}

/// Materializes an EIR value as a hash key for AArch64 under a chosen key normalization.
pub(super) fn materialize_hash_key_aarch64_with(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
    normalization: HashKeyNormalization,
) -> Result<()> {
    // Gate on the IR type before the PHP type: `Op::IChecked*` (what `$i++` and `$j + 1`
    // lower to) reports PHP `Mixed` while its runtime value is a RAW INTEGER, and unboxing that
    // word as a cell pointer crashed every hash write or read keyed by a loop counter.
    if ctx.value_ir_type(key)? == crate::ir::IrType::I64
        && matches!(ctx.value_php_type(key)?, PhpType::Mixed | PhpType::Union(_))
    {
        ctx.load_value_to_reg(key, "x1")?;
        abi::emit_load_int_immediate(ctx.emitter, "x2", -1);
        return Ok(());
    }
    match ctx.value_php_type(key)? {
        PhpType::Str => {
            ctx.load_string_value_to_regs(key, "x1", "x2")?;
            // A constant key that cannot be a canonical integer is already its own normalized
            // form: the runtime check hands such a string back untouched.
            if normalization != HashKeyNormalization::RawString && !ctx.is_constant_string_key(key) {
                abi::emit_call_label(ctx.emitter, "__rt_hash_normalize_key");
            }
            Ok(())
        }
        PhpType::Int | PhpType::Bool | PhpType::Callable => {
            ctx.load_value_to_reg(key, "x1")?;
            abi::emit_load_int_immediate(ctx.emitter, "x2", -1);
            Ok(())
        }
        PhpType::Float => {
            ctx.load_value_to_reg(key, "d0")?;
            if normalization == HashKeyNormalization::PhpAlreadyDiagnosed {
                abi::emit_call_label(ctx.emitter, "__rt_php_float_to_int");
                ctx.emitter.instruction("mov x0, x9");                          // recover the previously diagnosed PHP integer key
            } else {
                abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");
            }
            ctx.emitter.instruction("mov x1, x0");                              // use the diagnosed PHP integer as the hash key
            abi::emit_load_int_immediate(ctx.emitter, "x2", -1);
            Ok(())
        }
        // PHP null normalizes to the empty string "" as an array key, so it is
        // emitted as a zero-length string key (key_hi = 0 signals a string key).
        PhpType::Void | PhpType::Never => {
            emit_empty_string_hash_key_aarch64(ctx);
            Ok(())
        }
        PhpType::TaggedScalar => materialize_tagged_scalar_hash_key_aarch64(ctx, key),
        PhpType::Mixed | PhpType::Union(_) => {
            materialize_mixed_hash_key_aarch64(ctx, key, normalization)
        }
        other => Err(CodegenIrError::unsupported(format!(
            "hash key PHP type {:?}",
            other
        ))),
    }
}

/// Materializes an EIR value as a PHP-normalized hash key for x86_64.
pub(super) fn materialize_hash_key_x86_64(ctx: &mut FunctionContext<'_>, key: ValueId) -> Result<()> {
    materialize_hash_key_x86_64_with(ctx, key, HashKeyNormalization::Php)
}

/// Rebuilds an x86_64 hash key after the same access has diagnosed its float conversion.
pub(super) fn materialize_hash_key_x86_64_after_first(ctx: &mut FunctionContext<'_>, key: ValueId) -> Result<()> {
    materialize_hash_key_x86_64_with(ctx, key, HashKeyNormalization::PhpAlreadyDiagnosed)
}

/// Materializes an EIR value as a hash key for x86_64 under a chosen key normalization.
pub(super) fn materialize_hash_key_x86_64_with(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
    normalization: HashKeyNormalization,
) -> Result<()> {
    // Gate on the IR type before the PHP type: `Op::IChecked*` (what `$i++` and `$j + 1`
    // lower to) reports PHP `Mixed` while its runtime value is a RAW INTEGER, and unboxing that
    // word as a cell pointer crashed every hash write or read keyed by a loop counter.
    if ctx.value_ir_type(key)? == crate::ir::IrType::I64
        && matches!(ctx.value_php_type(key)?, PhpType::Mixed | PhpType::Union(_))
    {
        ctx.load_value_to_reg(key, "rsi")?;
        abi::emit_load_int_immediate(ctx.emitter, "rdx", -1);
        return Ok(());
    }
    match ctx.value_php_type(key)? {
        PhpType::Str => {
            ctx.load_string_value_to_regs(key, "rax", "rdx")?;
            // See the AArch64 twin: a constant non-integer key skips the runtime check.
            if normalization != HashKeyNormalization::RawString && !ctx.is_constant_string_key(key) {
                abi::emit_call_label(ctx.emitter, "__rt_hash_normalize_key");
            }
            ctx.emitter.instruction("mov rsi, rax");                            // move the string-or-integer key low word into the hash ABI register
            Ok(())
        }
        PhpType::Int | PhpType::Bool | PhpType::Callable => {
            ctx.load_value_to_reg(key, "rsi")?;
            abi::emit_load_int_immediate(ctx.emitter, "rdx", -1);
            Ok(())
        }
        PhpType::Float => {
            ctx.load_value_to_reg(key, "xmm0")?;
            if normalization == HashKeyNormalization::PhpAlreadyDiagnosed {
                abi::emit_call_label(ctx.emitter, "__rt_php_float_to_int");
                ctx.emitter.instruction("mov rax, r11");                        // recover the previously diagnosed PHP integer key
            } else {
                abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");
            }
            ctx.emitter.instruction("mov rsi, rax");                            // use the diagnosed PHP integer as the hash key
            abi::emit_load_int_immediate(ctx.emitter, "rdx", -1);
            Ok(())
        }
        // PHP null normalizes to the empty string "" as an array key, so it is
        // emitted as a zero-length string key (rdx = 0 signals a string key).
        PhpType::Void | PhpType::Never => {
            emit_empty_string_hash_key_x86_64(ctx);
            Ok(())
        }
        PhpType::TaggedScalar => materialize_tagged_scalar_hash_key_x86_64(ctx, key),
        PhpType::Mixed | PhpType::Union(_) => {
            materialize_mixed_hash_key_x86_64(ctx, key, normalization)
        }
        other => Err(CodegenIrError::unsupported(format!(
            "hash key PHP type {:?}",
            other
        ))),
    }
}

/// Materializes an inline nullable integer as an integer key or PHP's empty-string null key.
fn materialize_tagged_scalar_hash_key_aarch64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
) -> Result<()> {
    ctx.load_value_to_result(key)?;
    let null_label = ctx.next_label("tagged_hash_key_null");
    let done_label = ctx.next_label("tagged_hash_key_done");
    crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_label);
    ctx.emitter.instruction("mov x1, x0");                                      // place the non-null integer payload in the hash key low word
    abi::emit_load_int_immediate(ctx.emitter, "x2", -1);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    emit_empty_string_hash_key_aarch64(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Materializes an inline nullable integer as an integer key or PHP's empty-string null key.
fn materialize_tagged_scalar_hash_key_x86_64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
) -> Result<()> {
    ctx.load_value_to_result(key)?;
    let null_label = ctx.next_label("tagged_hash_key_null");
    let done_label = ctx.next_label("tagged_hash_key_done");
    crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_label);
    ctx.emitter.instruction("mov rsi, rax");                                    // place the non-null integer payload in the hash key low word
    abi::emit_load_int_immediate(ctx.emitter, "rdx", -1);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    emit_empty_string_hash_key_x86_64(ctx);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits PHP's undefined-key warning for a normalized associative key on AArch64.
pub(super) fn emit_undefined_hash_key_warning_aarch64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
) -> Result<()> {
    let integer_label = ctx.next_label("hash_warn_integer_key");
    let done_label = ctx.next_label("hash_warn_key_done");
    materialize_hash_key_aarch64_with(ctx, key, HashKeyNormalization::PhpAlreadyDiagnosed)?;
    ctx.emitter.instruction("cmn x2, #1");                                      // integer hash keys carry key_hi = -1
    ctx.emitter.instruction(&format!("b.eq {}", integer_label));                // select the decimal undefined-key warning
    abi::emit_call_label(ctx.emitter, "__rt_warn_undefined_array_key_str");
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&integer_label);
    ctx.emitter.instruction("mov x0, x1");                                      // pass the missing integer key in the warning ABI result register
    abi::emit_call_label(ctx.emitter, "__rt_warn_undefined_array_key_int");
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits PHP's undefined-key warning for a normalized associative key on x86_64.
pub(super) fn emit_undefined_hash_key_warning_x86_64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
) -> Result<()> {
    let integer_label = ctx.next_label("hash_warn_integer_key");
    let done_label = ctx.next_label("hash_warn_key_done");
    materialize_hash_key_x86_64_with(ctx, key, HashKeyNormalization::PhpAlreadyDiagnosed)?;
    ctx.emitter.instruction("cmp rdx, -1");                                     // integer hash keys carry key_hi = -1
    ctx.emitter.instruction(&format!("je {}", integer_label));                  // select the decimal undefined-key warning
    ctx.emitter.instruction("mov rdi, rsi");                                    // pass the missing string key pointer to the warning helper
    ctx.emitter.instruction("mov rsi, rdx");                                    // pass the missing string key length to the warning helper
    abi::emit_call_label(ctx.emitter, "__rt_warn_undefined_array_key_str");
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&integer_label);
    ctx.emitter.instruction("mov rax, rsi");                                    // pass the missing integer key in the warning ABI result register
    abi::emit_call_label(ctx.emitter, "__rt_warn_undefined_array_key_int");
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Reads a proven `int|float` cell as a hash key on AArch64 without the generic unbox call.
///
/// The numeric frame proof guarantees the cell (a frame cell or a heap box) holds a concrete
/// int or float tag, never a string, null or nested box, so only the float conversion remains.
fn materialize_numeric_cell_key_aarch64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
    normalization: HashKeyNormalization,
) -> Result<()> {
    let integer = ctx.next_label("numeric_key_int");
    ctx.load_value_to_reg(key, "x0")?;
    ctx.emitter.instruction("ldr x1, [x0, #8]");                                // load the numeric payload word as the candidate key
    ctx.emitter.instruction("ldr x9, [x0]");                                    // load the cell's int-or-float runtime tag
    ctx.emitter.instruction("cmp x9, #2");                                      // runtime tag 2 = float, which PHP truncates to an int key
    ctx.emitter.instruction(&format!("b.ne {}", integer));                      // an int payload is already the key
    ctx.emitter.instruction("fmov d0, x1");                                     // move the raw IEEE-754 payload bits into an FP register
    if normalization == HashKeyNormalization::PhpAlreadyDiagnosed {
        abi::emit_call_label(ctx.emitter, "__rt_php_float_to_int");
        ctx.emitter.instruction("mov x0, x9");                                  // recover the normalized PHP integer key without another warning
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");
    }
    ctx.emitter.instruction("mov x1, x0");                                      // use the diagnosed PHP integer key
    ctx.emitter.label(&integer);
    ctx.emitter.instruction("mov x2, #-1");                                     // key_hi sentinel marks a numeric key as an integer key
    Ok(())
}

/// Reads a proven `int|float` cell as a hash key on x86_64 without the generic unbox call.
///
/// See the AArch64 twin: the cell's tag is int or float by proof.
fn materialize_numeric_cell_key_x86_64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
    normalization: HashKeyNormalization,
) -> Result<()> {
    let integer = ctx.next_label("numeric_key_int");
    ctx.load_value_to_reg(key, "rax")?;
    ctx.emitter.instruction("mov rsi, QWORD PTR [rax + 8]");                    // load the numeric payload word as the candidate key
    ctx.emitter.instruction("cmp QWORD PTR [rax], 2");                          // runtime tag 2 = float, which PHP truncates to an int key
    ctx.emitter.instruction(&format!("jne {}", integer));                       // an int payload is already the key
    ctx.emitter.instruction("movq xmm0, rsi");                                  // move the raw IEEE-754 payload bits into an FP register
    if normalization == HashKeyNormalization::PhpAlreadyDiagnosed {
        abi::emit_call_label(ctx.emitter, "__rt_php_float_to_int");
        ctx.emitter.instruction("mov rax, r11");                                // recover the normalized PHP integer key without another warning
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");
    }
    ctx.emitter.instruction("mov rsi, rax");                                    // use the diagnosed PHP integer key
    ctx.emitter.label(&integer);
    ctx.emitter.instruction("mov rdx, -1");                                     // key_hi sentinel marks a numeric key as an integer key
    Ok(())
}

/// Materializes a boxed Mixed key as the AArch64 hash key pair `x1`/`x2`.
fn materialize_mixed_hash_key_aarch64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
    normalization: HashKeyNormalization,
) -> Result<()> {
    if crate::codegen::stack_numeric::numeric_value(&ctx.numeric_values, key, |values| ctx.proves_numeric(values)) {
        return materialize_numeric_cell_key_aarch64(ctx, key, normalization);
    }
    let string_key = ctx.next_label("mixed_hash_key_string");
    let null_key = ctx.next_label("mixed_hash_key_null");
    let float_key = ctx.next_label("mixed_hash_key_float");
    let scalar_key = ctx.next_label("mixed_hash_key_scalar");
    let done = ctx.next_label("mixed_hash_key_done");
    ctx.load_value_to_reg(key, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.instruction("cmp x0, #1");                                      // string mixed keys need PHP numeric-string normalization
    ctx.emitter.instruction(&format!("b.eq {}", string_key));                   // route string keys through the normal hash-key helper
    ctx.emitter.instruction("cmp x0, #8");                                      // null mixed keys normalize to the empty string like PHP
    ctx.emitter.instruction(&format!("b.eq {}", null_key));                     // route null keys to the empty-string key path
    ctx.emitter.instruction("cmp x0, #0");                                      // integer mixed keys are already scalar hash keys
    ctx.emitter.instruction(&format!("b.eq {}", scalar_key));                   // keep integer keys as integer hash keys
    ctx.emitter.instruction("cmp x0, #3");                                      // boolean mixed keys normalize like integer keys
    ctx.emitter.instruction(&format!("b.eq {}", scalar_key));                   // keep boolean keys as integer hash keys
    ctx.emitter.instruction("cmp x0, #2");                                      // float mixed keys truncate toward zero, exactly like PHP
    ctx.emitter.instruction(&format!("b.eq {}", float_key));                    // route float keys through the truncating conversion
    ctx.emitter.instruction("mov x1, #0");                                      // unsupported mixed key tags fall back to integer key zero
    ctx.emitter.instruction(&format!("b {}", scalar_key));                      // the float arm sits between here and the scalar path
    ctx.emitter.label(&float_key);
    ctx.emitter.instruction("fmov d0, x1");                                     // move the raw IEEE-754 payload bits into an FP register
    if normalization == HashKeyNormalization::PhpAlreadyDiagnosed {
        abi::emit_call_label(ctx.emitter, "__rt_php_float_to_int");
        ctx.emitter.instruction("mov x0, x9");                                  // recover the normalized PHP integer key without another warning
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");
    }
    ctx.emitter.instruction("mov x1, x0");                                      // use the diagnosed PHP integer key
    ctx.emitter.label(&scalar_key);
    ctx.emitter.instruction("mov x2, #-1");                                     // key_hi sentinel marks scalar mixed keys as integers
    ctx.emitter.instruction(&format!("b {}", done));                            // skip string-key normalization after scalar selection
    ctx.emitter.label(&null_key);
    emit_empty_string_hash_key_aarch64(ctx);                                   // null normalizes to the empty string "" hash key
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the string-key normalization path
    ctx.emitter.label(&string_key);
    if normalization != HashKeyNormalization::RawString {
        abi::emit_call_label(ctx.emitter, "__rt_hash_normalize_key");
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Materializes a boxed Mixed key as the x86_64 hash key pair `rsi`/`rdx`.
fn materialize_mixed_hash_key_x86_64(
    ctx: &mut FunctionContext<'_>,
    key: ValueId,
    normalization: HashKeyNormalization,
) -> Result<()> {
    if crate::codegen::stack_numeric::numeric_value(&ctx.numeric_values, key, |values| ctx.proves_numeric(values)) {
        return materialize_numeric_cell_key_x86_64(ctx, key, normalization);
    }
    let string_key = ctx.next_label("mixed_hash_key_string");
    let null_key = ctx.next_label("mixed_hash_key_null");
    let float_key = ctx.next_label("mixed_hash_key_float");
    let scalar_key = ctx.next_label("mixed_hash_key_scalar");
    let done = ctx.next_label("mixed_hash_key_done");
    ctx.load_value_to_reg(key, "rax")?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.instruction("cmp rax, 1");                                      // string mixed keys need PHP numeric-string normalization
    ctx.emitter.instruction(&format!("je {}", string_key));                     // route string keys through the normal hash-key helper
    ctx.emitter.instruction("cmp rax, 8");                                      // null mixed keys normalize to the empty string like PHP
    ctx.emitter.instruction(&format!("je {}", null_key));                       // route null keys to the empty-string key path
    ctx.emitter.instruction("cmp rax, 0");                                      // integer mixed keys are already scalar hash keys
    ctx.emitter.instruction(&format!("je {}", scalar_key));                     // keep integer keys as integer hash keys
    ctx.emitter.instruction("cmp rax, 3");                                      // boolean mixed keys normalize like integer keys
    ctx.emitter.instruction(&format!("je {}", scalar_key));                     // keep boolean keys as integer hash keys
    ctx.emitter.instruction("cmp rax, 2");                                      // float mixed keys truncate toward zero, exactly like PHP
    ctx.emitter.instruction(&format!("je {}", float_key));                      // route float keys through the truncating conversion
    ctx.emitter.instruction("xor esi, esi");                                    // unsupported mixed key tags fall back to integer key zero
    ctx.emitter.instruction("mov rdx, -1");                                     // key_hi sentinel marks fallback mixed keys as integers
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip string-key normalization after fallback selection
    ctx.emitter.label(&float_key);
    ctx.emitter.instruction("movq xmm0, rdi");                                  // move the raw IEEE-754 payload bits into an FP register
    if normalization == HashKeyNormalization::PhpAlreadyDiagnosed {
        abi::emit_call_label(ctx.emitter, "__rt_php_float_to_int");
        ctx.emitter.instruction("mov rax, r11");                                // recover the normalized PHP integer key without another warning
    } else {
        abi::emit_call_label(ctx.emitter, "__rt_float_key_to_int");
    }
    ctx.emitter.instruction("mov rsi, rax");                                    // use the diagnosed PHP integer key
    ctx.emitter.instruction("mov rdx, -1");                                     // key_hi sentinel marks the truncated float as an integer key
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip string-key normalization after the float conversion
    ctx.emitter.label(&null_key);
    emit_empty_string_hash_key_x86_64(ctx);                                    // null normalizes to the empty string "" hash key
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the string-key normalization path
    ctx.emitter.label(&scalar_key);
    ctx.emitter.instruction("mov rsi, rdi");                                    // publish the unboxed scalar payload as key_lo
    ctx.emitter.instruction("mov rdx, -1");                                     // key_hi sentinel marks scalar mixed keys as integers
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip string-key normalization after scalar selection
    ctx.emitter.label(&string_key);
    ctx.emitter.instruction("mov rax, rdi");                                    // move the unboxed string pointer into the hash key low word
    if normalization != HashKeyNormalization::RawString {
        abi::emit_call_label(ctx.emitter, "__rt_hash_normalize_key");
    }
    ctx.emitter.instruction("mov rsi, rax");                                    // move key_lo into the hash-set ABI register
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits the shared empty-string constant as an AArch64 hash key pair (key_lo, key_hi).
///
/// PHP normalizes a null array key to the empty string `""`, which is a string
/// key: `key_lo` holds the empty-string pointer, `key_hi` is 0 (string-key marker).
fn emit_empty_string_hash_key_aarch64(ctx: &mut FunctionContext<'_>) {
    let (label, len) = ctx.data.add_string(b"");
    abi::emit_symbol_address(ctx.emitter, "x1", &label);
    abi::emit_load_int_immediate(ctx.emitter, "x2", len as i64);
}

/// Emits the shared empty-string constant as an x86_64 hash key pair (key_lo, key_hi).
///
/// PHP normalizes a null array key to the empty string `""`, which is a string
/// key: `rsi` holds the empty-string pointer, `rdx` is 0 (string-key marker).
fn emit_empty_string_hash_key_x86_64(ctx: &mut FunctionContext<'_>) {
    let (label, len) = ctx.data.add_string(b"");
    abi::emit_symbol_address(ctx.emitter, "rax", &label);
    abi::emit_load_int_immediate(ctx.emitter, "rdx", len as i64);
    ctx.emitter.instruction("mov rsi, rax");                                    // move the empty-string pointer into the hash ABI key low word
}

/// Materializes an EIR value as the hash-set value payload for AArch64.
fn materialize_hash_value_aarch64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
) -> Result<()> {
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable) {
        return materialize_hash_mixed_value_aarch64(ctx, value, value_ty, storage_value_ty);
    }
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_)) {
        return materialize_hash_mixed_value_for_concrete_storage_aarch64(ctx, value, storage_value_ty);
    }
    match value_ty {
        // `$h = []; $h['k'] = null;` types the hash `array<_, null>`: the entry is its null tag.
        PhpType::Void if matches!(storage_value_ty, PhpType::Void) => {
            ctx.emitter.instruction("mov x3, xzr");                             // null associative-array payloads use a zero low word
            ctx.emitter.instruction("mov x4, xzr");                             // null associative-array payloads use a zero high word
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(value, "x3")?;
            ctx.emitter.instruction("mov x4, xzr");                             // scalar associative-array payloads leave the high value word empty
        }
        // A nullable inline scalar (`$map['k']++` steps through one) narrows into int storage
        // as an int operand does: null is zero, the payload word is the integer.
        PhpType::TaggedScalar if storage_value_ty.codegen_repr() == PhpType::Int => {
            super::call_operands::resolve_int_operand_to_result(ctx, value, "hash_set value")?;
            ctx.emitter.instruction("mov x3, x0");                              // pass the narrowed integer payload as the hash value low word
            ctx.emitter.instruction("mov x4, xzr");                             // scalar associative-array payloads leave the high value word empty
        }
        PhpType::Callable => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, value_ty)?;
            ctx.emitter.instruction("mov x3, x0");                              // pass the owned callable descriptor as the hash value low word
            ctx.emitter.instruction("mov x4, xzr");                             // callable descriptors leave the high value word empty
        }
        PhpType::Str => {
            ctx.load_string_value_to_regs(value, "x1", "x2")?;
            super::ownership::persist_loaded_string(ctx, value)?;
            ctx.emitter.instruction("mov x3, x1");                              // pass the owned string pointer as the hash value low word
            ctx.emitter.instruction("mov x4, x2");                              // pass the owned string length as the hash value high word
        }
        other if hash_refcounted_value_matches_storage(other, storage_value_ty) => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, other)?;
            ctx.emitter.instruction("mov x3, x0");                              // pass the retained pointer-backed payload as the hash value low word
            ctx.emitter.instruction("mov x4, xzr");                             // pointer-backed hash values leave the high value word empty
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "hash_set value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Materializes an EIR value as the hash-set value payload for x86_64.
fn materialize_hash_value_x86_64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
) -> Result<()> {
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable) {
        return materialize_hash_mixed_value_x86_64(ctx, value, value_ty, storage_value_ty);
    }
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_)) {
        return materialize_hash_mixed_value_for_concrete_storage_x86_64(ctx, value, storage_value_ty);
    }
    match value_ty {
        // `$h = []; $h['k'] = null;` types the hash `array<_, null>`: the entry is its null tag.
        PhpType::Void if matches!(storage_value_ty, PhpType::Void) => {
            ctx.emitter.instruction("xor rcx, rcx");                            // null associative-array payloads use a zero low word
            ctx.emitter.instruction("xor r8, r8");                              // null associative-array payloads use a zero high word
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(value, "rcx")?;
            ctx.emitter.instruction("xor r8, r8");                              // scalar associative-array payloads leave the high value word empty
        }
        // A nullable inline scalar (`$map['k']++` steps through one) narrows into int storage
        // as an int operand does: null is zero, the payload word is the integer.
        PhpType::TaggedScalar if storage_value_ty.codegen_repr() == PhpType::Int => {
            super::call_operands::resolve_int_operand_to_result(ctx, value, "hash_set value")?;
            ctx.emitter.instruction("mov rcx, rax");                            // pass the narrowed integer payload as the hash value low word
            ctx.emitter.instruction("xor r8, r8");                              // scalar associative-array payloads leave the high value word empty
        }
        PhpType::Callable => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, value_ty)?;
            ctx.emitter.instruction("mov rcx, rax");                            // pass the owned callable descriptor as the hash value low word
            ctx.emitter.instruction("xor r8, r8");                              // callable descriptors leave the high value word empty
        }
        PhpType::Str => {
            ctx.load_string_value_to_regs(value, "rax", "rdx")?;
            super::ownership::persist_loaded_string(ctx, value)?;
            ctx.emitter.instruction("mov rcx, rax");                            // pass the owned string pointer as the hash value low word
            ctx.emitter.instruction("mov r8, rdx");                             // pass the owned string length as the hash value high word
        }
        other if hash_refcounted_value_matches_storage(other, storage_value_ty) => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, other)?;
            ctx.emitter.instruction("mov rcx, rax");                            // pass the retained pointer-backed payload as the hash value low word
            ctx.emitter.instruction("xor r8, r8");                              // pointer-backed hash values leave the high value word empty
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "hash_set value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Casts a boxed Mixed payload into a concrete AArch64 hash-set value payload.
fn materialize_hash_mixed_value_for_concrete_storage_aarch64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    storage_value_ty: &PhpType,
) -> Result<()> {
    match storage_value_ty.codegen_repr() {
        PhpType::Int => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            ctx.emitter.instruction("mov x3, x0");                              // pass the cast integer payload as the hash value low word
            ctx.emitter.instruction("mov x4, xzr");                             // cast scalar hash values leave the high value word empty
        }
        PhpType::Bool => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            ctx.emitter.instruction("mov x3, x0");                              // pass the cast boolean payload as the hash value low word
            ctx.emitter.instruction("mov x4, xzr");                             // cast scalar hash values leave the high value word empty
        }
        PhpType::Float => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            ctx.emitter.instruction("fmov x3, d0");                             // pass the cast float bits as the hash value low word
            ctx.emitter.instruction("mov x4, xzr");                             // cast scalar hash values leave the high value word empty
        }
        PhpType::Str => {
            load_value_to_first_int_arg(ctx, value)?;
            emit_mixed_string_for_persistent_store(ctx);
            ctx.emitter.instruction("mov x3, x1");                              // pass the persisted string pointer as the hash value low word
            ctx.emitter.instruction("mov x4, x2");                              // pass the persisted string length as the hash value high word
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "mixed hash_set value for concrete PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Casts a boxed Mixed payload into a concrete x86_64 hash-set value payload.
fn materialize_hash_mixed_value_for_concrete_storage_x86_64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    storage_value_ty: &PhpType,
) -> Result<()> {
    match storage_value_ty.codegen_repr() {
        PhpType::Int => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
            ctx.emitter.instruction("mov rcx, rax");                            // pass the cast integer payload as the hash value low word
            ctx.emitter.instruction("xor r8, r8");                              // cast scalar hash values leave the high value word empty
        }
        PhpType::Bool => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool");
            ctx.emitter.instruction("mov rcx, rax");                            // pass the cast boolean payload as the hash value low word
            ctx.emitter.instruction("xor r8, r8");                              // cast scalar hash values leave the high value word empty
        }
        PhpType::Float => {
            load_value_to_first_int_arg(ctx, value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float");
            ctx.emitter.instruction("movq rcx, xmm0");                          // pass the cast float bits as the hash value low word
            ctx.emitter.instruction("xor r8, r8");                              // cast scalar hash values leave the high value word empty
        }
        PhpType::Str => {
            load_value_to_first_int_arg(ctx, value)?;
            emit_mixed_string_for_persistent_store(ctx);
            ctx.emitter.instruction("mov rcx, rax");                            // pass the persisted string pointer as the hash value low word
            ctx.emitter.instruction("mov r8, rdx");                             // pass the persisted string length as the hash value high word
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "mixed hash_set value for concrete PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Retains a hash value unless the source producer transfers ownership into the table.
fn retain_hash_refcounted_value_if_borrowed(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    if !ctx.value_can_own_mixed_box_source(value)? {
        abi::emit_incref_if_refcounted(ctx.emitter, value_ty);
    }
    Ok(())
}

/// Returns true when a refcounted hash value has the same runtime storage family as the slot.
fn hash_refcounted_value_matches_storage(value_ty: &PhpType, storage_value_ty: &PhpType) -> bool {
    if !value_ty.is_refcounted() {
        return false;
    }
    match (value_ty.codegen_repr(), storage_value_ty.codegen_repr()) {
        (left, right) if left == right => true,
        (PhpType::Array(_), PhpType::Array(_)) => true,
        (PhpType::AssocArray { .. }, PhpType::AssocArray { .. }) => true,
        (PhpType::Object(_), PhpType::Object(_)) => true,
        _ => false,
    }
}

/// Materializes a hash payload as an owned boxed Mixed value for AArch64 hash storage.
fn materialize_hash_mixed_value_aarch64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
) -> Result<()> {
    if value_ty == &PhpType::Mixed {
        ctx.load_value_to_result(value)?;
        retain_hash_refcounted_value_if_borrowed(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov x3, x0");                                  // pass the retained boxed Mixed pointer as the hash value low word
        ctx.emitter.instruction("mov x4, xzr");                                 // boxed Mixed hash values do not use the high payload word
        return Ok(());
    }
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable)
        && matches!(value_ty, PhpType::Array(_))
    {
        box_hash_value_for_mixed_storage(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov x3, x0");                                  // preserve an indexed-or-promoted array's runtime shape in a boxed Mixed entry
        ctx.emitter.instruction("mov x4, xzr");                                 // boxed array entries do not use a high payload word
        return Ok(());
    }
    if storage_value_ty == &PhpType::Mixed && value_ty == &PhpType::Iterable {
        box_hash_value_for_mixed_storage(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov x3, x0");                                  // pass the boxed iterable Mixed cell as the hash value low word
        ctx.emitter.instruction("mov x4, xzr");                                 // boxed iterable Mixed cells do not use the high payload word
        return Ok(());
    }
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable)
        && (value_ty == &PhpType::TaggedScalar || crate::types::is_nullable_pointer_type(value_ty))
    {
        box_hash_value_for_mixed_storage(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov x3, x0");                                  // pass the boxed tagged-scalar or ?ptr Mixed cell as the hash value low word
        ctx.emitter.instruction("mov x4, xzr");                                 // boxed Mixed cells do not use the high payload word
        return Ok(());
    }
    materialize_hash_concrete_value_aarch64(ctx, value, value_ty)
}

/// Materializes a hash payload as an owned boxed Mixed value for x86_64 hash storage.
fn materialize_hash_mixed_value_x86_64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
) -> Result<()> {
    if value_ty == &PhpType::Mixed {
        ctx.load_value_to_result(value)?;
        retain_hash_refcounted_value_if_borrowed(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov rcx, rax");                                // pass the retained boxed Mixed pointer as the hash value low word
        ctx.emitter.instruction("xor r8, r8");                                  // boxed Mixed hash values do not use the high payload word
        return Ok(());
    }
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable)
        && matches!(value_ty, PhpType::Array(_))
    {
        box_hash_value_for_mixed_storage(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov rcx, rax");                                // preserve an indexed-or-promoted array's runtime shape in a boxed Mixed entry
        ctx.emitter.instruction("xor r8, r8");                                  // boxed array entries do not use a high payload word
        return Ok(());
    }
    if storage_value_ty == &PhpType::Mixed && value_ty == &PhpType::Iterable {
        box_hash_value_for_mixed_storage(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov rcx, rax");                                // pass the boxed iterable Mixed cell as the hash value low word
        ctx.emitter.instruction("xor r8, r8");                                  // boxed iterable Mixed cells do not use the high payload word
        return Ok(());
    }
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable)
        && (value_ty == &PhpType::TaggedScalar || crate::types::is_nullable_pointer_type(value_ty))
    {
        box_hash_value_for_mixed_storage(ctx, value, value_ty)?;
        ctx.emitter.instruction("mov rcx, rax");                                // pass the boxed tagged-scalar or ?ptr Mixed cell as the hash value low word
        ctx.emitter.instruction("xor r8, r8");                                  // boxed Mixed cells do not use the high payload word
        return Ok(());
    }
    materialize_hash_concrete_value_x86_64(ctx, value, value_ty)
}

/// Boxes an EIR value into a Mixed cell for Mixed-valued associative-array storage.
fn box_hash_value_for_mixed_storage(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    // A `?ptr<T>` keeps its declared union, so address 0 boxes as PHP null.
    let box_ty = if crate::types::is_nullable_pointer_type(value_ty) {
        value_ty.clone()
    } else {
        value_ty.codegen_repr()
    };
    if ctx.value_can_own_mixed_box_source(value)? {
        emit_box_current_owned_value_as_mixed(ctx.emitter, &box_ty);
    } else {
        emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
    }
    Ok(())
}

/// Returns the type a hash payload is stored as.
///
/// A `?ptr<T>` entering `mixed` storage keeps its declared union, so it is boxed with address 0
/// as PHP null (and a live address as an integer) instead of being tagged as a raw pointer.
fn hash_payload_value_type(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
    storage_value_ty: &PhpType,
) -> Result<PhpType> {
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable) {
        let raw_ty = ctx.raw_value_php_type(value)?;
        if crate::types::is_nullable_pointer_type(&raw_ty) || matches!(raw_ty, PhpType::Resource(_)) {
            return Ok(raw_ty);
        }
    }
    Ok(value_ty.clone())
}

/// Returns the runtime value tag to store for one hash-set payload.
fn hash_set_value_tag(value_ty: &PhpType, storage_value_ty: &PhpType) -> i64 {
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable) {
        if matches!(value_ty.codegen_repr(), PhpType::TaggedScalar | PhpType::Array(_))
            || crate::types::is_nullable_pointer_type(value_ty)
        {
            return crate::codegen::runtime_value_tag(&PhpType::Mixed) as i64;
        }
        if matches!(value_ty, PhpType::Resource(_)) {
            // An inline resource entry keeps the resource tag; its integer representation
            // would otherwise read back as `int(N)`.
            return crate::codegen::runtime_value_tag(value_ty) as i64;
        }
        crate::codegen::runtime_value_tag(&value_ty.codegen_repr()) as i64
    } else {
        // A pointer hash entry is a raw `?ptr<T>` word that dynamic readers show as null for 0.
        crate::codegen::container_value_tag(storage_value_ty)
    }
}

/// Materializes a concrete payload for a Mixed-capable AArch64 hash entry.
fn materialize_hash_concrete_value_aarch64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    match value_ty {
        PhpType::Void | PhpType::Never => {
            ctx.emitter.instruction("mov x3, xzr");                             // null associative-array payloads use a zero low word
            ctx.emitter.instruction("mov x4, xzr");                             // null associative-array payloads use a zero high word
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Resource(_)
        | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(value, "x3")?;
            ctx.emitter.instruction("mov x4, xzr");                             // scalar associative-array payloads leave the high value word empty
        }
        // A tag-10 entry owns its descriptor (the hash free path releases it), so a borrowed
        // closure read from a local must be retained, exactly like the typed-callable arm.
        PhpType::Callable => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, value_ty)?;
            ctx.emitter.instruction("mov x3, x0");                              // preserve the raw callable descriptor tag with its retained payload
            ctx.emitter.instruction("mov x4, xzr");                             // callable descriptors leave the high payload word empty
        }
        PhpType::Str => {
            ctx.load_string_value_to_regs(value, "x1", "x2")?;
            super::ownership::persist_loaded_string(ctx, value)?;
            ctx.emitter.instruction("mov x3, x1");                              // pass the owned string pointer as the hash value low word
            ctx.emitter.instruction("mov x4, x2");                              // pass the owned string length as the hash value high word
        }
        other if other.is_refcounted() => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, other)?;
            ctx.emitter.instruction("mov x3, x0");                              // pass the retained pointer-backed payload as the hash value low word
            ctx.emitter.instruction("mov x4, xzr");                             // pointer-backed hash values leave the high value word empty
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "mixed hash_set value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Materializes a concrete payload for a Mixed-capable x86_64 hash entry.
fn materialize_hash_concrete_value_x86_64(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    match value_ty {
        PhpType::Void | PhpType::Never => {
            ctx.emitter.instruction("xor rcx, rcx");                            // null associative-array payloads use a zero low word
            ctx.emitter.instruction("xor r8, r8");                              // null associative-array payloads use a zero high word
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Resource(_)
        | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(value, "rcx")?;
            ctx.emitter.instruction("xor r8, r8");                              // scalar associative-array payloads leave the high value word empty
        }
        // A tag-10 entry owns its descriptor, so a borrowed closure must be retained.
        PhpType::Callable => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, value_ty)?;
            ctx.emitter.instruction("mov rcx, rax");                            // preserve the raw callable descriptor tag with its retained payload
            ctx.emitter.instruction("xor r8, r8");                              // callable descriptors leave the high payload word empty
        }
        PhpType::Str => {
            ctx.load_string_value_to_regs(value, "rax", "rdx")?;
            super::ownership::persist_loaded_string(ctx, value)?;
            ctx.emitter.instruction("mov rcx, rax");                            // pass the owned string pointer as the hash value low word
            ctx.emitter.instruction("mov r8, rdx");                             // pass the owned string length as the hash value high word
        }
        other if other.is_refcounted() => {
            ctx.load_value_to_result(value)?;
            retain_hash_refcounted_value_if_borrowed(ctx, value, other)?;
            ctx.emitter.instruction("mov rcx, rax");                            // pass the retained pointer-backed payload as the hash value low word
            ctx.emitter.instruction("xor r8, r8");                              // pointer-backed hash values leave the high value word empty
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "mixed hash_set value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Reports whether a successful hash lookup can materialize a value of this PHP type.
///
/// Mirrors the arms of [`emit_hash_get_success_aarch64`] and its x86_64 twin. Hash storage has no
/// representation for the types this rejects, and `hash_set` has no arm for them either — so no
/// value of such a type can be inside a hash to begin with. Callers that emit a promoted-storage
/// read *speculatively* — an `Array(_)`-typed local may be hash-backed at runtime, so the read is
/// emitted behind a storage-kind branch — must gate on this: for an unrepresentable element type
/// the branch is not merely unreachable, it fails the whole compilation. `?int` (`TaggedScalar`)
/// is the case that exposed this.
pub(super) fn hash_get_supports_value_type(value_ty: &PhpType) -> bool {
    matches!(
        value_ty,
        PhpType::Int
            | PhpType::Bool
            | PhpType::Callable
            | PhpType::Float
            | PhpType::Str
            | PhpType::Mixed
            | PhpType::Pointer(_)
            | PhpType::Buffer(_)
    ) || value_ty.is_refcounted()
}

/// Moves a successful AArch64 hash lookup payload into the canonical result registers.
pub(super) fn emit_hash_get_success_aarch64(
    ctx: &mut FunctionContext<'_>,
    value_ty: &PhpType,
    result_ty: &PhpType,
    for_write: bool,
) -> Result<()> {
    // An integer hash can hold PHP's `null` as a tag-8 entry (a promotable `array<int>` local
    // stores a null write that way); a nullable read returns it as the tagged null.
    let null_entry = (matches!(value_ty, PhpType::Int) && matches!(result_ty, PhpType::TaggedScalar))
        .then(|| (ctx.next_label("hash_get_null_entry"), ctx.next_label("hash_get_entry_done")));
    if let Some((null_label, _)) = &null_entry {
        ctx.emitter.instruction("cmp x3, #8");                                  // does the entry carry the runtime null tag?
        ctx.emitter.instruction(&format!("b.eq {null_label}"));                 // read a null entry as the tagged null
    }
    let result = emit_hash_get_success_aarch64_entry(ctx, value_ty, result_ty, for_write);
    if let Some((null_label, done_label)) = null_entry {
        ctx.emitter.instruction(&format!("b {done_label}"));                    // skip the null entry result
        ctx.emitter.label(&null_label);
        crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
        ctx.emitter.label(&done_label);
    }
    result
}

/// Moves a found AArch64 hash entry's payload into the canonical result registers.
fn emit_hash_get_success_aarch64_entry(
    ctx: &mut FunctionContext<'_>,
    value_ty: &PhpType,
    result_ty: &PhpType,
    for_write: bool,
) -> Result<()> {
    if !matches!(value_ty, PhpType::Mixed) {
        emit_hash_get_concrete_reference_payload_aarch64(ctx);
    }
    match value_ty {
        PhpType::Int
        | PhpType::Bool
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter.instruction("mov x0, x1");                              // move the borrowed hash scalar payload into the standard integer result
            if matches!(value_ty, PhpType::Callable) {
                abi::emit_incref_if_refcounted(ctx.emitter, value_ty);
            }
            if matches!(result_ty, PhpType::TaggedScalar) {
                crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
            }
        }
        PhpType::Float => {
            ctx.emitter.instruction("fmov d0, x1");                             // move the borrowed hash float bits into the standard float result
        }
        PhpType::Str => {}
        PhpType::Mixed => {
            emit_hash_get_mixed_success_aarch64(ctx, for_write);
        }
        other if other.is_refcounted() => {
            ctx.emitter.instruction("mov x0, x1");                              // return the borrowed pointer-backed hash payload
            abi::emit_incref_if_refcounted(ctx.emitter, other);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "hash_get value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Moves a successful x86_64 hash lookup payload into the canonical result registers.
pub(super) fn emit_hash_get_success_x86_64(
    ctx: &mut FunctionContext<'_>,
    value_ty: &PhpType,
    result_ty: &PhpType,
    for_write: bool,
) -> Result<()> {
    // An integer hash can hold PHP's `null` as a tag-8 entry (a promotable `array<int>` local
    // stores a null write that way); a nullable read returns it as the tagged null.
    let null_entry = (matches!(value_ty, PhpType::Int) && matches!(result_ty, PhpType::TaggedScalar))
        .then(|| (ctx.next_label("hash_get_null_entry"), ctx.next_label("hash_get_entry_done")));
    if let Some((null_label, _)) = &null_entry {
        ctx.emitter.instruction("cmp rcx, 8");                                  // does the entry carry the runtime null tag?
        ctx.emitter.instruction(&format!("je {null_label}"));                   // read a null entry as the tagged null
    }
    let result = emit_hash_get_success_x86_64_entry(ctx, value_ty, result_ty, for_write);
    if let Some((null_label, done_label)) = null_entry {
        ctx.emitter.instruction(&format!("jmp {done_label}"));                  // skip the null entry result
        ctx.emitter.label(&null_label);
        crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
        ctx.emitter.label(&done_label);
    }
    result
}

/// Moves a found x86_64 hash entry's payload into the canonical result registers.
fn emit_hash_get_success_x86_64_entry(
    ctx: &mut FunctionContext<'_>,
    value_ty: &PhpType,
    result_ty: &PhpType,
    for_write: bool,
) -> Result<()> {
    if !matches!(value_ty, PhpType::Mixed) {
        emit_hash_get_concrete_reference_payload_x86_64(ctx);
    }
    match value_ty {
        PhpType::Int
        | PhpType::Bool
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter.instruction("mov rax, rdi");                            // move the borrowed hash scalar payload into the standard integer result
            if matches!(value_ty, PhpType::Callable) {
                abi::emit_incref_if_refcounted(ctx.emitter, value_ty);
            }
            if matches!(result_ty, PhpType::TaggedScalar) {
                crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
            }
        }
        PhpType::Float => {
            ctx.emitter.instruction("movq xmm0, rdi");                          // move the borrowed hash float bits into the standard float result
        }
        PhpType::Str => {
            ctx.emitter.instruction("mov rax, rdi");                            // move the borrowed hash string pointer into the standard string result
            ctx.emitter.instruction("mov rdx, rsi");                            // move the borrowed hash string length into the paired string result
        }
        PhpType::Mixed => {
            emit_hash_get_mixed_success_x86_64(ctx, for_write);
        }
        other if other.is_refcounted() => {
            ctx.emitter.instruction("mov rax, rdi");                            // return the borrowed pointer-backed hash payload
            abi::emit_incref_if_refcounted(ctx.emitter, other);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "hash_get value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Unboxes an AArch64 reference entry before a statically concrete hash read.
///
/// Persistent reference entries can still be read through an earlier concrete SSA value.
/// `__rt_hash_get` exposes a reference cell as tag 7 plus its box pointer, so concrete consumers
/// must recover the payload registers first.
fn emit_hash_get_concrete_reference_payload_aarch64(ctx: &mut FunctionContext<'_>) {
    let concrete = ctx.next_label("hash_get_concrete_payload");
    ctx.emitter.instruction("cmp x3, #7");                                      // detect a boxed payload returned through a reference entry
    ctx.emitter.instruction(&format!("b.ne {}", concrete));                     // ordinary typed entries already use the concrete payload ABI
    ctx.emitter.instruction("mov x0, x1");                                      // pass the boxed Mixed pointer to the unbox helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.label(&concrete);
}

/// Unboxes an x86_64 reference entry before a statically concrete hash read.
fn emit_hash_get_concrete_reference_payload_x86_64(ctx: &mut FunctionContext<'_>) {
    let concrete = ctx.next_label("hash_get_concrete_payload");
    ctx.emitter.instruction("cmp rcx, 7");                                      // detect a boxed payload returned through a reference entry
    ctx.emitter.instruction(&format!("jne {}", concrete));                      // ordinary typed entries already use the concrete payload ABI
    ctx.emitter.instruction("mov rax, rdi");                                    // pass the boxed Mixed pointer to the unbox helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.instruction("mov rsi, rdx");                                    // restore hash-get's high payload register for the common result path
    ctx.emitter.label(&concrete);
}

/// Materializes a successful AArch64 Mixed hash lookup as a boxed Mixed result.
fn emit_hash_get_mixed_success_aarch64(ctx: &mut FunctionContext<'_>, for_write: bool) {
    let box_label = ctx.next_label("hash_get_mixed_box");
    let ref_label = ctx.next_label("hash_get_mixed_ref");
    let ref_box_label = ctx.next_label("hash_get_mixed_ref_box");
    let ref_string_label = ctx.next_label("hash_get_mixed_ref_string");
    let ref_mixed_label = ctx.next_label("hash_get_mixed_ref_mixed");
    let done_label = ctx.next_label("hash_get_mixed_done");
    ctx.emitter.instruction("cmp x3, #7");                                      // check whether the entry already stores a boxed Mixed cell
    ctx.emitter.instruction(&format!("b.ne {}", box_label));                    // box concrete per-entry payloads before returning them as Mixed
    ctx.emitter.instruction("mov x0, x1");                                      // load the boxed Mixed pointer stored in the hash entry
    if for_write {
        abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    } else {
        // A zero payload word has no marker tag to inspect: it clones as a boxed null.
        let clone_label = ctx.next_label("hash_get_mixed_clone");
        ctx.emitter.instruction(&format!("cbz x0, {}", clone_label));           // a null boxed entry has no tag word to read
        ctx.emitter.instruction("ldr x9, [x0]");                                // inspect boxed entries before cloning a stored reference marker
        ctx.emitter.instruction(&format!("cmp x9, #{}", INVOKER_ARG_REF_CELL_TAG));  // detect borrowed invoker reference markers
        ctx.emitter.instruction(&format!("b.eq {}", ref_label));                // dereference the marker instead of exposing it as a PHP value
        ctx.emitter.instruction(&format!("cmp x9, #{}", ARRAY_GLOBAL_REF_CELL_TAG));  // detect owning request-global reference markers
        ctx.emitter.instruction(&format!("b.eq {}", ref_label));                // both marker kinds share the same ref-cell payload layout
        ctx.emitter.instruction(&format!("cmp x9, #{}", ARRAY_LOCAL_REF_CELL_TAG));  // detect owning local reference markers
        ctx.emitter.instruction(&format!("b.eq {}", ref_label));                // every marker kind shares the same ref-cell payload layout
        ctx.emitter.label(&clone_label);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");                  // detach values while preserving shared PHP resource identity
        ctx.emitter.instruction(&format!("b {}", done_label));                  // skip the marker-only dereference path
        ctx.emitter.label(&ref_label);
        ctx.emitter.instruction("ldr x10, [x0, #8]");                           // load the referenced storage address carried by the marker
        ctx.emitter.instruction("ldr x9, [x0, #16]");                           // load the referenced value's runtime tag
        ctx.emitter.instruction("ldr x1, [x10]");                               // load its low payload word
        ctx.emitter.instruction("mov x2, #0");                                  // non-string referenced values have no high payload word
        ctx.emitter.instruction("cmp x9, #7");                                  // does the referenced storage hold a boxed Mixed handle?
        ctx.emitter.instruction(&format!("b.eq {}", ref_mixed_label));          // clone the nested cell directly
        ctx.emitter.instruction("cmp x9, #1");                                  // does the referenced storage hold a string pair?
        ctx.emitter.instruction(&format!("b.eq {}", ref_string_label));         // load its length before boxing
        ctx.emitter.label(&ref_box_label);
        ctx.emitter.instruction("mov x0, x9");                                  // pass the referenced runtime tag to the boxing helper
        abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");             // materialize an ordinary PHP-visible Mixed result
        ctx.emitter.instruction(&format!("b {}", done_label));                  // join the ordinary boxed-entry path
        ctx.emitter.label(&ref_string_label);
        ctx.emitter.instruction("ldr x2, [x10, #8]");                           // load the referenced string length
        ctx.emitter.instruction(&format!("b {}", ref_box_label));               // box the complete string pair
        ctx.emitter.label(&ref_mixed_label);
        ctx.emitter.instruction("mov x0, x1");                                  // pass the referenced boxed Mixed handle to the clone helper
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");                  // detach the referenced value for a read
    }
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip on-demand boxing for already boxed entries
    ctx.emitter.label(&box_label);
    ctx.emitter.instruction("mov x0, x3");                                      // pass the concrete entry tag to the Mixed boxing helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    ctx.emitter.label(&done_label);
}

/// Materializes a successful x86_64 Mixed hash lookup as a boxed Mixed result.
fn emit_hash_get_mixed_success_x86_64(ctx: &mut FunctionContext<'_>, for_write: bool) {
    let box_label = ctx.next_label("hash_get_mixed_box");
    let ref_label = ctx.next_label("hash_get_mixed_ref");
    let ref_box_label = ctx.next_label("hash_get_mixed_ref_box");
    let ref_string_label = ctx.next_label("hash_get_mixed_ref_string");
    let ref_mixed_label = ctx.next_label("hash_get_mixed_ref_mixed");
    let done_label = ctx.next_label("hash_get_mixed_done");
    ctx.emitter.instruction("cmp rcx, 7");                                      // check whether the entry already stores a boxed Mixed cell
    ctx.emitter.instruction(&format!("jne {}", box_label));                     // box concrete per-entry payloads before returning them as Mixed
    ctx.emitter.instruction("mov rax, rdi");                                    // load the boxed Mixed pointer stored in the hash entry
    if for_write {
        abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    } else {
        // A zero payload word has no marker tag to inspect: it clones as a boxed null.
        let clone_label = ctx.next_label("hash_get_mixed_clone");
        ctx.emitter.instruction("test rax, rax");                               // is the boxed entry pointer null?
        ctx.emitter.instruction(&format!("jz {}", clone_label));                // a null boxed entry has no tag word to read
        ctx.emitter.instruction("mov r11, QWORD PTR [rax]");                    // inspect boxed entries before cloning a stored reference marker
        ctx.emitter.instruction(&format!("cmp r11, {}", INVOKER_ARG_REF_CELL_TAG));  // detect borrowed invoker reference markers
        ctx.emitter.instruction(&format!("je {}", ref_label));                  // dereference the marker instead of exposing it as a PHP value
        ctx.emitter.instruction(&format!("cmp r11, {}", ARRAY_GLOBAL_REF_CELL_TAG));  // detect owning request-global reference markers
        ctx.emitter.instruction(&format!("je {}", ref_label));                  // both marker kinds share the same ref-cell payload layout
        ctx.emitter.instruction(&format!("cmp r11, {}", ARRAY_LOCAL_REF_CELL_TAG));  // detect owning local reference markers
        ctx.emitter.instruction(&format!("je {}", ref_label));                  // every marker kind shares the same ref-cell payload layout
        ctx.emitter.label(&clone_label);
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");                  // detach values while preserving shared PHP resource identity
        ctx.emitter.instruction(&format!("jmp {}", done_label));                // skip the marker-only dereference path
        ctx.emitter.label(&ref_label);
        ctx.emitter.instruction("mov r10, QWORD PTR [rax + 8]");                // load the referenced storage address carried by the marker
        ctx.emitter.instruction("mov r11, QWORD PTR [rax + 16]");               // load the referenced value's runtime tag
        ctx.emitter.instruction("mov rdi, QWORD PTR [r10]");                    // load its low payload word
        ctx.emitter.instruction("xor rsi, rsi");                                // non-string referenced values have no high payload word
        ctx.emitter.instruction("cmp r11, 7");                                  // does the referenced storage hold a boxed Mixed handle?
        ctx.emitter.instruction(&format!("je {}", ref_mixed_label));            // clone the nested cell directly
        ctx.emitter.instruction("cmp r11, 1");                                  // does the referenced storage hold a string pair?
        ctx.emitter.instruction(&format!("je {}", ref_string_label));           // load its length before boxing
        ctx.emitter.label(&ref_box_label);
        ctx.emitter.instruction("mov rax, r11");                                // pass the referenced runtime tag to the boxing helper
        abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");             // materialize an ordinary PHP-visible Mixed result
        ctx.emitter.instruction(&format!("jmp {}", done_label));                // join the ordinary boxed-entry path
        ctx.emitter.label(&ref_string_label);
        ctx.emitter.instruction("mov rsi, QWORD PTR [r10 + 8]");                // load the referenced string length
        ctx.emitter.instruction(&format!("jmp {}", ref_box_label));             // box the complete string pair
        ctx.emitter.label(&ref_mixed_label);
        ctx.emitter.instruction("mov rax, rdi");                                // pass the referenced boxed Mixed handle to the clone helper
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");                  // detach the referenced value for a read
    }
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip on-demand boxing for already boxed entries
    ctx.emitter.label(&box_label);
    ctx.emitter.instruction("mov rax, rcx");                                    // pass the concrete entry tag to the Mixed boxing helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    ctx.emitter.label(&done_label);
}

/// Returns an owned boxed hash entry for a nested write, promoting a typed entry in place first.
fn emit_hash_get_mixed_for_write_aarch64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
) -> Result<()> {
    let boxed = ctx.next_label("hash_get_write_boxed");
    let done = ctx.next_label("hash_get_write_done");
    abi::emit_call_label(ctx.emitter, "__rt_deref_if_reference");
    ctx.emitter.instruction("cmp x3, #7");                                      // does the hash already store a boxed Mixed cell?
    ctx.emitter.instruction(&format!("b.eq {}", boxed));                        // retain the existing cell without changing its identity
    ctx.emitter.instruction("mov x0, x3");                                      // pass the typed runtime tag to the Mixed boxing helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_push_reg(ctx.emitter, "x0");
    abi::emit_push_reg(ctx.emitter, "x0");
    materialize_hash_key_aarch64_with(ctx, key, HashKeyNormalization::PhpAlreadyDiagnosed)?;
    abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
    ctx.load_value_to_reg(hash, "x0")?;
    abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
    abi::emit_pop_reg(ctx.emitter, "x3");
    ctx.emitter.instruction("mov x4, xzr");                                     // boxed Mixed entries do not use a high payload word
    ctx.emitter.instruction("mov x5, #7");                                      // runtime value tag 7 stores the promoted boxed cell
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    abi::emit_pop_reg(ctx.emitter, "x0");
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the already-boxed retain path
    ctx.emitter.label(&boxed);
    ctx.emitter.instruction("mov x0, x1");                                      // load the boxed Mixed pointer stored in the hash entry
    // An element reference marker `{12|13, storage, source_tag}` over a boxed Mixed cell is
    // followed to the cell's own box: the nested write must land in the variable the element
    // aliases, and a write fetched through the marker itself was dropped.
    let plain = ctx.next_label("hash_get_write_plain");
    let marker = ctx.next_label("hash_get_write_marker");
    ctx.emitter.instruction(&format!("cbz x0, {}", plain));                     // an empty entry has no marker tag to read
    ctx.emitter.instruction("ldr x9, [x0]");                                    // inspect the stored box's tag
    ctx.emitter.instruction(&format!("cmp x9, #{}", ARRAY_GLOBAL_REF_CELL_TAG)); // is it an owning global reference marker?
    ctx.emitter.instruction(&format!("b.eq {}", marker));                       // follow the marker to the referenced cell
    ctx.emitter.instruction(&format!("cmp x9, #{}", ARRAY_LOCAL_REF_CELL_TAG)); // is it an owning local reference marker?
    ctx.emitter.instruction(&format!("b.ne {}", plain));                        // ordinary boxes are retained as they stand
    ctx.emitter.label(&marker);
    ctx.emitter.instruction("ldr x9, [x0, #16]");                              // load the runtime tag of the referenced storage
    ctx.emitter.instruction("cmp x9, #7");                                      // does the referenced storage hold a boxed Mixed?
    ctx.emitter.instruction(&format!("b.ne {}", plain));                        // typed storage keeps the marker for its own writers
    ctx.emitter.instruction("ldr x9, [x0, #8]");                                // load the referenced storage address
    ctx.emitter.instruction("ldr x0, [x9]");                                    // borrow the box every alias of the variable shares
    ctx.emitter.label(&plain);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    ctx.emitter.label(&done);
    Ok(())
}

/// Returns an owned boxed hash entry for a nested write on x86_64, promoting typed storage first.
fn emit_hash_get_mixed_for_write_x86_64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
) -> Result<()> {
    let boxed = ctx.next_label("hash_get_write_boxed");
    let done = ctx.next_label("hash_get_write_done");
    abi::emit_call_label(ctx.emitter, "__rt_deref_if_reference");
    ctx.emitter.instruction("cmp rcx, 7");                                      // does the hash already store a boxed Mixed cell?
    ctx.emitter.instruction(&format!("je {}", boxed));                          // retain the existing cell without changing its identity
    ctx.emitter.instruction("mov rax, rcx");                                    // pass the typed runtime tag to the Mixed boxing helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    abi::emit_push_reg(ctx.emitter, "rax");
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_pop_reg(ctx.emitter, "rax");
    abi::emit_push_reg(ctx.emitter, "rax");
    abi::emit_push_reg(ctx.emitter, "rax");
    materialize_hash_key_x86_64_with(ctx, key, HashKeyNormalization::PhpAlreadyDiagnosed)?;
    abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
    ctx.load_value_to_reg(hash, "rdi")?;
    abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
    abi::emit_pop_reg(ctx.emitter, "rcx");
    ctx.emitter.instruction("xor r8, r8");                                      // boxed Mixed entries do not use a high payload word
    ctx.emitter.instruction("mov r9, 7");                                       // runtime value tag 7 stores the promoted boxed cell
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    abi::emit_pop_reg(ctx.emitter, "rax");
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the already-boxed retain path
    ctx.emitter.label(&boxed);
    ctx.emitter.instruction("mov rax, rdi");                                    // load the boxed Mixed pointer stored in the hash entry
    // Follow an element reference marker over a boxed Mixed cell to the cell's own box, as the
    // AArch64 form does: a nested write fetched through the marker itself was dropped.
    let plain = ctx.next_label("hash_get_write_plain");
    let marker = ctx.next_label("hash_get_write_marker");
    ctx.emitter.instruction("test rax, rax");                                   // an empty entry has no marker tag to read
    ctx.emitter.instruction(&format!("jz {}", plain));                          // skip the marker inspection for it
    ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                        // inspect the stored box's tag
    ctx.emitter.instruction(&format!("cmp r10, {}", ARRAY_GLOBAL_REF_CELL_TAG)); // is it an owning global reference marker?
    ctx.emitter.instruction(&format!("je {}", marker));                         // follow the marker to the referenced cell
    ctx.emitter.instruction(&format!("cmp r10, {}", ARRAY_LOCAL_REF_CELL_TAG)); // is it an owning local reference marker?
    ctx.emitter.instruction(&format!("jne {}", plain));                         // ordinary boxes are retained as they stand
    ctx.emitter.label(&marker);
    ctx.emitter.instruction("cmp QWORD PTR [rax + 16], 7");                     // does the referenced storage hold a boxed Mixed?
    ctx.emitter.instruction(&format!("jne {}", plain));                         // typed storage keeps the marker for its own writers
    ctx.emitter.instruction("mov r10, QWORD PTR [rax + 8]");                    // load the referenced storage address
    ctx.emitter.instruction("mov rax, QWORD PTR [r10]");                        // borrow the box every alias of the variable shares
    ctx.emitter.label(&plain);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits the miss fallback in the result shape expected by the associative-array value type.
///
/// `miss_reads_as_null` is true for the *silent* read variants — the ones `??`, `isset()` and
/// `empty()` lower to — where the caller goes on to ask whether the read produced PHP null.
/// Only those get the float null marker; a warned read keeps materializing `0.0` so a plain
/// `$a[$missing]` in value position renders as it always has (issue: float misses had no
/// marker at all, so `$a[$missing] ?? $d` took the *value* branch and yielded `0`).
fn emit_hash_get_miss(ctx: &mut FunctionContext<'_>, value_ty: &PhpType, miss_reads_as_null: bool) {
    match value_ty {
        PhpType::TaggedScalar => {
            crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
        }
        PhpType::Float if miss_reads_as_null => {
            crate::codegen::sentinels::emit_float_null_sentinel(ctx.emitter);
        }
        PhpType::Float => match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("fmov d0, xzr");                        // materialize a stable zero float for a missing associative-array read
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("xorpd xmm0, xmm0");                    // materialize a stable zero float for a missing associative-array read
            }
        },
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_load_int_immediate(
                ctx.emitter,
                ptr_reg,
                crate::codegen::NULL_SENTINEL,
            );
            abi::emit_load_int_immediate(ctx.emitter, len_reg, 0);
        }
        PhpType::Mixed => match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_load_int_immediate(ctx.emitter, "x0", 8);
                abi::emit_load_int_immediate(ctx.emitter, "x1", 0);
                abi::emit_load_int_immediate(ctx.emitter, "x2", 0);
                abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            }
            Arch::X86_64 => {
                abi::emit_load_int_immediate(ctx.emitter, "rax", 8);
                abi::emit_load_int_immediate(ctx.emitter, "rdi", 0);
                abi::emit_load_int_immediate(ctx.emitter, "rsi", 0);
                abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            }
        },
        // A missing pointer value reads as the null pointer word, which is PHP null there; a
        // missing buffer value reads as handle 0, which every buffer operation rejects.
        PhpType::Pointer(_) | PhpType::Buffer(_) => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
        _ => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                0x7fff_ffff_ffff_fffe,
            );
        }
    }
}

/// Returns the runtime value tag for a hash allocation result type.
fn hash_value_type_tag(hash_ty: &PhpType) -> Result<i64> {
    match hash_ty.codegen_repr() {
        PhpType::AssocArray { value, .. } => {
            Ok(crate::codegen::runtime_value_tag(&hash_bucket_value_type(&value)) as i64)
        }
        other => Err(CodegenIrError::unsupported(format!(
            "hash_new result PHP type {:?}",
            other
        ))),
    }
}

/// Returns the static value type for an associative-array operand.
fn assoc_value_type(hash_ty: &PhpType, inst: &Instruction) -> Result<PhpType> {
    match hash_ty.codegen_repr() {
        PhpType::AssocArray { value, .. } => Ok(hash_bucket_value_type(&value)),
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            inst.op.name(),
            other
        ))),
    }
}

/// Returns the storage shape a hash bucket can actually hold for an element type.
///
/// A hash carries ONE static value tag for the whole table and stores each entry as two payload
/// words. `TaggedScalar` is the one element type with no such shape: a nullable scalar keeps its
/// runtime tag in a REGISTER beside the payload, which a bucket has nowhere to put. Its storage
/// shape is therefore the boxed `Mixed` cell, exactly as `hash_set_value_tag` already decides for
/// the value side.
///
/// Deriving that here — where the bucket shape itself is read — is what keeps allocation, the
/// per-entry tag, value materialization and the read side agreeing. Without it `["a" => $x]` with
/// a `?int` `$x` reached `runtime_value_tag(TaggedScalar)` and PANICKED the compiler at
/// `hash_new`; giving `hash_new` the Mixed tag alone would only move the failure to `hash_set`,
/// which would then see `TaggedScalar` storage and refuse the entry.
pub(in crate::codegen::lower_inst) fn hash_bucket_value_type(value: &PhpType) -> PhpType {
    match value.codegen_repr() {
        PhpType::TaggedScalar => PhpType::Mixed,
        other => other,
    }
}

/// Verifies that a hash opcode receives an associative array.
fn require_hash(ty: PhpType, inst: &Instruction) -> Result<()> {
    if matches!(ty.codegen_repr(), PhpType::AssocArray { .. }) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        inst.op.name(),
        ty
    )))
}

/// Rejects hash-get result shapes that do not match the lowered hash value type.
fn require_hash_get_result(value_ty: &PhpType, inst: &Instruction) -> Result<()> {
    let result_ty = inst.result_php_type.codegen_repr();
    if crate::codegen::sentinels::null_repr_is_tagged()
        && matches!(value_ty, PhpType::Int)
        && result_ty == PhpType::TaggedScalar
    {
        return Ok(());
    }
    if matches!(
        value_ty,
            PhpType::Int | PhpType::Bool | PhpType::Callable | PhpType::Float | PhpType::Str | PhpType::Mixed
    ) && (result_ty == *value_ty || result_ty == PhpType::Mixed)
    {
        return Ok(());
    }
    // A pointer value is one raw word whatever its target tag.
    if matches!((value_ty, &result_ty), (PhpType::Pointer(_), PhpType::Pointer(_))) {
        return Ok(());
    }
    // A buffer handle is one raw word too, boxed like an integer for a `mixed` result.
    if matches!(value_ty, PhpType::Buffer(_))
        && (result_ty == *value_ty || result_ty == PhpType::Mixed)
    {
        return Ok(());
    }
    if value_ty.is_refcounted() && result_ty == *value_ty {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "hash_get value PHP type {:?} with result PHP type {:?}",
        value_ty, inst.result_php_type
    )))
}

/// Verifies that `hash_to_mixed` produces a Mixed-valued associative array.
fn require_hash_to_mixed_result(result_ty: &PhpType, inst: &Instruction) -> Result<()> {
    match result_ty {
        PhpType::AssocArray { value, .. } if value.codegen_repr() == PhpType::Mixed => Ok(()),
        other => Err(CodegenIrError::unsupported(format!(
            "{} result PHP type {:?}",
            inst.op.name(),
            other
        ))),
    }
}

/// Verifies that a hash-union opcode produces associative-array storage.
fn require_hash_union_result(result_ty: &PhpType, inst: &Instruction) -> Result<PhpType> {
    match result_ty {
        PhpType::AssocArray { value, .. } => Ok(value.codegen_repr()),
        other => Err(CodegenIrError::unsupported(format!(
            "{} result PHP type {:?}",
            inst.op.name(),
            other
        ))),
    }
}

/// Verifies that a cross-array union operand uses indexed-array storage.
fn require_indexed_union_array_operand(ty: PhpType, inst: &Instruction) -> Result<()> {
    if matches!(ty.codegen_repr(), PhpType::Array(_)) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} array operand PHP type {:?}",
        inst.op.name(),
        ty
    )))
}

/// Converts a just-returned hash union result to boxed Mixed entries when required.
fn convert_hash_union_result_to_mixed_if_needed(
    ctx: &mut FunctionContext<'_>,
    result_value_ty: &PhpType,
) {
    if result_value_ty != &PhpType::Mixed {
        return;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the hash result to the Mixed-entry conversion helper
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
        }
    }
}

/// Rejects hash write payload types that do not have Phase 04 storage lowering yet.
fn require_supported_hash_value(
    value_ty: PhpType,
    storage_value_ty: &PhpType,
    inst: &Instruction,
) -> Result<PhpType> {
    // A `?ptr<T>` reaches `mixed` storage as its declared union and is boxed there.
    if crate::types::is_nullable_pointer_type(&value_ty)
        && matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable)
    {
        return Ok(value_ty);
    }
    let value_ty = value_ty.codegen_repr();
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable)
        && (matches!(
            value_ty,
            PhpType::Int
                | PhpType::Bool
                | PhpType::Callable
                | PhpType::Float
                | PhpType::Str
                | PhpType::Void
                | PhpType::Mixed
                | PhpType::TaggedScalar
                | PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Iterable
                | PhpType::Object(_)
                | PhpType::Pointer(_)
                | PhpType::Buffer(_)
        ))
    {
        return Ok(value_ty);
    }
    if matches!(
        value_ty,
        PhpType::Int
            | PhpType::Bool
            | PhpType::Callable
            | PhpType::Float
            | PhpType::Str
            | PhpType::Pointer(_)
            | PhpType::Buffer(_)
    ) {
        return Ok(value_ty);
    }
    if matches!(value_ty, PhpType::Void) && matches!(storage_value_ty, PhpType::Void) {
        return Ok(value_ty);
    }
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_))
        && matches!(
            storage_value_ty.codegen_repr(),
            PhpType::Int | PhpType::Bool | PhpType::Float | PhpType::Str
        )
    {
        return Ok(value_ty);
    }
    // A nullable inline scalar narrows into an int entry (see `materialize_hash_value_*`).
    if value_ty == PhpType::TaggedScalar && storage_value_ty.codegen_repr() == PhpType::Int {
        return Ok(value_ty);
    }
    if hash_refcounted_value_matches_storage(&value_ty, storage_value_ty) {
        return Ok(value_ty);
    }
    Err(CodegenIrError::unsupported(format!(
        "{} value PHP type {:?}",
        inst.op.name(),
        value_ty
    )))
}

/// Returns the capacity immediate attached to a hash allocation.
fn expect_capacity(inst: &Instruction) -> Result<u32> {
    match inst.immediate {
        Some(Immediate::Capacity(capacity)) => Ok(capacity),
        _ => Err(CodegenIrError::invalid_module(format!(
            "{} missing capacity immediate",
            inst.op.name()
        ))),
    }
}

/// Promotes one associative-array element to a managed reference cell.
///
/// The runtime returns both a possibly relocated hash and the shared cell pointer. The hash is
/// written back to its receiver place before the cell becomes this instruction's SSA result.
pub(super) fn lower_hash_ref_element(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    require_hash(ctx.value_php_type(hash)?, inst)?;
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            materialize_hash_key_aarch64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            ctx.load_value_to_reg(hash, "x0")?;
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_call_label(ctx.emitter, "__rt_hash_ref_element");
            abi::emit_push_reg(ctx.emitter, "x1");
            ctx.store_result_value(hash)?;
            receiver.store_back_value(ctx, hash)?;
            ctx.writeback_global_array_source(hash)?;
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            materialize_hash_key_x86_64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.load_value_to_reg(hash, "rdi")?;
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_call_label(ctx.emitter, "__rt_hash_ref_element");
            abi::emit_push_reg(ctx.emitter, "rdx");
            ctx.store_result_value(hash)?;
            receiver.store_back_value(ctx, hash)?;
            ctx.writeback_global_array_source(hash)?;
            abi::emit_pop_reg(ctx.emitter, "rax");
        }
    }
    if matches!(
        ctx.value_php_type(hash)?.codegen_repr(),
        PhpType::AssocArray { value, .. } if value.codegen_repr() == PhpType::Mixed
    ) {
        emit_box_vivified_hash_ref_cell(ctx);
    }
    store_if_result(ctx, inst)
}

/// Lowers `ElemRefCell`: makes `container[key]` a reference in place and yields its cell.
///
/// Same protocol as `lower_hash_ref_element`: the runtime returns the container to store back
/// (split, vivified, or promoted from indexed to hash storage) with the cell, and the container
/// is republished to the operand's place before the cell becomes the result.
pub(super) fn lower_elem_ref_cell(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let container = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let receiver = ReceiverPlace::resolve(ctx, container)?;
    // A boxed container is mutated inside its box (and a null one vivified into a new box).
    let helper = if matches!(
        ctx.value_php_type(container)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        "__rt_mixed_elem_ref_cell"
    } else {
        "__rt_elem_ref_cell"
    };
    // `__rt_elem_ref_cell` splits a shared container under the `ensure_unique` convention, which
    // drops the caller's owner, so the receiver is prepared the way every consuming mutator's
    // is. A ref-cell receiver's store-back retires the cell's previous occupant: without the
    // separate owner added here the shared container lost two references (`$copy = S::$items;
    // $r =& S::$items[0];` freed the hash under `$copy`). A Mixed-widened local's box is retired
    // so the unboxed load is the container's only owner: left in place, the load's own
    // reference made every container look shared, the helper split a private copy, and the
    // store-back replaced the box without releasing it (`$r = &$o[0]; $o[0]["k"] = 1;` leaked
    // `$o` whole).
    if helper == "__rt_elem_ref_cell" {
        receiver.prepare_consuming_storeback(ctx, container)?;
    } else if matches!(receiver, ReceiverPlace::RefCell(_)) {
        // The boxed helper drops the box it was handed whenever it replaces it (a null box
        // vivified into an array, a shared box swapped for a private one), and the ref-cell
        // write-back below retires the cell's previous occupant again. The cell's load is only a
        // borrowed view, so without a separate owner for the helper to consume the same box was
        // released twice: `$r = &$nested['x']['y']` on a missing `x` freed the null box the cell
        // still pointed at, which is where the heap-debug "bad refcount" and the lost write came
        // from. The retain also makes a sole holder look shared, so the helper republishes into
        // a private box and the write-back retires the original.
        receiver.prepare_consuming_storeback(ctx, container)?;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            materialize_hash_key_aarch64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            ctx.load_value_to_reg(container, "x0")?;
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_call_label(ctx.emitter, helper);
            abi::emit_push_reg(ctx.emitter, "x1");
            ctx.store_result_value(container)?;
            receiver.store_back_value(ctx, container)?;
            ctx.writeback_global_array_source(container)?;
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            materialize_hash_key_x86_64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.load_value_to_reg(container, "rdi")?;
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_call_label(ctx.emitter, helper);
            abi::emit_push_reg(ctx.emitter, "rdx");
            ctx.store_result_value(container)?;
            receiver.store_back_value(ctx, container)?;
            ctx.writeback_global_array_source(container)?;
            abi::emit_pop_reg(ctx.emitter, "rax");
        }
    }
    store_if_result(ctx, inst)
}

/// Binds one associative-array element to an existing managed reference cell.
///
/// The runtime retains the cell, releases the previous bucket value, and returns the possibly
/// relocated hash for both receiver write-back and this instruction's SSA result.
pub(super) fn lower_hash_bind_ref_element(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let cell = expect_operand(inst, 2)?;
    require_hash(ctx.value_php_type(hash)?, inst)?;
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            materialize_hash_key_aarch64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            ctx.load_value_to_reg(hash, "x0")?;
            ctx.load_value_to_reg(cell, "x3")?;
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_call_label(ctx.emitter, "__rt_hash_bind_ref_element");
            abi::emit_push_reg(ctx.emitter, "x0");
            ctx.store_result_value(hash)?;
            receiver.store_back_value(ctx, hash)?;
            ctx.writeback_global_array_source(hash)?;
            abi::emit_pop_reg(ctx.emitter, "x0");
        }
        Arch::X86_64 => {
            materialize_hash_key_x86_64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.load_value_to_reg(hash, "rdi")?;
            ctx.load_value_to_reg(cell, "rcx")?;
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_call_label(ctx.emitter, "__rt_hash_bind_ref_element");
            abi::emit_push_reg(ctx.emitter, "rax");
            ctx.store_result_value(hash)?;
            receiver.store_back_value(ctx, hash)?;
            ctx.writeback_global_array_source(hash)?;
            abi::emit_pop_reg(ctx.emitter, "rax");
        }
    }
    store_if_result(ctx, inst)
}

/// Makes a freshly vivified reference cell of a MIXED-valued hash hold a boxed null.
///
/// A reference cell is `{ value@0, inner_tag@8 }`, and the alias local writes it in the hash's
/// value representation: for a Mixed-valued hash that is a box pointer at `+0`, leaving the tag
/// alone. Every existing element of such a hash is already a box (tag 7), but a missing key is
/// vivified as `(0, tag 0)`, so after `$r = &$h['new']; $r = $obj;` the hash read the box pointer
/// back as an integer. Symfony's `ContainerBuilder::addObjectResource()` caches every interface
/// reflector that way, and each cached reflector then answered `getInterfaces()` with garbage.
/// The cell pointer is in the integer result register on entry and on exit.
fn emit_box_vivified_hash_ref_cell(ctx: &mut FunctionContext<'_>) {
    let done = ctx.next_label("hash_ref_mixed_ready");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0, #8]");                           // load the reference cell's inner value-tag
            ctx.emitter.instruction("cmp x9, #7");                                 // a boxed Mixed element is already in the hash's representation
            ctx.emitter.instruction(&format!("b.eq {}", done));                    // keep existing boxed elements unchanged
            abi::emit_push_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("mov x0, #8");                                 // runtime value-tag 8 = null for the vivified element
            ctx.emitter.instruction("mov x1, xzr");                                // null carries no payload word
            ctx.emitter.instruction("mov x2, xzr");                                // null carries no high payload word
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            abi::emit_pop_reg(ctx.emitter, "x9");
            ctx.emitter.instruction("str x0, [x9]");                               // the cell now owns a boxed null
            ctx.emitter.instruction("mov x10, #7");                                // runtime value-tag 7 = boxed Mixed
            ctx.emitter.instruction("str x10, [x9, #8]");                          // record the boxed representation in the cell
            ctx.emitter.instruction("mov x0, x9");                                 // return the reference cell pointer again
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, QWORD PTR [rax + 8]");               // load the reference cell's inner value-tag
            ctx.emitter.instruction("cmp r10, 7");                                 // a boxed Mixed element is already in the hash's representation
            ctx.emitter.instruction(&format!("je {}", done));                      // keep existing boxed elements unchanged
            abi::emit_push_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov eax, 8");                                 // runtime value-tag 8 = null for the vivified element
            ctx.emitter.instruction("xor edi, edi");                               // null carries no payload word
            ctx.emitter.instruction("xor esi, esi");                               // null carries no high payload word
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
            abi::emit_pop_reg(ctx.emitter, "r10");
            ctx.emitter.instruction("mov QWORD PTR [r10], rax");                   // the cell now owns a boxed null
            ctx.emitter.instruction("mov QWORD PTR [r10 + 8], 7");                 // record the boxed representation in the cell
            ctx.emitter.instruction("mov rax, r10");                               // return the reference cell pointer again
            ctx.emitter.label(&done);
        }
    }
}

/// How a `HashSet` marked `Immediate::InPlacePropertyWrite` publishes into its property.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InPlaceProperty {
    /// The receiver IS the slot's container: mutate it and store the result pointer as-is.
    Direct,
    /// The read may not have been the slot's own pointer -- an eval context can route it through
    /// the overlay, and a reference slot holds its container behind a cell -- so the write keeps
    /// the retaining shape the lowering used to emit: own a reference across the mutation,
    /// publish through the retaining store, drop the reference.
    RoundTrip,
}
