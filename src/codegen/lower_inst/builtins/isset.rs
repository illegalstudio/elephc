//! Purpose:
//! Lowers PHP `isset()` in the EIR backend, including null checks, offset
//! existence probes, and scalar null-sentinel handling.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - Offset probes must inspect the source `StrCharAt`, `ArrayGet`, or `HashGet`
//!   producer because the ordinary read fallback erases missing-key information.

use crate::codegen::{abi, emit_box_current_value_as_mixed};
use crate::codegen::platform::Arch;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Instruction, Op, ValueDef, ValueId};
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::super::{expect_operand, predicates, store_if_result};

const RUNTIME_NULL_SENTINEL: i64 = 0x7fff_ffff_ffff_fffe;

/// Lowers `isset()` for values already evaluated by the EIR frontend.
pub(super) fn lower_isset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_min_arg_count(inst, "isset", 1)?;
    let false_label = ctx.next_label("isset_false");
    let done_label = ctx.next_label("isset_done");
    for value in inst.operands.iter().copied() {
        emit_isset_missing_result(ctx, value)?;
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &false_label);
    }
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&false_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    ctx.emitter.label(&done_label);
    if inst.result_php_type.codegen_repr() == PhpType::Mixed {
        emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    }
    store_if_result(ctx, inst)
}

/// Lowers an indexed-array offset probe into PHP `isset` truthiness.
pub(super) fn lower_array_isset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    emit_isset_array_offset_missing_result(ctx, inst)?;
    emit_present_result_from_missing_result(ctx);
    store_if_result(ctx, inst)
}

/// Lowers an associative-array offset probe into PHP `isset` truthiness.
pub(super) fn lower_hash_isset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    emit_isset_hash_offset_missing_result(ctx, inst)?;
    emit_present_result_from_missing_result(ctx);
    store_if_result(ctx, inst)
}

/// Converts the current 0/1 missing predicate into a 0/1 present predicate.
fn emit_present_result_from_missing_result(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // treat a non-missing offset as an isset-present result
            ctx.emitter.instruction("cset x0, eq");                             // return true only when the offset was present and non-null
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 0");                              // treat a non-missing offset as an isset-present result
            ctx.emitter.instruction("sete al");                                 // return true only when the offset was present and non-null
            ctx.emitter.instruction("movzx rax, al");                           // widen the present predicate into the integer result register
        }
    }
}

/// Emits 1 when an already-evaluated `isset` operand is null or missing.
fn emit_isset_missing_result(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    if let Some(inst) = source_instruction(ctx, value)? {
        // A receiver the read already released is freed storage: re-probing it answered
        // "missing" for a present key. The read's own result then carries the null answer.
        let receiver_dropped = matches!(
            inst.op,
            Op::ArrayGet | Op::ArrayGetSilent | Op::HashGet | Op::HashGetSilent
        ) && inst
            .operands
            .first()
            .is_some_and(|receiver| {
            inst.result
                .is_some_and(|read| ctx.receiver_released_since_definition(read, *receiver))
        });
        if receiver_dropped {
            return emit_loaded_isset_missing_result(ctx, value);
        }
        match inst.op {
            Op::StrCharAt => return emit_isset_string_offset_missing_result(ctx, &inst),
            Op::ArrayGet | Op::ArrayGetSilent => {
                return emit_isset_array_offset_missing_result(ctx, &inst)
            }
            Op::HashGet | Op::HashGetSilent => {
                return emit_isset_hash_offset_missing_result(ctx, &inst)
            }
            _ => {}
        }
    }
    emit_loaded_isset_missing_result(ctx, value)
}

/// Emits 1 when a loaded scalar, boxed Mixed, or null-like value is absent for `isset`.
fn emit_loaded_isset_missing_result(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    // A `?ptr<T>` is one pointer word where 0 is null, and a buffer handle one raw word where 0
    // is the missing element of a buffer array; neither is set when 0.
    let raw_ty = ctx.raw_value_php_type(value)?;
    if crate::types::is_nullable_pointer_type(&raw_ty) || matches!(raw_ty, PhpType::Buffer(_)) {
        ctx.load_value_to_result(value)?;
        super::emit_int_result_zero_bool(ctx);
        return Ok(());
    }
    match ctx.value_php_type(value)? {
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
            Ok(())
        }
        PhpType::Mixed | PhpType::Union(_) => predicates::emit_mixed_tag_eq(ctx, value, 8),
        PhpType::TaggedScalar => emit_tagged_scalar_value_is_null(ctx, value),
        PhpType::Int | PhpType::Bool if crate::codegen::sentinels::null_repr_is_tagged() => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            Ok(())
        }
        PhpType::Int | PhpType::Bool => emit_scalar_value_is_null_sentinel(ctx, value),
        // An object-typed slot may still hold null (an untyped property declared `= null`).
        PhpType::Object(_) | PhpType::Callable | PhpType::Iterable => {
            super::super::comparisons::emit_object_null_compare(ctx, value, true)
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
            Ok(())
        }
    }
}

/// Emits 1 when a string-offset read came from an out-of-bounds offset.
fn emit_isset_string_offset_missing_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let string = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    require_isset_integer_like_index(ctx, index, "string offset")?;
    let non_negative = ctx.next_label("isset_str_idx_pos");
    let missing = ctx.next_label("isset_str_idx_missing");
    let done = ctx.next_label("isset_str_idx_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_string_value_to_regs(string, "x1", "x2")?;
            ctx.load_value_to_reg(index, "x0")?;
            ctx.emitter.instruction("cmp x0, #0");                              // check whether the string offset is negative
            ctx.emitter.instruction(&format!("b.ge {}", non_negative));         // keep non-negative string offsets unchanged
            ctx.emitter.instruction("add x0, x2, x0");                          // convert negative offsets to length plus offset
            ctx.emitter.instruction("cmp x0, #0");                              // check whether the adjusted offset is still before the string
            ctx.emitter.instruction(&format!("b.lt {}", missing));              // negative offsets before the string are missing
            ctx.emitter.label(&non_negative);
            ctx.emitter.instruction("cmp x0, x2");                              // compare the string offset against the string length
            ctx.emitter.instruction(&format!("b.ge {}", missing));              // offsets at or beyond length are missing
            ctx.emitter.instruction("mov x0, #0");                              // in-bounds string offsets are present for isset
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the missing string-offset result
            ctx.emitter.label(&missing);
            ctx.emitter.instruction("mov x0, #1");                              // out-of-bounds string offsets are missing for isset
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            ctx.load_string_value_to_regs(string, "r8", "r9")?;
            ctx.load_value_to_reg(index, "rax")?;
            ctx.emitter.instruction("cmp rax, 0");                              // check whether the string offset is negative
            ctx.emitter.instruction(&format!("jge {}", non_negative));          // keep non-negative string offsets unchanged
            ctx.emitter.instruction("add rax, r9");                             // convert negative offsets to length plus offset
            ctx.emitter.instruction("cmp rax, 0");                              // check whether the adjusted offset is still before the string
            ctx.emitter.instruction(&format!("jl {}", missing));                // negative offsets before the string are missing
            ctx.emitter.label(&non_negative);
            ctx.emitter.instruction("cmp rax, r9");                             // compare the string offset against the string length
            ctx.emitter.instruction(&format!("jge {}", missing));               // offsets at or beyond length are missing
            ctx.emitter.instruction("xor eax, eax");                            // in-bounds string offsets are present for isset
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the missing string-offset result
            ctx.emitter.label(&missing);
            ctx.emitter.instruction("mov rax, 1");                              // out-of-bounds string offsets are missing for isset
            ctx.emitter.label(&done);
        }
    }
    Ok(())
}

/// Emits 1 when an indexed-array read came from a missing offset or null element.
fn emit_isset_array_offset_missing_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    if matches!(ctx.value_ir_type(index)?, crate::ir::IrType::Str
        | crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed | crate::ir::IrHeapKind::Union)) {
        return emit_isset_mixed_key_offset_missing_result(ctx, array, index);
    }
    require_isset_integer_like_index(ctx, index, "array offset")?;
    let elem_ty = match ctx.value_php_type(array)? {
        PhpType::Array(elem_ty) => elem_ty.codegen_repr(),
        _ => return emit_loaded_isset_missing_result(ctx, expect_operand(inst, 0)?),
    };
    let missing = ctx.next_label("isset_array_idx_missing");
    let done = ctx.next_label("isset_array_idx_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => emit_isset_array_offset_missing_aarch64(
            ctx,
            array,
            index,
            &elem_ty,
            &missing,
            &done,
        )?,
        Arch::X86_64 => emit_isset_array_offset_missing_x86_64(
            ctx,
            array,
            index,
            &elem_ty,
            &missing,
            &done,
        )?,
    }
    Ok(())
}

/// Probes indexed or promoted storage under a runtime key and retires the detached probe cell.
fn emit_isset_mixed_key_offset_missing_result(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    key: ValueId,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            super::super::hashes::materialize_hash_key_aarch64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            ctx.load_value_to_reg(array, "x0")?;
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_load_int_immediate(ctx.emitter, "x3", 0);
        }
        Arch::X86_64 => {
            super::super::hashes::materialize_hash_key_x86_64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.load_value_to_reg(array, "rdi")?;
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            abi::emit_load_int_immediate(ctx.emitter, "rcx", 0);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_get_mixed_key");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #8");                              // a quiet absent or null key reads as canonical PHP null
            ctx.emitter.instruction("cset x0, eq");                             // report the missing predicate before retiring the probe owner
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 8");                              // a quiet absent or null key reads as canonical PHP null
            ctx.emitter.instruction("sete al");                                 // report the missing predicate before retiring the probe owner
            ctx.emitter.instruction("movzx rax, al");                           // widen the missing predicate into the integer result register
        }
    }
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Emits 1 when an associative-array lookup missed or found a null value.
fn emit_isset_hash_offset_missing_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    // The BUCKET shape, not the declared element type: a `TaggedScalar` element is stored as a
    // boxed Mixed cell (a bucket has nowhere to put the tag register), so reading the element
    // type literally here made the null check compare the bucket's tag against 8 while the
    // bucket actually holds tag 7 and the null lives inside the cell — `isset($m['a'])` answered
    // `set` for a `?int` null where php answers `unset`.
    let value_ty = match ctx.value_php_type(hash)? {
        PhpType::AssocArray { value, .. } => {
            super::super::hashes::hash_bucket_value_type(&value)
        }
        _ => return emit_loaded_isset_missing_result(ctx, expect_operand(inst, 0)?),
    };
    let missing = ctx.next_label("isset_hash_missing");
    let done = ctx.next_label("isset_hash_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => emit_isset_hash_offset_missing_aarch64(
            ctx,
            hash,
            key,
            &value_ty,
            &missing,
            &done,
        )?,
        Arch::X86_64 => emit_isset_hash_offset_missing_x86_64(
            ctx,
            hash,
            key,
            &value_ty,
            &missing,
            &done,
        )?,
    }
    Ok(())
}

/// Emits AArch64 associative-array `isset` lookup and null checks.
fn emit_isset_hash_offset_missing_aarch64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value_ty: &PhpType,
    missing: &str,
    done: &str,
) -> Result<()> {
    super::super::hashes::materialize_hash_key_aarch64(ctx, key)?;
    ctx.load_value_to_reg(hash, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction(&format!("cbz x0, {}", missing));                   // missing hash keys make isset return false
    emit_isset_hash_found_null_check_aarch64(ctx, value_ty, missing)?;
    ctx.emitter.instruction("mov x0, #0");                                      // found non-null hash entries are present for isset
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the missing hash-entry result
    ctx.emitter.label(missing);
    ctx.emitter.instruction("mov x0, #1");                                      // missing or null hash entries are absent for isset
    ctx.emitter.label(done);
    Ok(())
}

/// Emits x86_64 associative-array `isset` lookup and null checks.
fn emit_isset_hash_offset_missing_x86_64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    value_ty: &PhpType,
    missing: &str,
    done: &str,
) -> Result<()> {
    super::super::hashes::materialize_hash_key_x86_64(ctx, key)?;
    ctx.load_value_to_reg(hash, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction("test rax, rax");                                   // check whether the associative lookup found a matching key
    ctx.emitter.instruction(&format!("jz {}", missing));                        // missing hash keys make isset return false
    emit_isset_hash_found_null_check_x86_64(ctx, value_ty, missing)?;
    ctx.emitter.instruction("xor eax, eax");                                    // found non-null hash entries are present for isset
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the missing hash-entry result
    ctx.emitter.label(missing);
    ctx.emitter.instruction("mov rax, 1");                                      // missing or null hash entries are absent for isset
    ctx.emitter.label(done);
    Ok(())
}

/// Branches on AArch64 when a found hash entry represents PHP null.
fn emit_isset_hash_found_null_check_aarch64(
    ctx: &mut FunctionContext<'_>,
    value_ty: &PhpType,
    missing: &str,
) -> Result<()> {
    // A buffer handle is a raw word too: 0 is the missing element, so it is not set.
    let pointer = matches!(value_ty.codegen_repr(), PhpType::Pointer(_) | PhpType::Buffer(_));
    if pointer {
        // -- a stored null pointer word is a missing entry for isset --
        ctx.emitter.instruction(&format!("cbz x1, {}", missing));               // a stored null pointer word is PHP null for isset
    }
    // A pointer hash can also hold boxed entries (a literal built without a pointer destination),
    // so it shares the Mixed entry checks below.
    if pointer || matches!(value_ty.codegen_repr(), PhpType::Mixed) {
        let concrete_non_null = ctx.next_label("isset_hash_concrete_non_null");
        ctx.emitter.instruction("cmp x3, #8");                                  // detect an unboxed per-entry null tag before inspecting its payload
        ctx.emitter.instruction(&format!("b.eq {}", missing));                  // concrete null entries make isset return false
        let not_pointer = ctx.next_label("isset_hash_not_pointer_word");
        ctx.emitter.instruction(&format!("cmp x3, #{}", crate::codegen_support::sentinels::POINTER_ARRAY_VALUE_TYPE)); // is this entry a raw ?ptr<T> word?
        ctx.emitter.instruction(&format!("b.ne {}", not_pointer));              // other tags keep the boxed-entry checks
        ctx.emitter.instruction(&format!("cbz x1, {}", missing));               // the null pointer word is PHP null for isset
        ctx.emitter.instruction(&format!("b {}", concrete_non_null));           // a live pointer word is set
        ctx.emitter.label(&not_pointer);
        ctx.emitter.instruction("cmp x3, #7");                                  // tag 7 means value_lo points to an already-boxed Mixed cell
        ctx.emitter.instruction(&format!("b.ne {}", concrete_non_null));        // every other concrete runtime tag is non-null
        ctx.emitter.instruction("mov x0, x1");                                  // pass the boxed Mixed hash value to the unbox helper
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        ctx.emitter.instruction("cmp x0, #8");                                  // runtime tag 8 means the found hash value is PHP null
        ctx.emitter.instruction(&format!("b.eq {}", missing));                  // null hash values make isset return false
        ctx.emitter.label(&concrete_non_null);
        return Ok(());
    }
    ctx.emitter.instruction("cmp x3, #8");                                      // runtime tag 8 means the found hash value is PHP null
    ctx.emitter.instruction(&format!("b.eq {}", missing));                      // null hash values make isset return false
    Ok(())
}

/// Branches on x86_64 when a found hash entry represents PHP null.
fn emit_isset_hash_found_null_check_x86_64(
    ctx: &mut FunctionContext<'_>,
    value_ty: &PhpType,
    missing: &str,
) -> Result<()> {
    // A buffer handle is a raw word too: 0 is the missing element, so it is not set.
    let pointer = matches!(value_ty.codegen_repr(), PhpType::Pointer(_) | PhpType::Buffer(_));
    if pointer {
        // -- a stored null pointer word is a missing entry for isset --
        ctx.emitter.instruction("test rdi, rdi");                               // a stored null pointer word is PHP null for isset
        ctx.emitter.instruction(&format!("jz {}", missing));                    // treat the null pointer entry as missing
    }
    // A pointer hash can also hold boxed entries (a literal built without a pointer destination),
    // so it shares the Mixed entry checks below.
    if pointer || matches!(value_ty.codegen_repr(), PhpType::Mixed) {
        let concrete_non_null = ctx.next_label("isset_hash_concrete_non_null");
        ctx.emitter.instruction("cmp rcx, 8");                                  // detect an unboxed per-entry null tag before inspecting its payload
        ctx.emitter.instruction(&format!("je {}", missing));                    // concrete null entries make isset return false
        let not_pointer = ctx.next_label("isset_hash_not_pointer_word");
        ctx.emitter.instruction(&format!("cmp rcx, {}", crate::codegen_support::sentinels::POINTER_ARRAY_VALUE_TYPE)); // is this entry a raw ?ptr<T> word?
        ctx.emitter.instruction(&format!("jne {}", not_pointer));               // other tags keep the boxed-entry checks
        ctx.emitter.instruction("test rdi, rdi");                               // is this entry the null pointer word?
        ctx.emitter.instruction(&format!("jz {}", missing));                    // the null pointer word is PHP null for isset
        ctx.emitter.instruction(&format!("jmp {}", concrete_non_null));         // a live pointer word is set
        ctx.emitter.label(&not_pointer);
        ctx.emitter.instruction("cmp rcx, 7");                                  // tag 7 means value_lo points to an already-boxed Mixed cell
        ctx.emitter.instruction(&format!("jne {}", concrete_non_null));         // every other concrete runtime tag is non-null
        ctx.emitter.instruction("mov rax, rdi");                                // pass the boxed Mixed hash value to the unbox helper
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        ctx.emitter.instruction("cmp rax, 8");                                  // runtime tag 8 means the found hash value is PHP null
        ctx.emitter.instruction(&format!("je {}", missing));                    // null hash values make isset return false
        ctx.emitter.label(&concrete_non_null);
        return Ok(());
    }
    ctx.emitter.instruction("cmp rcx, 8");                                      // runtime tag 8 means the found hash value is PHP null
    ctx.emitter.instruction(&format!("je {}", missing));                        // null hash values make isset return false
    Ok(())
}

/// Emits AArch64 indexed-array `isset` offset bounds and null checks.
///
/// The packed payload walk below is only valid on kind-2 (packed) storage, so it is
/// guarded by a runtime storage-kind dispatch: an `Array(_)`-typed local can still be
/// backed by *hash* storage, because a mixed-key write promotes the storage at runtime
/// while the checker only promotes the static type to `AssocArray` at a provably
/// string-keyed write. Without the guard, a promoted array bounds-checks the index
/// against the hash header's live-entry count and then reads the header's `head` field
/// as if it were a boxed element pointer.
fn emit_isset_array_offset_missing_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    elem_ty: &PhpType,
    missing: &str,
    done: &str,
) -> Result<()> {
    let array_reg = abi::symbol_scratch_reg(ctx.emitter);
    let len_reg = abi::secondary_scratch_reg(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    let promoted = ctx.next_label("isset_array_idx_promoted");
    ctx.load_value_to_reg(array, array_reg)?;
    // -- guard the receiver before reading its storage-kind metadata --
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        array_reg,
        len_reg,
        missing,
    );
    ctx.emitter.instruction(&format!("ldr {}, [{}, #-8]", len_reg, array_reg)); // load the storage-kind metadata word from the array header
    ctx.emitter.instruction(&format!("and {}, {}, #0xff", len_reg, len_reg));   // isolate the low byte holding the storage kind
    ctx.emitter.instruction(&format!("cmp {}, #3", len_reg));                   // kind 3 = storage was promoted to a hash at runtime
    ctx.emitter.instruction(&format!("b.eq {}", promoted));                     // a promoted array has no packed payload to index into
    ctx.load_value_to_reg(index, result_reg)?;
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.emitter.instruction(&format!("cmp {}, #0", result_reg));                // reject negative indexes as missing array elements
    ctx.emitter.instruction(&format!("b.lt {}", missing));                      // missing indexes make isset return false
    abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0);
    ctx.emitter.instruction(&format!("cmp {}, {}", result_reg, len_reg));       // compare the requested index against the indexed-array length
    ctx.emitter.instruction(&format!("b.ge {}", missing));                      // out-of-bounds indexes make isset return false
    emit_isset_array_in_bounds_missing_aarch64(ctx, array_reg, result_reg, elem_ty)?;
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the out-of-bounds isset result after an in-bounds probe
    ctx.emitter.label(&promoted);
    emit_isset_promoted_hash_probe_aarch64(ctx, array, index, missing)?;
    ctx.emitter.instruction(&format!("b {}", done));                            // skip the missing result after a promoted-hash probe
    ctx.emitter.label(missing);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);
    ctx.emitter.label(done);
    Ok(())
}

/// Emits x86_64 indexed-array `isset` offset bounds and null checks.
///
/// Storage-kind guarded exactly like the AArch64 emitter above.
fn emit_isset_array_offset_missing_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    elem_ty: &PhpType,
    missing: &str,
    done: &str,
) -> Result<()> {
    let array_reg = abi::symbol_scratch_reg(ctx.emitter);
    let len_reg = abi::secondary_scratch_reg(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    let promoted = ctx.next_label("isset_array_idx_promoted");
    ctx.load_value_to_reg(array, array_reg)?;
    // -- guard the receiver before reading its storage-kind metadata --
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        array_reg,
        len_reg,
        missing,
    );
    ctx.emitter.instruction(
        &format!("mov {}, QWORD PTR [{} - 8]", len_reg, array_reg)
    );                                                                          // load the storage-kind metadata word from the array header
    ctx.emitter.instruction(&format!("and {}, 0xff", len_reg));                 // isolate the low byte holding the storage kind
    ctx.emitter.instruction(&format!("cmp {}, 3", len_reg));                    // kind 3 = storage was promoted to a hash at runtime
    ctx.emitter.instruction(&format!("je {}", promoted));                       // a promoted array has no packed payload to index into
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.load_value_to_reg(index, result_reg)?;
    ctx.emitter.instruction(&format!("cmp {}, 0", result_reg));                 // reject negative indexes as missing array elements
    ctx.emitter.instruction(&format!("jl {}", missing));                        // missing indexes make isset return false
    abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0);
    ctx.emitter.instruction(&format!("cmp {}, {}", result_reg, len_reg));       // compare the requested index against the indexed-array length
    ctx.emitter.instruction(&format!("jge {}", missing));                       // out-of-bounds indexes make isset return false
    emit_isset_array_in_bounds_missing_x86_64(ctx, array_reg, result_reg, elem_ty)?;
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the out-of-bounds isset result after an in-bounds probe
    ctx.emitter.label(&promoted);
    emit_isset_promoted_hash_probe_x86_64(ctx, array, index, missing)?;
    ctx.emitter.instruction(&format!("jmp {}", done));                          // skip the missing result after a promoted-hash probe
    ctx.emitter.label(missing);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);
    ctx.emitter.label(done);
    Ok(())
}

/// Emits the AArch64 `isset` probe for an indexed array promoted to hash storage.
///
/// Presence is decided from the *runtime* value tag `__rt_hash_get` reports rather than
/// from the array's static element type: a promoted array can hold an entry stored under
/// its own concrete tag as well as a boxed `Mixed` cell, and only tag 8 (null) — directly
/// or wrapped inside a boxed cell — makes `isset()` answer false.
fn emit_isset_promoted_hash_probe_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    missing: &str,
) -> Result<()> {
    let present = ctx.next_label("isset_array_idx_promoted_present");
    super::super::hashes::materialize_hash_key_aarch64(ctx, index)?;
    ctx.load_value_to_reg(array, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction(&format!("cbz x0, {}", missing));                   // the key is absent from the promoted hash storage
    ctx.emitter.instruction("cmp x3, #8");                                      // runtime tag 8 means the stored value is PHP null
    ctx.emitter.instruction(&format!("b.eq {}", missing));                      // a null value is absent for isset (but present for array_key_exists)
    ctx.emitter.instruction("cmp x3, #7");                                      // runtime tag 7 means the entry holds a boxed Mixed cell
    ctx.emitter.instruction(&format!("b.ne {}", present));                      // any other concrete tag is already a non-null value
    ctx.emitter.instruction("mov x0, x1");                                      // pass the boxed Mixed cell to the unbox helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.instruction("cmp x0, #8");                                      // a boxed Mixed cell can still wrap PHP null
    ctx.emitter.instruction(&format!("b.eq {}", missing));                      // null-wrapping cells are absent for isset
    ctx.emitter.label(&present);
    ctx.emitter.instruction("mov x0, #0");                                      // a found non-null entry is present for isset
    Ok(())
}

/// Emits the x86_64 `isset` probe for an indexed array promoted to hash storage.
///
/// `__rt_hash_get`'s x86_64 ABI is *not* a mirror of its AArch64 one: it returns
/// `rax = found`, `rdi = value_lo`, `rsi = value_hi`, `rcx = value_tag`.
fn emit_isset_promoted_hash_probe_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    missing: &str,
) -> Result<()> {
    let present = ctx.next_label("isset_array_idx_promoted_present");
    super::super::hashes::materialize_hash_key_x86_64(ctx, index)?;
    ctx.load_value_to_reg(array, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction("test rax, rax");                                   // did the promoted hash storage hold the key?
    ctx.emitter.instruction(&format!("jz {}", missing));                        // the key is absent from the promoted hash storage
    ctx.emitter.instruction("cmp rcx, 8");                                      // runtime tag 8 means the stored value is PHP null
    ctx.emitter.instruction(&format!("je {}", missing));                        // a null value is absent for isset (but present for array_key_exists)
    ctx.emitter.instruction("cmp rcx, 7");                                      // runtime tag 7 means the entry holds a boxed Mixed cell
    ctx.emitter.instruction(&format!("jne {}", present));                       // any other concrete tag is already a non-null value
    ctx.emitter.instruction("mov rax, rdi");                                    // pass the boxed Mixed cell to the unbox helper
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.instruction("cmp rax, 8");                                      // a boxed Mixed cell can still wrap PHP null
    ctx.emitter.instruction(&format!("je {}", missing));                        // null-wrapping cells are absent for isset
    ctx.emitter.label(&present);
    ctx.emitter.instruction("xor eax, eax");                                    // a found non-null entry is present for isset
    Ok(())
}

/// Emits AArch64 null handling for an in-bounds indexed-array `isset` probe.
fn emit_isset_array_in_bounds_missing_aarch64(
    ctx: &mut FunctionContext<'_>,
    array_reg: &str,
    index_reg: &str,
    elem_ty: &PhpType,
) -> Result<()> {
    match elem_ty.codegen_repr() {
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        }
        PhpType::Mixed => {
            ctx.emitter.instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach boxed Mixed elements
            ctx.emitter.instruction(
                &format!("ldr x0, [{}, {}, lsl #3]", array_reg, index_reg)
            );                                                                  // load the boxed Mixed element pointer for null inspection
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("cmp x0, #8");                              // runtime tag 8 means the indexed-array element is PHP null
            ctx.emitter.instruction("cset x0, eq");                             // return missing when the in-bounds Mixed element is null
        }
        // A buffer element is a raw word too, and handle 0 is the missing element.
        PhpType::Pointer(_) | PhpType::Buffer(_) => {
            // -- a null pointer element is missing for isset --
            // An array built without a pointer destination (a merged or spread literal) reaches a
            // pointer slot with mixed storage, so its runtime value type decides how to read it.
            let tag_reg = abi::secondary_scratch_reg(ctx.emitter);
            let boxed = ctx.next_label("isset_pointer_elem_boxed");
            let checked = ctx.next_label("isset_pointer_elem_checked");
            ctx.emitter.instruction(
                &format!("ldr {}, [{}, #-8]", tag_reg, array_reg)
            );                                                                  // load the packed kind word holding the array's runtime value type
            ctx.emitter.instruction(
                &format!("ubfx {}, {}, #8, #7", tag_reg, tag_reg)
            );                                                                  // extract the runtime value_type tag, dropping the COW bit
            ctx.emitter.instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach the elements
            ctx.emitter.instruction(
                &format!("ldr x0, [{}, {}, lsl #3]", array_reg, index_reg)
            );                                                                  // load the element word for its null check
            ctx.emitter.instruction(&format!("cmp {}, #7", tag_reg));           // value type 7 means each element is a boxed Mixed cell
            ctx.emitter.instruction(&format!("b.eq {}", boxed));                // inspect the boxed cell's tag instead of the raw word
            ctx.emitter.instruction("cmp x0, #0");                              // a null pointer word is PHP null for isset
            ctx.emitter.instruction("cset x0, eq");                             // return missing when the in-bounds pointer element is null
            ctx.emitter.instruction(&format!("b {}", checked));                 // skip the boxed-element check after a raw pointer word
            ctx.emitter.label(&boxed);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("cmp x0, #8");                              // runtime tag 8 means the boxed element is PHP null
            ctx.emitter.instruction("cset x0, eq");                             // return missing when the boxed in-bounds element is null
            ctx.emitter.label(&checked);
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
    }
    Ok(())
}

/// Emits x86_64 null handling for an in-bounds indexed-array `isset` probe.
fn emit_isset_array_in_bounds_missing_x86_64(
    ctx: &mut FunctionContext<'_>,
    array_reg: &str,
    index_reg: &str,
    elem_ty: &PhpType,
) -> Result<()> {
    match elem_ty.codegen_repr() {
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        }
        PhpType::Mixed => {
            ctx.emitter.instruction(
                &format!("lea {}, [{} + 24]", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach boxed Mixed elements
            ctx.emitter.instruction(
                &format!("mov rax, QWORD PTR [{} + {} * 8]", array_reg, index_reg)
            );                                                                  // load the boxed Mixed element pointer for null inspection
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("cmp rax, 8");                              // runtime tag 8 means the indexed-array element is PHP null
            ctx.emitter.instruction("sete al");                                 // return missing when the in-bounds Mixed element is null
            ctx.emitter.instruction("movzx rax, al");                           // widen the Mixed null-check result into the integer result register
        }
        // A buffer element is a raw word too, and handle 0 is the missing element.
        PhpType::Pointer(_) | PhpType::Buffer(_) => {
            // -- a null pointer element is missing for isset --
            // An array built without a pointer destination (a merged or spread literal) reaches a
            // pointer slot with mixed storage, so its runtime value type decides how to read it.
            let tag_reg = abi::secondary_scratch_reg(ctx.emitter);
            let boxed = ctx.next_label("isset_pointer_elem_boxed");
            let checked = ctx.next_label("isset_pointer_elem_checked");
            ctx.emitter.instruction(
                &format!("mov {}, QWORD PTR [{} - 8]", tag_reg, array_reg)
            );                                                                  // load the packed kind word holding the array's runtime value type
            ctx.emitter.instruction(&format!("shr {}, 8", tag_reg));            // move the runtime value_type tag byte into the low lane
            ctx.emitter.instruction(&format!("and {}, 0x7f", tag_reg));         // isolate the runtime value_type tag, dropping the COW bit
            ctx.emitter.instruction(
                &format!("lea {}, [{} + 24]", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach the elements
            ctx.emitter.instruction(
                &format!("mov rax, QWORD PTR [{} + {} * 8]", array_reg, index_reg)
            );                                                                  // load the element word for its null check
            ctx.emitter.instruction(&format!("cmp {}, 7", tag_reg));            // value type 7 means each element is a boxed Mixed cell
            ctx.emitter.instruction(&format!("je {}", boxed));                  // inspect the boxed cell's tag instead of the raw word
            ctx.emitter.instruction("test rax, rax");                           // a null pointer word is PHP null for isset
            ctx.emitter.instruction("sete al");                                 // return missing when the in-bounds pointer element is null
            ctx.emitter.instruction("movzx rax, al");                           // widen the pointer null-check result into the integer result register
            ctx.emitter.instruction(&format!("jmp {}", checked));               // skip the boxed-element check after a raw pointer word
            ctx.emitter.label(&boxed);
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            ctx.emitter.instruction("cmp rax, 8");                              // runtime tag 8 means the boxed element is PHP null
            ctx.emitter.instruction("sete al");                                 // return missing when the boxed in-bounds element is null
            ctx.emitter.instruction("movzx rax, al");                           // widen the boxed null-check result into the integer result register
            ctx.emitter.label(&checked);
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        }
    }
    Ok(())
}

/// Emits 1 when a scalar value equals the shared PHP null sentinel.
fn emit_scalar_value_is_null_sentinel(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    ctx.load_value_to_result(value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", RUNTIME_NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // compare the scalar value against the shared null sentinel
            ctx.emitter.instruction("cset x0, eq");                             // return missing when the scalar value is the null sentinel
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "r10", RUNTIME_NULL_SENTINEL);
            ctx.emitter.instruction("cmp rax, r10");                            // compare the scalar value against the shared null sentinel
            ctx.emitter.instruction("sete al");                                 // set the low byte when the scalar value is the null sentinel
            ctx.emitter.instruction("movzx rax, al");                           // widen the null-sentinel predicate into the integer result register
        }
    }
    Ok(())
}

/// Emits 1 when a tagged scalar value carries PHP's null tag.
fn emit_tagged_scalar_value_is_null(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    ctx.load_value_to_result(value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let cmp_inst = format!(
                "cmp x1, #{}",
                crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
            );
            ctx.emitter.instruction(&cmp_inst);                                 // compare the tagged scalar tag against PHP null
            ctx.emitter.instruction("cset x0, eq");                             // report the operand as missing when it is null
        }
        Arch::X86_64 => {
            let cmp_inst = format!(
                "cmp rdx, {}",
                crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
            );
            ctx.emitter.instruction(&cmp_inst);                                 // compare the tagged scalar tag against PHP null
            ctx.emitter.instruction("sete al");                                 // set the low byte when the tagged scalar is null
            ctx.emitter.instruction("movzx rax, al");                           // widen the null-check result into the integer result register
        }
    }
    Ok(())
}

/// Verifies that an `isset` offset probe receives an integer-like index.
fn require_isset_integer_like_index(
    ctx: &FunctionContext<'_>,
    index: ValueId,
    context: &str,
) -> Result<()> {
    match ctx.value_php_type(index)? {
        PhpType::Int | PhpType::Bool | PhpType::Callable => Ok(()),
        other => Err(CodegenIrError::unsupported(format!(
            "isset {} for PHP index type {:?}",
            context, other
        ))),
    }
}

/// Returns the meaningful producer of an SSA value, looking through ownership acquires.
fn source_instruction(ctx: &FunctionContext<'_>, mut value: ValueId) -> Result<Option<Instruction>> {
    loop {
        let Some(value_ref) = ctx.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(None);
        };
        let inst_ref = ctx
            .function
            .instruction(inst)
            .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
        if inst_ref.op != Op::Acquire {
            return Ok(Some(inst_ref.clone()));
        }
        value = expect_operand(inst_ref, 0)?;
    }
}
