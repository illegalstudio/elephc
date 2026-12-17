//! Purpose:
//! Lowers basic indexed-array allocation, length reads, and append operations
//! for the Phase 04 EIR backend.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Runtime append helpers may grow arrays and return a new heap pointer, so
//!   the backend writes that pointer back to the source SSA slot and local slot.

use crate::codegen::{
    abi, emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed,
    emit_box_runtime_payload_as_mixed, emit_release_pushed_refcounted_temp_after_array_push,
    runtime_value_tag,
};
use crate::codegen::callable_invoker_args::{
    ARRAY_GLOBAL_REF_CELL_TAG, ARRAY_LOCAL_REF_CELL_TAG, INVOKER_ARG_REF_CELL_TAG,
    INVOKER_ARG_TAGGED_SCALAR_SOURCE,
};
use crate::codegen::platform::Arch;
use crate::codegen::sentinels::TAGGED_SCALAR_ARRAY_VALUE_TYPE;
use crate::ir::{Immediate, Instruction, LocalSlotId, Op, ValueDef, ValueId};
use crate::types::PhpType;

use super::super::context::FunctionContext;
use super::receiver_place::ReceiverPlace;
use super::{expect_operand, store_if_result};
use crate::codegen::{CodegenIrError, Result};

#[cfg(test)]
mod element_address_tests;
#[cfg(test)]
mod promotion_owner_tests;

/// Lowers indexed-array allocation through the shared runtime constructor.
pub(super) fn lower_array_new(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let capacity = expect_capacity(inst)?.max(4);
    let result_ty = inst.result_php_type.codegen_repr();
    let elem_ty = indexed_array_element_type(&result_ty, inst)?;
    let elem_size = array_element_size(&result_ty)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", capacity as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x1", elem_size);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", capacity as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", elem_size);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_new");
    let result_reg = abi::int_result_reg(ctx.emitter);
    crate::codegen::emit_array_value_type_stamp(
        ctx.emitter,
        result_reg,
        &elem_ty,
    );
    if matches!(elem_ty, PhpType::TaggedScalar) {
        emit_tagged_scalar_array_value_type_stamp(ctx, result_reg);
    }
    store_if_result(ctx, inst)
}

/// Tags the array `__rt_array_push_int` returned as holding callable descriptors.
///
/// An array built empty (`$fs = []; $fs[] = function () {...};`) was allocated as `array<never>`
/// and stayed untagged, so the descriptors it owned were never released with it. A destination
/// already promoted to hash storage keeps per-entry tags and is left alone.
fn emit_callable_array_stamp_after_push(ctx: &mut FunctionContext<'_>) {
    let skip = ctx.next_label("callable_array_stamp_skip");
    let result_reg = abi::int_result_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x10, [{}, #-8]", result_reg)); // load the packed heap kind word
            ctx.emitter.instruction("and x10, x10, #0xff");                     // isolate the storage kind
            ctx.emitter.instruction("cmp x10, #3");                             // hash storage keeps per-entry tags
            ctx.emitter.instruction(&format!("b.eq {}", skip));                 // leave a promoted hash untouched
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("movzx r10d, BYTE PTR [{} - 8]", result_reg)); // load the storage kind byte
            ctx.emitter.instruction("cmp r10d, 3");                             // hash storage keeps per-entry tags
            ctx.emitter.instruction(&format!("je {}", skip));                   // leave a promoted hash untouched
        }
    }
    crate::codegen::emit_array_value_type_stamp(ctx.emitter, result_reg, &PhpType::Callable);
    ctx.emitter.label(&skip);
}

/// Lowers an indexed-array length read by loading the first header word.
pub(super) fn lower_array_len(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    require_indexed_array(ctx.load_value_to_result(array)?, inst)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let null_label = ctx.next_label("array_len_null");
    let done_label = ctx.next_label("array_len_done");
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

/// Lowers typed indexed-array widening to boxed Mixed slots.
///
/// Null and in-band null-container-sentinel inputs (missed array reads that a
/// branch merge forwards, issue #549) pass through unconverted: the runtime
/// slot tag is recovered from the header at this call site, so the sentinel
/// must be filtered before the header dereference — a helper-side guard per
/// the issue #533 convention would fire too late.
pub(super) fn lower_array_to_mixed(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expects exactly one operand",
            inst.op.name()
        )));
    }
    let array = expect_operand(inst, 0)?;
    // The conversion dispatches on the runtime heap kind, so a hash operand takes the
    // `__rt_hash_to_mixed` arm whatever its static type says. Laravel Prompts' `autocomplete()`
    // spreads `get_defined_vars()` (a hash) into a constructor: refusing it here left the
    // helper file to the runtime autoloader.
    let array_ty = ctx.value_php_type(array)?;
    let elem_ty = if matches!(array_ty, PhpType::AssocArray { .. }) {
        PhpType::Mixed
    } else {
        indexed_array_element_type(&array_ty, inst)?
    };
    require_array_to_mixed_result(&inst.result_php_type.codegen_repr(), inst)?;
    // A pointer array stamped before its first pointer write can carry another header tag, so the
    // element type selects the pointer mode.
    let pointer_elements = matches!(elem_ty.codegen_repr(), PhpType::Pointer(_));
    let done = ctx.next_label("array_to_mixed_done");
    // A promotable typed local can already be hash storage (heap kind 3) with raw typed entries;
    // `__rt_hash_to_mixed` boxes those in place of the indexed converter, and the result stays a
    // runtime-promoted `Array(Mixed)` that every Mixed-array consumer already dispatches on.
    let promoted = ctx.next_label("array_to_mixed_promoted");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // null containers have no header or slots to box
            abi::emit_load_int_immediate(ctx.emitter, "x9", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // does the array carry the in-band null-container sentinel?
            ctx.emitter.instruction(&format!("b.eq {}", done));                 // missed-read sentinels pass through unconverted
            ctx.emitter.instruction("ldr x1, [x0, #-8]");                       // load the uniform heap-kind header word
            ctx.emitter.instruction("and x1, x1, #0xff");                       // isolate the runtime storage kind
            ctx.emitter.instruction("cmp x1, #3");                              // kind 3 = a typed packed local promoted to a hash
            ctx.emitter.instruction(&format!("b.eq {}", promoted));             // its raw entries widen through the hash converter
            ctx.emitter.instruction("ldr x1, [x0, #-8]");                       // load the indexed-array packed header to recover the runtime slot tag
            ctx.emitter.instruction("lsr x1, x1, #8");                          // move the runtime value_type byte into the low bits
            ctx.emitter.instruction("and x1, x1, #0x7f");                       // isolate the source element value_type for Mixed boxing
            if pointer_elements {
                abi::emit_load_int_immediate(
                    ctx.emitter,
                    "x1",
                    crate::codegen_support::sentinels::POINTER_ARRAY_VALUE_TYPE,
                );
            }
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the promoted-hash conversion
            ctx.emitter.label(&promoted);
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov rax, rdi");                            // default to passing null/sentinel containers through unconverted
            ctx.emitter.instruction("test rdi, rdi");                           // null containers have no header or slots to box
            ctx.emitter.instruction(&format!("je {}", done));                   // keep the null container as the passthrough result
            abi::emit_load_int_immediate(ctx.emitter, "r10", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp rdi, r10");                            // does the array carry the in-band null-container sentinel?
            ctx.emitter.instruction(&format!("je {}", done));                   // missed-read sentinels pass through unconverted
            ctx.emitter.instruction("mov rsi, QWORD PTR [rdi - 8]");            // load the uniform heap-kind header word
            ctx.emitter.instruction("and rsi, 0xff");                           // isolate the runtime storage kind
            ctx.emitter.instruction("cmp rsi, 3");                              // kind 3 = a typed packed local promoted to a hash
            ctx.emitter.instruction(&format!("je {}", promoted));               // its raw entries widen through the hash converter
            ctx.emitter.instruction("mov rsi, QWORD PTR [rdi - 8]");            // load the indexed-array packed header to recover the runtime slot tag
            ctx.emitter.instruction("shr rsi, 8");                              // move the runtime value_type byte into the low bits
            ctx.emitter.instruction("and rsi, 0x7f");                           // isolate the source element value_type for Mixed boxing
            if pointer_elements {
                abi::emit_load_int_immediate(
                    ctx.emitter,
                    "rsi",
                    crate::codegen_support::sentinels::POINTER_ARRAY_VALUE_TYPE,
                );
            }
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the promoted-hash conversion
            ctx.emitter.label(&promoted);
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
        }
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers a pointer-array slot binding through `__rt_array_to_pointer_words`.
///
/// Runtime bridges (the callable descriptor invoker, eval argument binding) can hand a pointer-array
/// parameter an array of boxed Mixed cells; the helper rewrites those into raw `?ptr<T>` words and
/// passes pointer arrays through. It consumes the operand's owned reference and returns the owner.
pub(super) fn lower_array_to_pointer_words(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expects exactly one operand",
            inst.op.name()
        )));
    }
    let array = expect_operand(inst, 0)?;
    let arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, arg)?;
    abi::emit_call_label(ctx.emitter, "__rt_array_to_pointer_words");
    store_if_result(ctx, inst)
}

/// Lowers an indexed array's copy into a fresh owner.
///
/// `__rt_array_clone_shallow` byte-copies scalar payloads, re-persists string payloads for the
/// new owner and retains refcounted children, so the result is an independent array that the
/// caller owns and the temporary-release machinery frees.
///
/// Null and in-band null-container-sentinel inputs pass through unconverted, on the same
/// reasoning as `lower_array_to_mixed`: the helper dereferences the source header immediately,
/// so the sentinel has to be filtered here rather than helper-side.
pub(super) fn lower_array_clone_shallow(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expects exactly one operand",
            inst.op.name()
        )));
    }
    let array = expect_operand(inst, 0)?;
    require_indexed_array(ctx.value_php_type(array)?.codegen_repr(), inst)?;
    require_indexed_array(inst.result_php_type.codegen_repr(), inst)?;
    let done = ctx.next_label("array_clone_shallow_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // -- reject the two pointers the clone helper cannot dereference --
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // null containers have no header or slots to clone
            abi::emit_load_int_immediate(ctx.emitter, "x9", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // does the array carry the in-band null-container sentinel?
            ctx.emitter.instruction(&format!("b.eq {}", done));                 // missed-read sentinels pass through uncloned

            // -- copy the array into an owner of its own --
            abi::emit_call_label(ctx.emitter, "__rt_array_clone_shallow");
        }
        Arch::X86_64 => {
            // -- reject the two pointers the clone helper cannot dereference --
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov rax, rdi");                            // default to passing null/sentinel containers through uncloned
            ctx.emitter.instruction("test rdi, rdi");                           // null containers have no header or slots to clone
            ctx.emitter.instruction(&format!("je {}", done));                   // keep the null container as the passthrough result
            abi::emit_load_int_immediate(ctx.emitter, "r10", crate::codegen::NULL_SENTINEL);
            ctx.emitter.instruction("cmp rdi, r10");                            // does the array carry the in-band null-container sentinel?
            ctx.emitter.instruction(&format!("je {}", done));                   // missed-read sentinels pass through uncloned

            // -- copy the array into an owner of its own --
            abi::emit_call_label(ctx.emitter, "__rt_array_clone_shallow");
        }
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Normalizes either supported PHP array storage kind to associative hash storage.
pub(super) fn lower_array_to_hash(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expects exactly one operand",
            inst.op.name()
        )));
    }
    let array = expect_operand(inst, 0)?;
    require_php_array(ctx.value_php_type(array)?.codegen_repr(), inst)?;
    let result_value_ty = require_array_to_hash_result(&inst.result_php_type.codegen_repr(), inst)?;
    let mut retired_source_box = false;
    if let Some(slot) = source_load_local_slot(ctx, array)? {
        // A late whole-frame widening can make this concrete LoadLocal unbox an owned child from
        // Mixed storage even though lowering emitted no ReleaseLocalSlot before the conversion.
        // Retire that outer box now, while the retained child keeps the source alive. Raw array
        // slots take the no-op branch, so ArrayToHash remains the sole consumer of their owner.
        retired_source_box = ctx.mutated_source_local_owner_is_boxed(slot, array)?;
        ctx.prepare_mutated_source_local_owner(slot, array)?;
    }
    // `Immediate::Bool(true)` marks a local promotion that MOVES the slot's reference into the
    // conversion (`LoweringContext::emit_local_array_to_hash_move`). A retired box leaves the
    // load's retained child as the only reference -- the slot was zeroed, so the release the
    // lowering emits after the conversion finds nothing -- and the conversion must consume it:
    // `$a = [1, 2]; unset($a[0]); unset($a);` leaked the indexed array.
    let release_source = matches!(inst.immediate, Some(Immediate::Bool(true)))
        || retired_source_box
        || ctx.value_can_transfer_ownership_to_consumer(array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let already_hash = ctx.next_label("array_to_hash_already_hash");
            let convert = ctx.next_label("array_to_hash_convert");
            let boxed_mixed = (result_value_ty == PhpType::Mixed)
                .then(|| ctx.next_label("array_to_hash_boxed_mixed"));
            let done = ctx.next_label("array_to_hash_done");
            ctx.load_value_to_reg(array, "x0")?;
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #3");                              // check whether the source is already associative hash storage
            ctx.emitter.instruction(&format!("b.eq {}", already_hash));         // reuse already-promoted hashes without reinterpreting them as indexed arrays
            ctx.emitter.instruction("cmp x0, #2");                              // check whether the source is still indexed-array storage
            ctx.emitter.instruction(&format!("b.eq {}", convert));              // convert indexed arrays to hash storage
            if let Some(boxed_mixed) = &boxed_mixed {
                ctx.emitter.instruction("cmp x0, #5");                          // boxed Mixed cells need value-level conversion before hash normalization
                ctx.emitter.instruction(&format!("b.eq {}", boxed_mixed));      // avoid passing the Mixed wrapper where a raw hash payload is required
            }
            ctx.emitter.label(&already_hash);
            abi::emit_pop_reg(ctx.emitter, "x0");
            // The result is an owner on every arm: a source this conversion may not consume keeps
            // its reference, so the reused hash takes one of its own whatever the entry type.
            if !release_source {
                abi::emit_incref_if_refcounted(
                    ctx.emitter,
                    &PhpType::AssocArray {
                        key: Box::new(PhpType::Mixed),
                        value: Box::new(PhpType::Mixed),
                    },
                );
            }
            if result_value_ty == PhpType::Mixed {
                abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
            }
            ctx.emitter.instruction(&format!("b {}", done));                    // finish after reusing an existing hash payload
            ctx.emitter.label(&convert);
            abi::emit_pop_reg(ctx.emitter, "x0");
            if result_value_ty != PhpType::Mixed {
                if release_source {
                    abi::emit_push_reg(ctx.emitter, "x0");
                }
                abi::emit_call_label(ctx.emitter, if release_source { "__rt_array_to_hash_steal" } else { "__rt_array_to_hash" }); // a consumed sole-owner string list moves its strings; any other source copies
                if release_source {
                    abi::emit_push_reg(ctx.emitter, "x0");
                    ctx.emitter.instruction("ldr x0, [sp, #16]");               // reload the transferable source indexed array from the stack
                    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
                    abi::emit_pop_reg(ctx.emitter, "x0");
                    abi::emit_pop_reg(ctx.emitter, "x1");
                }
                ctx.emitter.instruction(&format!("b {}", done));                // skip the boxed-Mixed union path for uniform payloads
            }
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_load_int_immediate(ctx.emitter, "x0", 16);
            abi::emit_load_int_immediate(ctx.emitter, "x1", runtime_value_tag(&PhpType::Mixed) as i64);
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.instruction("mov x1, x0");                              // pass the empty temporary hash as the right union operand
            abi::emit_pop_reg(ctx.emitter, "x0");
            // Keep both operands across the union so the fresh temporary hash can always be
            // released and a source whose ownership is proven transferable can be consumed.
            // Borrowed/local sources must remain alive for later reads.
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_push_reg(ctx.emitter, "x1");
            abi::emit_call_label(ctx.emitter, "__rt_array_hash_union");
            abi::emit_push_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // reload the empty temporary hash from the stack
            abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            if release_source {
                ctx.emitter.instruction("ldr x0, [sp, #32]");                   // reload the transferable source indexed array from the stack
                abi::emit_call_label(ctx.emitter, "__rt_decref_array");
            }
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_pop_reg(ctx.emitter, "x1");
            abi::emit_pop_reg(ctx.emitter, "x1");
            if result_value_ty == PhpType::Mixed {
                abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
            }
            if let Some(boxed_mixed) = &boxed_mixed {
                ctx.emitter.instruction(&format!("b {}", done));                // keep ordinary indexed-array promotion out of the boxed-Mixed conversion arm
                ctx.emitter.label(boxed_mixed);
                abi::emit_pop_reg(ctx.emitter, "x0");
                abi::emit_call_label(ctx.emitter, "__rt_mixed_to_owned_hash"); // detach a raw Mixed-entry hash from the boxed dynamic array value
                ctx.emitter.instruction(&format!("b {}", done));                // the owned hash already has the requested Mixed entry representation
            }
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            let already_hash = ctx.next_label("array_to_hash_already_hash");
            let convert = ctx.next_label("array_to_hash_convert");
            let boxed_mixed = (result_value_ty == PhpType::Mixed)
                .then(|| ctx.next_label("array_to_hash_boxed_mixed"));
            let done = ctx.next_label("array_to_hash_done");
            ctx.load_value_to_reg(array, "rax")?;
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp rax, 3");                              // check whether the source is already associative hash storage
            ctx.emitter.instruction(&format!("je {}", already_hash));           // reuse already-promoted hashes without reinterpreting them as indexed arrays
            ctx.emitter.instruction("cmp rax, 2");                              // check whether the source is still indexed-array storage
            ctx.emitter.instruction(&format!("je {}", convert));                // convert indexed arrays to hash storage
            if let Some(boxed_mixed) = &boxed_mixed {
                ctx.emitter.instruction("cmp rax, 5");                          // boxed Mixed cells need value-level conversion before hash normalization
                ctx.emitter.instruction(&format!("je {}", boxed_mixed));        // avoid passing the Mixed wrapper where a raw hash payload is required
            }
            ctx.emitter.label(&already_hash);
            abi::emit_pop_reg(ctx.emitter, "rax");
            // The result is an owner on every arm: a source this conversion may not consume keeps
            // its reference, so the reused hash takes one of its own whatever the entry type.
            if !release_source {
                abi::emit_incref_if_refcounted(
                    ctx.emitter,
                    &PhpType::AssocArray {
                        key: Box::new(PhpType::Mixed),
                        value: Box::new(PhpType::Mixed),
                    },
                );
            }
            if result_value_ty == PhpType::Mixed {
                ctx.emitter.instruction("mov rdi, rax");                        // pass the existing hash to the Mixed-entry conversion helper
                abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
            }
            ctx.emitter.instruction(&format!("jmp {}", done));                  // finish after reusing an existing hash payload
            ctx.emitter.label(&convert);
            abi::emit_pop_reg(ctx.emitter, "rdi");
            if result_value_ty != PhpType::Mixed {
                if release_source {
                    abi::emit_push_reg(ctx.emitter, "rdi");
                }
                abi::emit_call_label(ctx.emitter, if release_source { "__rt_array_to_hash_steal" } else { "__rt_array_to_hash" }); // a consumed sole-owner string list moves its strings; any other source copies
                if release_source {
                    abi::emit_push_reg(ctx.emitter, "rax");
                    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");   // reload the transferable source indexed array from the stack
                    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
                    abi::emit_pop_reg(ctx.emitter, "rax");
                    abi::emit_pop_reg(ctx.emitter, "rsi");
                }
                ctx.emitter.instruction(&format!("jmp {}", done));              // skip the boxed-Mixed union path for uniform payloads
            }
            abi::emit_push_reg(ctx.emitter, "rdi");
            abi::emit_load_int_immediate(ctx.emitter, "rdi", 16);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", runtime_value_tag(&PhpType::Mixed) as i64);
            abi::emit_call_label(ctx.emitter, "__rt_hash_new");
            ctx.emitter.instruction("mov rsi, rax");                            // pass the empty temporary hash as the right union operand
            abi::emit_pop_reg(ctx.emitter, "rdi");
            // Keep both operands across the union so the fresh temporary hash can always be
            // released and a source whose ownership is proven transferable can be consumed.
            // Borrowed/local sources must remain alive for later reads.
            abi::emit_push_reg(ctx.emitter, "rdi");
            abi::emit_push_reg(ctx.emitter, "rsi");
            abi::emit_call_label(ctx.emitter, "__rt_array_hash_union");
            abi::emit_push_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");           // reload the empty temporary hash from the stack
            abi::emit_call_label(ctx.emitter, "__rt_decref_hash");
            if release_source {
                ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 32]");       // reload the transferable source indexed array from the stack
                abi::emit_call_label(ctx.emitter, "__rt_decref_array");
            }
            abi::emit_pop_reg(ctx.emitter, "rax");
            abi::emit_pop_reg(ctx.emitter, "rsi");
            abi::emit_pop_reg(ctx.emitter, "rsi");
            if result_value_ty == PhpType::Mixed {
                ctx.emitter.instruction("mov rdi, rax");                        // pass the promoted hash to the Mixed-entry conversion helper
                abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
            }
            if let Some(boxed_mixed) = &boxed_mixed {
                ctx.emitter.instruction(&format!("jmp {}", done));              // keep ordinary indexed-array promotion out of the boxed-Mixed conversion arm
                ctx.emitter.label(boxed_mixed);
                abi::emit_pop_reg(ctx.emitter, "rdi");
                abi::emit_call_label(ctx.emitter, "__rt_mixed_to_owned_hash"); // detach a raw Mixed-entry hash from the boxed dynamic array value
                ctx.emitter.instruction(&format!("jmp {}", done));              // the owned hash already has the requested Mixed entry representation
            }
            ctx.emitter.label(&done);
        }
    }
    store_if_result(ctx, inst)
}

/// Converts a boxed gradual array into an independently owned Mixed-valued hash.
pub(super) fn lower_mixed_to_hash(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expects exactly one operand",
            inst.op.name()
        )));
    }
    let source = expect_operand(inst, 0)?;
    let source_ty = ctx.value_php_type(source)?.codegen_repr();
    if !matches!(source_ty, PhpType::Mixed | PhpType::Union(_)) {
        return Err(CodegenIrError::invalid_module(format!(
            "{} expects a boxed gradual operand, got {:?}",
            inst.op.name(),
            source_ty
        )));
    }
    // The RESULT type picks the owned container this boundary builds: a list target keeps an
    // indexed source indexed, which is what every consumer that trusts the static type needs.
    let list_result = matches!(inst.result_php_type.codegen_repr(), PhpType::Array(_));
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(source, arg_reg)?;
    abi::emit_push_reg(ctx.emitter, arg_reg);
    // `__rt_mixed_unbox` reads the boxed cell from the integer RESULT register (`rax` on x86_64).
    abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), arg_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let accepted = ctx.next_label("mixed_to_hash_array");
    let indexed = ctx.next_label("mixed_to_hash_indexed");
    let wrong = ctx.next_label("mixed_to_hash_wrong_type");
    let done = ctx.next_label("mixed_to_hash_done");
    // A hash target accepts both runtime shapes at one label; a list target has to tell them
    // apart, because only the indexed shape survives without discarding keys.
    let indexed_label = if list_result { &indexed } else { &accepted };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #4");                              // runtime tag 4 denotes indexed array storage
            ctx.emitter.instruction(&format!("b.eq {}", indexed_label));        // indexed arrays satisfy the generic PHP array boundary
            ctx.emitter.instruction("cmp x0, #5");                              // runtime tag 5 denotes associative array storage
            ctx.emitter.instruction(&format!("b.eq {}", accepted));             // associative arrays satisfy the same array boundary
            ctx.emitter.instruction(&format!("b {}", wrong));                   // every other runtime type violates the boundary
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 4");                              // runtime tag 4 denotes indexed array storage
            ctx.emitter.instruction(&format!("je {}", indexed_label));          // indexed arrays satisfy the generic PHP array boundary
            ctx.emitter.instruction("cmp rax, 5");                              // runtime tag 5 denotes associative array storage
            ctx.emitter.instruction(&format!("je {}", accepted));               // associative arrays satisfy the same array boundary
            ctx.emitter.instruction(&format!("jmp {}", wrong));                 // every other runtime type violates the boundary
        }
    }
    ctx.emitter.label(&wrong);
    let scratch_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, scratch_reg);
    let type_error_label = ctx.next_label("mixed_to_hash_type_error");
    // A builtin argument boundary names its parameter (`array_values(): Argument #1 ($array)`);
    // any other boundary keeps php's anonymous `Value`.
    let subject = match inst.immediate {
        Some(crate::ir::Immediate::Data(data)) => ctx
            .module
            .data
            .strings
            .get(data.as_raw() as usize)
            .cloned()
            .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))?,
        _ => "Value".to_string(),
    };
    super::builtins::arrays::union_type_guard::emit_mixed_wrong_tag_type_error_dispatch(
        ctx,
        &type_error_label,
        &|given| format!("{subject} must be of type array, {} given", given),
    );
    if list_result {
        ctx.emitter.label(&indexed);
        emit_owned_mixed_list_from_unboxed_payload(ctx);
        match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.emitter.instruction(&format!("b {}", done)),   // the list is already owned and element-normalized
            Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {}", done)),  // the list is already owned and element-normalized
        }
    }
    ctx.emitter.label(&accepted);
    abi::emit_pop_reg(ctx.emitter, arg_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_to_owned_hash");
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Turns the just-unboxed INDEXED payload into an owned list whose slots hold boxed Mixed cells.
///
/// `__rt_mixed_unbox` left the array pointer in the payload register and this boundary's saved
/// copy of the boxed cell on the stack, which the pop here drops. The incref before the widening
/// is not bookkeeping: `__rt_array_to_mixed` consumes an owner slot and splits through
/// `__rt_array_ensure_unique`, which only clones when the refcount says the array is SHARED, so a
/// borrowed source that reached it looking unique had its element slots rewritten in place —
/// the caller-corruption the argument boundary was fixed for. Making it visibly shared forces the
/// clone and the same call consumes that reference, leaving one owned list behind.
fn emit_owned_mixed_list_from_unboxed_payload(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_pop_reg(ctx.emitter, "x9");                               // drop the saved boxed cell; the payload register holds the array
            ctx.emitter.instruction("mov x0, x1");                              // widen the unboxed indexed payload, not the cell
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction("ldr x1, [x0, #-8]");                       // load the packed header to recover the runtime slot tag
            ctx.emitter.instruction("lsr x1, x1, #8");                          // move the runtime value_type byte into the low bits
            ctx.emitter.instruction("and x1, x1, #0x7f");                       // isolate the source element tag for Mixed boxing
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
        }
        Arch::X86_64 => {
            abi::emit_pop_reg(ctx.emitter, "r10");                              // drop the saved boxed cell; the payload register holds the array
            ctx.emitter.instruction("mov rax, rdi");                            // widen the unboxed indexed payload, not the cell
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            ctx.emitter.instruction("mov rdi, rax");                            // pass the owned indexed array to the widening helper
            ctx.emitter.instruction("mov rsi, QWORD PTR [rdi - 8]");            // load the packed header to recover the runtime slot tag
            ctx.emitter.instruction("shr rsi, 8");                              // move the runtime value_type byte into the low bits
            ctx.emitter.instruction("and rsi, 0x7f");                           // isolate the source element tag for Mixed boxing
            abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
        }
    }
}

/// Selects what an indexed-array element read does with the payload it loads.
#[derive(Clone, Copy)]
enum ArrayGetMode {
    /// Plain rvalue read: the result carries a caller reference, so refcounted payloads are
    /// increfed on the way out.
    Retaining,
    /// Copy-on-write fetch for a by-reference `foreach` source: the element is separated from
    /// any co-owner through `helper`, the separated container is published back into the parent
    /// slot, and the result is handed back BORROWED — the parent slot owns it, the reader does
    /// not.
    ForWrite {
        /// Runtime COW helper matching the element's container kind.
        helper: &'static str,
    },
    /// Nested-write fetch for a boxed Mixed slot: retain the owning cell so the later write can
    /// publish a replacement back into the parent container.
    MixedForWrite,
}

/// Lowers one append into a private, preallocated, int-shaped array.
///
/// The producer proved uniqueness, non-null storage, the int slot shape and spare capacity, so
/// the store is one payload write plus the header length increment: no COW split, growth,
/// metadata check or source-local writeback remains. The array pointer is unchanged.
pub(super) fn lower_array_push_reserved(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let value = expect_operand(inst, 1)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(value, "x1")?;
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("ldr x10, [x9]");                           // load the current logical length
            ctx.emitter.instruction("add x11, x9, #24");                        // skip the indexed-array header to the payload base
            ctx.emitter.instruction("str x1, [x11, x10, lsl #3]");              // store the appended int in the reserved slot
            ctx.emitter.instruction("add x10, x10, #1");                        // advance the logical length
            ctx.emitter.instruction("str x10, [x9]");                           // publish the updated length
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(value, "rsi")?;
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov r10, QWORD PTR [rdi]");                // load the current logical length
            ctx.emitter.instruction("mov QWORD PTR [rdi + 24 + r10 * 8], rsi"); // store the appended int in the reserved slot
            ctx.emitter.instruction("add r10, 1");                              // advance the logical length
            ctx.emitter.instruction("mov QWORD PTR [rdi], r10");                // publish the updated length
        }
    }
    Ok(())
}

/// Lowers the typed-array reduction helper call.
///
/// The producer proved the receiver is a private, non-null, int-shaped packed array and that
/// `[start, end)` is in bounds. The helper reproduces PHP's left-to-right `+` sequence with
/// int-to-float promotion and returns an owned Mixed cell; the seed is borrowed.
pub(super) fn lower_array_sum_int(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let start = expect_operand(inst, 1)?;
    let end = expect_operand(inst, 2)?;
    let seed = expect_operand(inst, 3)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            ctx.load_value_to_reg(start, "x1")?;
            ctx.load_value_to_reg(end, "x2")?;
            ctx.load_value_to_reg(seed, "x3")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.load_value_to_reg(start, "rsi")?;
            ctx.load_value_to_reg(end, "rdx")?;
            ctx.load_value_to_reg(seed, "rcx")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_sum_int");
    store_if_result(ctx, inst)
}

/// Lowers the one-time exact sum probe used by the loop-invariant sum cache.
pub(super) fn lower_array_sum_probe_small(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_sum_probe_small");
    store_if_result(ctx, inst)
}

/// Lowers the cached small/general raw sum dispatch selected by the loop-invariant proof.
pub(super) fn lower_array_sum_int_cached(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let flag = expect_operand(inst, 1)?;
    let general = ctx.next_label("array_sum_int_cached_general");
    let done = ctx.next_label("array_sum_int_cached_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            ctx.load_value_to_reg(flag, "x1")?;
            abi::emit_load_int_immediate(ctx.emitter, "x2", i64::MIN);
            ctx.emitter.instruction("cmp x1, x2");                              // did the probe produce an exact small sum?
            ctx.emitter.instruction(&format!("b.eq {general}"));                // otherwise use the exact guarded reducer
            ctx.emitter.instruction("mov x0, x1");                              // return the cached exact sum
            ctx.emitter.instruction(&format!("b {done}"));                      // skip the guarded reducer
            ctx.emitter.label(&general);
            super::core_builtins::prepare_deferred_call_site(ctx, inst)?;
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction("ldr x2, [x0]");                            // pass the packed element count as the exclusive end
            ctx.emitter.instruction("mov x1, xzr");                             // the whole array is summed from index zero
            abi::emit_call_label(ctx.emitter, "__rt_array_sum_int_value");
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.load_value_to_reg(flag, "rsi")?;
            ctx.emitter.instruction("mov rax, 0x8000000000000000");             // sentinel for an invalid probe
            ctx.emitter.instruction("cmp rsi, rax");                            // did the probe produce an exact small sum?
            ctx.emitter.instruction(&format!("je {general}"));                  // otherwise use the exact guarded reducer
            ctx.emitter.instruction("mov rax, rsi");                            // return the cached exact sum
            ctx.emitter.instruction(&format!("jmp {done}"));                    // skip the guarded reducer
            ctx.emitter.label(&general);
            super::core_builtins::prepare_deferred_call_site(ctx, inst)?;
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov rdx, QWORD PTR [rdi]");                // pass the packed element count as the exclusive end
            ctx.emitter.instruction("xor esi, esi");                            // the whole array is summed from index zero
            abi::emit_call_label(ctx.emitter, "__rt_array_sum_int_value");
            ctx.emitter.label(&done);
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers the allocation-free `array_sum()` value entry selected by the int sink.
///
/// The producer proved the packed receiver is `array<int>` and that the boxed result is
/// observed only through an `(int)` cast, so the helper returns the raw sum (or PHP's warned
/// float-to-int conversion when the running sum promoted to double).
pub(super) fn lower_array_sum_int_value(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction("ldr x2, [x0]");                            // pass the packed element count as the exclusive end
            ctx.emitter.instruction("mov x1, xzr");                             // the whole array is summed from index zero
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov rdx, QWORD PTR [rdi]");                // pass the packed element count as the exclusive end
            ctx.emitter.instruction("xor esi, esi");                            // the whole array is summed from index zero
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_sum_int_value");
    store_if_result(ctx, inst)
}

/// Lowers a proven in-bounds read of a private int-shaped indexed array.
///
/// The producing pass proved the receiver cannot be null, hash-promoted, or widened, and that
/// `0 <= index < length` holds on every path that reaches the read. The element is therefore one
/// raw int word at the fixed payload offset: no null fallback, bounds check, storage-kind
/// dispatch, or missing-key warning remains, and the result is a plain PHP int.
pub(super) fn lower_array_get_unchecked(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    let elem_ty = indexed_array_element_type(&ctx.value_php_type(array)?, inst)?;
    if elem_ty.codegen_repr() != PhpType::Int
        || inst.result_php_type.codegen_repr() != PhpType::Int
    {
        return Err(CodegenIrError::invalid_module(format!(
            "array_get_unchecked requires an int element and int result, got {:?} -> {:?}",
            elem_ty, inst.result_php_type
        )));
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(index, "x0")?;
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("add x10, x9, #24");                        // skip the indexed-array header to the payload base
            ctx.emitter.instruction("ldr x0, [x10, x0, lsl #3]");               // load the proven in-bounds int slot
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(index, "rax")?;
            ctx.load_value_to_reg(array, "r11")?;
            ctx.emitter.instruction("mov rax, QWORD PTR [r11 + rax*8 + 24]");   // load the proven in-bounds int slot
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers an indexed-array element read with PHP null-sentinel fallback on misses.
pub(super) fn lower_array_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    warn_on_missing: bool,
) -> Result<()> {
    lower_array_get_in_mode(ctx, inst, warn_on_missing, ArrayGetMode::Retaining)
}

/// Lowers `ArrayGetForWrite`: the same element read as `array_get`, missing-key warning and
/// null-container sentinel fallback included, but the element is copy-on-write separated and
/// returned without a caller reference.
///
/// A by-reference `foreach` mutates the container it iterates in place, and `iter_start` gets
/// there through `__rt_array_ensure_unique`, which copies whenever the source is shared. The
/// plain `array_get` read hands the loop the parent's container PLUS a reference of its own, so
/// the element sat at refcount 2, the loop copied it, wrote into the copy and dropped it: every
/// write was lost (issue #580).
///
/// Simply skipping the retain is not enough, and is in fact worse: `__rt_array_ensure_unique`
/// CONSUMES one reference from the source when it splits, so on a genuinely shared element that
/// decrement would come out of the parent's own reference and leave the parent slot dangling.
/// This op therefore does the splits itself — the receiver first, then the element — publishing
/// each back into the slot it came from, exactly as PHP separates `$a` and then `$a[0]` before
/// iterating it by reference. What reaches the loop is unique, so `iter_start`'s own
/// `ensure_unique` is a no-op and the writes land in the container the parent holds.
///
/// Boxed `Mixed` elements use the nested-write ownership contract from issue #555 instead: the
/// stored cell is retained and returned so later write-back can publish any replacement into the
/// parent. Statically typed array/hash elements use the copy-on-write path from issue #580.
pub(super) fn lower_array_get_for_write(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let elem_ty = indexed_array_element_type(&ctx.value_php_type(array)?, inst)?;
    require_array_get_result(&elem_ty, inst)?;
    if matches!(inst.result_php_type.codegen_repr(), PhpType::Mixed) {
        return lower_array_get_in_mode(ctx, inst, true, ArrayGetMode::MixedForWrite);
    }
    let helper = array_get_for_write_cow_helper(&elem_ty).ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "array_get_for_write element PHP type {:?}",
            elem_ty
        ))
    })?;
    separate_get_for_write_receiver(ctx, array, "__rt_array_ensure_unique")?;
    lower_array_get_in_mode(ctx, inst, true, ArrayGetMode::ForWrite { helper })
}

/// Separates the receiver itself before its element slot is rewritten.
///
/// PHP separates `$a` on the way to separating `$a[0]`, and so does elephc's element WRITE path:
/// `$a[0] = ...` splits the receiver inside `__rt_array_set_*` and stores the unique pointer back
/// to the source local. Fetch-for-write publishes a new element pointer into the receiver's
/// payload, so it owes the same guarantee — otherwise `$b = $a; foreach ($a[0] as &$v)` would
/// mutate storage `$b` still observes.
///
/// Only receivers that came from a local (or a global mirrored through one) are separated here:
/// the split returns a NEW container, and without a slot to publish it to the caller would keep
/// reading the old one. A chained receiver needs no split at this point anyway — the lowering
/// walks `$a[0][0]` down to its base local and fetches every level for write on the way back up,
/// so an inner level always hands the next one a container that is already unique.
///
/// `helper` selects the copy-on-write split matching the receiver's own container kind:
/// `__rt_array_ensure_unique` for an indexed receiver, `__rt_hash_ensure_unique` for a hash one.
pub(super) fn separate_get_for_write_receiver(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    helper: &str,
) -> Result<()> {
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    if receiver.slot().is_none() { return Ok(()); }
    receiver.reload_local_value(ctx, array)?;
    receiver.prepare_consuming_storeback(ctx, array)?;
    let arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    ctx.load_value_to_reg(array, arg_reg)?;
    abi::emit_call_label(ctx.emitter, helper);
    ctx.store_result_value(array)?;
    receiver.store_back_container_writeback(ctx, array)?;
    ctx.writeback_global_array_source(array)
}

/// Returns the copy-on-write helper that separates an element of this type, if there is one.
///
/// Only the two container shapes need — and survive — the split: an indexed array and a hash,
/// each with its own clone helper. Everything else is rejected. `Mixed` in particular is not a
/// single container to separate: its slot can hold an invoker ref-cell marker whose read
/// materializes a freshly boxed value instead of the slot's own storage.
///
/// Shared with the hash receiver path: what selects the helper is the ELEMENT's container kind,
/// which is independent of whether the receiver holding it is indexed or associative.
pub(super) fn array_get_for_write_cow_helper(elem_ty: &PhpType) -> Option<&'static str> {
    match elem_ty.codegen_repr() {
        PhpType::Array(_) => Some("__rt_array_ensure_unique"),
        PhpType::AssocArray { .. } => Some("__rt_hash_ensure_unique"),
        _ => None,
    }
}

/// Lowers an indexed-array element read under the requested ownership mode.
fn lower_array_get_in_mode(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    warn_on_missing: bool,
    mode: ArrayGetMode,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    let elem_ty = indexed_array_element_type(&ctx.value_php_type(array)?, inst)?;
    require_array_get_result(&elem_ty, inst)?;
    let result_ty = inst.result_php_type.codegen_repr();
    if matches!(result_ty, PhpType::Mixed) {
        return lower_array_get_runtime_mixed(
            ctx,
            inst,
            array,
            index,
            warn_on_missing,
            matches!(mode, ArrayGetMode::MixedForWrite),
        );
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_array_get_aarch64(
            ctx,
            inst,
            array,
            index,
            &elem_ty,
            &result_ty,
            warn_on_missing,
            mode,
        ),
        Arch::X86_64 => lower_array_get_x86_64(
            ctx,
            inst,
            array,
            index,
            &elem_ty,
            &result_ty,
            warn_on_missing,
            mode,
        ),
    }
}

/// Lowers `LoadArrayElemRefCell` to an addressable element cell.
///
/// Concrete receivers select inline indexed storage or a runtime-promoted hash. A boxed Mixed
/// receiver is first split away from its aliases (`separate_shared_mixed_array_receiver`) and
/// then normalized to a Mixed-entry hash, updating that unique box in place, so recursive
/// nested-source preparation always returns a managed tag-11 cell rather than retaining an
/// interior indexed slot as though it were heap-owned.
pub(super) fn lower_load_array_elem_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let create_missing = inst.op == Op::LoadArrayElemRefCell;
    let array = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    let array_ty = ctx.value_php_type(array)?;
    if create_missing
        && matches!(array_ty.codegen_repr(), PhpType::Array(elem) if elem.codegen_repr() == PhpType::Mixed)
    {
        let receiver = ReceiverPlace::resolve(ctx, array)?;
        receiver.require_writable("runtime-shaped array element reference")?;
        receiver.reload_local_value(ctx, array)?;
        receiver.prepare_consuming_storeback(ctx, array)?;
        ctx.load_value_to_result(array)?;
        super::iterators::convert_loaded_indexed_source_to_hash(ctx);
        ctx.store_result_value(array)?;
        receiver.store_back_container_writeback(ctx, array)?;
        return lower_hash_elem_ref_cell(ctx, inst, array, index, true);
    }
    if matches!(array_ty.codegen_repr(), PhpType::AssocArray { .. }) {
        return lower_hash_elem_ref_cell(ctx, inst, array, index, create_missing);
    }
    if matches!(array_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        let receiver = ReceiverPlace::resolve(ctx, array)?;
        receiver.reload_local_value(ctx, array)?;
        separate_shared_mixed_array_receiver(ctx, &receiver, array)?;
        return match ctx.emitter.target.arch {
            Arch::AArch64 => lower_load_mixed_array_elem_ref_cell_aarch64(
                ctx, inst, array, index, create_missing,
            ),
            Arch::X86_64 => lower_load_mixed_array_elem_ref_cell_x86_64(
                ctx, inst, array, index, create_missing,
            ),
        };
    }
    let elem_ty = indexed_array_element_type(&array_ty, inst)?;
    let elem_size = ref_cell_element_size(&elem_ty.codegen_repr());
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_load_array_elem_ref_cell_aarch64(ctx, inst, array, index, elem_size),
        Arch::X86_64 => lower_load_array_elem_ref_cell_x86_64(ctx, inst, array, index, elem_size),
    }
}

/// Resolves a writable hash entry, inserting boxed null when the key is absent.
///
/// The receiver is separated and republished before exposing its entry. Insertion may grow the
/// table, so that replacement is published a second time before the final lookup promotes the
/// entry to a persistent tag-11 reference cell.
fn lower_hash_elem_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash: ValueId,
    key: ValueId,
    create_missing: bool,
) -> Result<()> {
    let receiver = ReceiverPlace::resolve(ctx, hash)?;
    receiver.require_writable("hash element reference")?;
    receiver.reload_local_value(ctx, hash)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            lower_hash_elem_ref_cell_aarch64(ctx, hash, key, &receiver, create_missing)?
        }
        Arch::X86_64 => {
            lower_hash_elem_ref_cell_x86_64(ctx, hash, key, &receiver, create_missing)?
        }
    }
    store_ref_cell_pointer_result(ctx, inst)
}

/// Resolves a writable hash entry reference on AArch64.
fn lower_hash_elem_ref_cell_aarch64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    receiver: &ReceiverPlace,
    create_missing: bool,
) -> Result<()> {
    let found = ctx.next_label("hash_elem_ref_found");
    let done = ctx.next_label("hash_elem_ref_done");
    receiver.prepare_consuming_storeback(ctx, hash)?;
    ctx.load_value_to_reg(hash, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
    ctx.store_result_value(hash)?;
    receiver.store_back_container_writeback(ctx, hash)?;
    super::hashes::materialize_hash_key_aarch64(ctx, key)?;
    ctx.load_value_to_reg(hash, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction(&format!("cbnz x4, {found}"));                      // skip insertion when the requested key already exists

    if create_missing {
        receiver.reprepare_consuming_storeback(ctx, hash)?;
        crate::codegen::literal_defaults::emit_boxed_null_literal_to_result(ctx);
        abi::emit_push_reg(ctx.emitter, "x0");
        super::hashes::materialize_hash_key_aarch64_after_first(ctx, key)?;
        abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
        ctx.load_value_to_reg(hash, "x0")?;
        abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        abi::emit_pop_reg(ctx.emitter, "x3");
        ctx.emitter.instruction("mov x4, xzr");                                 // boxed null occupies only the low hash payload word
        abi::emit_load_int_immediate(ctx.emitter, "x5", runtime_value_tag(&PhpType::Mixed) as i64);
        abi::emit_call_label(ctx.emitter, "__rt_hash_set");
        ctx.store_result_value(hash)?;
        receiver.store_back_container_writeback(ctx, hash)?;
        super::hashes::materialize_hash_key_aarch64_after_first(ctx, key)?;
        ctx.load_value_to_reg(hash, "x0")?;
        abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    } else {
        super::hashes::emit_undefined_hash_key_warning_aarch64(ctx, key)?;
        abi::emit_load_int_immediate(ctx.emitter, "x0", 0);
        ctx.emitter.instruction(&format!("b {done}"));                          // a foreach source miss does not create an entry
    }

    ctx.emitter.label(&found);
    ctx.emitter.instruction("add x0, x4, #24");                                 // address the entry's low value word for reference promotion
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
    ctx.emitter.label(&done);
    Ok(())
}

/// Resolves a writable hash entry reference on x86_64.
fn lower_hash_elem_ref_cell_x86_64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
    receiver: &ReceiverPlace,
    create_missing: bool,
) -> Result<()> {
    let found = ctx.next_label("hash_elem_ref_found");
    let done = ctx.next_label("hash_elem_ref_done");
    receiver.prepare_consuming_storeback(ctx, hash)?;
    ctx.load_value_to_reg(hash, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
    ctx.store_result_value(hash)?;
    receiver.store_back_container_writeback(ctx, hash)?;
    super::hashes::materialize_hash_key_x86_64(ctx, key)?;
    ctx.load_value_to_reg(hash, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction("test r8, r8");                                     // check whether the requested key already exists
    ctx.emitter.instruction(&format!("jnz {found}"));                           // preserve an existing entry without overwriting its value

    if create_missing {
        receiver.reprepare_consuming_storeback(ctx, hash)?;
        crate::codegen::literal_defaults::emit_boxed_null_literal_to_result(ctx);
        abi::emit_push_reg(ctx.emitter, "rax");
        super::hashes::materialize_hash_key_x86_64_after_first(ctx, key)?;
        abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
        ctx.load_value_to_reg(hash, "rdi")?;
        abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
        abi::emit_pop_reg(ctx.emitter, "rcx");
        ctx.emitter.instruction("xor r8d, r8d");                                // boxed null occupies only the low hash payload word
        abi::emit_load_int_immediate(ctx.emitter, "r9", runtime_value_tag(&PhpType::Mixed) as i64);
        abi::emit_call_label(ctx.emitter, "__rt_hash_set");
        ctx.store_result_value(hash)?;
        receiver.store_back_container_writeback(ctx, hash)?;
        super::hashes::materialize_hash_key_x86_64_after_first(ctx, key)?;
        ctx.load_value_to_reg(hash, "rdi")?;
        abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    } else {
        super::hashes::emit_undefined_hash_key_warning_x86_64(ctx, key)?;
        abi::emit_load_int_immediate(ctx.emitter, "rax", 0);
        ctx.emitter.instruction(&format!("jmp {done}"));                        // a foreach source miss does not create an entry
    }

    ctx.emitter.label(&found);
    ctx.emitter.instruction("lea rdi, [r8 + 24]");                              // address the entry's low value word for reference promotion
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
    ctx.emitter.label(&done);
    Ok(())
}

/// Splits a shared Mixed cell before an element reference is taken through it.
///
/// PHP separates an array the moment one of its elements becomes a reference: after
/// `$b = $a; $r = &$a["x"]; $r = 2;` the copy still reads `$b["x"] === 1`. A `mixed` receiver (a
/// `mixed` or declared `array` parameter, a `mixed` local) shares its cell with every alias
/// through `Acquire`, and the arch lowerings below rewrite that cell in place -- tag, payload,
/// the promoted hash -- so every alias observed the reference and every write made through it.
/// The mutating builtins already separate through `__rt_array_cell_ensure_unique` before they
/// touch a boxed payload (`prepare_boxed_array_receiver`); this is the same step for the
/// reference path, published back through the receiver's place so the local, ref cell, property
/// or global names the unique cell from here on.
///
/// A cell that does not hold an array (null, a scalar, an object) is left alone: the arch
/// lowering answers it with no addressable element, exactly as before, and the consuming
/// store-back must not be prepared for a cell that is never republished. An opaque receiver has
/// nowhere to publish a split cell and keeps the in-place behaviour.
fn separate_shared_mixed_array_receiver(
    ctx: &mut FunctionContext<'_>,
    receiver: &ReceiverPlace,
    array: ValueId,
) -> Result<()> {
    if matches!(receiver, ReceiverPlace::Opaque) {
        return Ok(());
    }
    let skip = ctx.next_label("mixed_array_elem_ref_cell_not_array");
    ctx.load_value_to_result(array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {skip}"));                // a null cell holds no array to separate
            ctx.emitter.instruction("ldr x10, [x0]");                           // read the cell tag before touching allocation metadata
            ctx.emitter.instruction("sub x10, x10, #4");                        // array and hash tags become zero and one
            ctx.emitter.instruction("cmp x10, #1");                             // only the two PHP array layouts are separated
            ctx.emitter.instruction(&format!("b.hi {skip}"));                   // scalar, object and resource cells keep the in-place path
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // a null cell holds no array to separate
            ctx.emitter.instruction(&format!("jz {skip}"));                     // leave the non-array answer to the arch lowering
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // read the cell tag before touching allocation metadata
            ctx.emitter.instruction("sub r10, 4");                              // array and hash tags become zero and one
            ctx.emitter.instruction("cmp r10, 1");                              // only the two PHP array layouts are separated
            ctx.emitter.instruction(&format!("ja {skip}"));                     // scalar, object and resource cells keep the in-place path
        }
    }
    receiver.prepare_consuming_storeback(ctx, array)?;
    ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    abi::emit_call_label(ctx.emitter, "__rt_array_cell_ensure_unique");
    ctx.store_result_value(array)?;
    receiver.store_back_after_consuming_split(ctx, array)?;
    ctx.emitter.label(&skip);
    Ok(())
}

/// Promotes the indexed payload of a Mixed cell to a Mixed-entry hash, publishing it first.
///
/// The cell pointer sits at the top of the temporary stack and the unboxed indexed array is in
/// the first argument register. The promoted hash is written into the cell BEFORE the old
/// packed array's owner is dropped: `__rt_decref_array` deep-frees at zero, and the cell is that
/// array's owner, so releasing first left the variable pointing at freed storage for the length
/// of the free. `convert_loaded_indexed_source_to_hash` keeps the release-first order because
/// its iterator callers hold the source in a register, not in a published cell. A payload that
/// is already a hash (kind 3, an addressable source promoted earlier) is only normalized.
fn promote_indexed_payload_into_mixed_cell(ctx: &mut FunctionContext<'_>) {
    let already_hash = ctx.next_label("mixed_array_elem_ref_payload_already_hash");
    let done = ctx.next_label("mixed_array_elem_ref_payload_promoted");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #3");                              // a source promoted earlier must not be reread as indexed
            ctx.emitter.instruction(&format!("b.eq {already_hash}"));           // normalize an existing hash without a second promotion
            ctx.emitter.instruction("ldr x0, [sp]");                            // reload the indexed payload for promotion
            abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
            ctx.emitter.instruction("ldr x9, [sp, #16]");                       // reload the owning Mixed cell
            ctx.emitter.instruction("mov x10, #5");                             // runtime tag 5 publishes associative hash storage
            ctx.emitter.instruction("str x10, [x9]");                           // publish the hash tag before the old payload is released
            ctx.emitter.instruction("str x0, [x9, #8]");                        // publish the promoted hash into the cell
            ctx.emitter.instruction("str xzr, [x9, #16]");                      // clear the unused high payload word
            abi::emit_push_reg(ctx.emitter, "x0");
            ctx.emitter.instruction("ldr x0, [sp, #16]");                       // the indexed owner the published hash replaced
            abi::emit_call_label(ctx.emitter, "__rt_decref_array");
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_pop_reg(ctx.emitter, "x9");
            ctx.emitter.instruction(&format!("b {done}"));                      // join the already-hash and promoted results
            ctx.emitter.label(&already_hash);
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "rdi");
            ctx.emitter.instruction("mov rax, rdi");                            // `__rt_heap_kind` probes the pointer in the RESULT register, not `rdi`
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp rax, 3");                              // a source promoted earlier must not be reread as indexed
            ctx.emitter.instruction(&format!("je {already_hash}"));             // normalize an existing hash without a second promotion
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                // reload the indexed payload for promotion
            abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
            ctx.emitter.instruction("mov rdi, rax");                            // widen the promoted hash entries to boxed Mixed
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
            ctx.emitter.instruction("mov r10, QWORD PTR [rsp + 16]");           // reload the owning Mixed cell
            ctx.emitter.instruction("mov QWORD PTR [r10], 5");                  // publish the hash tag before the old payload is released
            ctx.emitter.instruction("mov QWORD PTR [r10 + 8], rax");            // publish the promoted hash into the cell
            ctx.emitter.instruction("mov QWORD PTR [r10 + 16], 0");             // clear the unused high payload word
            abi::emit_push_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");           // the indexed owner the published hash replaced
            abi::emit_call_label(ctx.emitter, "__rt_decref_array");
            abi::emit_pop_reg(ctx.emitter, "rax");
            abi::emit_pop_reg(ctx.emitter, "r10");
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join the already-hash and promoted results
            ctx.emitter.label(&already_hash);
            abi::emit_pop_reg(ctx.emitter, "rdi");
            abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
        }
    }
    ctx.emitter.label(&done);
}

/// Resolves an element reference through a boxed Mixed container on AArch64.
fn lower_load_mixed_array_elem_ref_cell_aarch64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    index: ValueId,
    create_missing: bool,
) -> Result<()> {
    let indexed_label = ctx.next_label("mixed_array_elem_ref_indexed");
    let hash_label = ctx.next_label("mixed_array_elem_ref_hash");
    let fetch_label = ctx.next_label("mixed_array_elem_ref_fetch");
    let missing_label = ctx.next_label("mixed_array_elem_ref_missing");
    let null_label = ctx.next_label("mixed_array_elem_ref_null");
    let done_label = ctx.next_label("mixed_array_elem_ref_done");
    ctx.load_value_to_reg(array, "x0")?;
    abi::emit_push_reg(ctx.emitter, "x0");
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.instruction("cmp x0, #4");                                      // runtime tag 4 identifies an indexed child container
    ctx.emitter.instruction(&format!("b.eq {indexed_label}"));                  // promote indexed children before exposing an element reference
    ctx.emitter.instruction("cmp x0, #5");                                      // runtime tag 5 identifies an associative child container
    ctx.emitter.instruction(&format!("b.eq {hash_label}"));                     // normalize existing hashes to Mixed entry storage
    ctx.emitter.instruction(&format!("b {null_label}"));                        // non-array Mixed payloads have no addressable element

    ctx.emitter.label(&indexed_label);
    ctx.emitter.instruction("mov x0, x1");                                      // pass the unboxed indexed child to publish-first hash promotion
    promote_indexed_payload_into_mixed_cell(ctx);
    ctx.emitter.instruction(&format!("b {fetch_label}"));                       // fetch the requested entry from the published hash

    ctx.emitter.label(&hash_label);
    ctx.emitter.instruction("mov x0, x1");                                      // pass the unboxed hash child to Mixed-entry normalization
    abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");

    ctx.emitter.label(&fetch_label);
    ctx.emitter.instruction("ldr x9, [sp]");                                    // reload the owning Mixed box after container conversion
    ctx.emitter.instruction("mov x10, #5");                                     // runtime tag 5 publishes associative hash storage
    ctx.emitter.instruction("str x10, [x9]");                                   // update the box tag before exposing the replacement hash
    ctx.emitter.instruction("str x0, [x9, #8]");                                // write the normalized hash back into the parent entry box
    ctx.emitter.instruction("str xzr, [x9, #16]");                              // clear the unused high payload word
    abi::emit_push_reg(ctx.emitter, "x0");
    super::hashes::materialize_hash_key_aarch64(ctx, index)?;
    abi::emit_pop_reg(ctx.emitter, "x0");
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction(&format!("cbz x4, {missing_label}"));               // handle a missing key according to address-of versus foreach semantics
    ctx.emitter.instruction("add x0, x4, #24");                                 // pass the matched hash entry's value-low address
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
    abi::emit_pop_reg(ctx.emitter, "x9");
    ctx.emitter.instruction(&format!("b {done_label}"));                        // return the managed tag-11 reference cell

    ctx.emitter.label(&missing_label);
    if create_missing {
        ctx.emitter.instruction("ldr x9, [sp]");                                // reload the owning Mixed box before inserting the missing key
        ctx.emitter.instruction("ldr x0, [x9, #8]");                            // recover the normalized hash pointer from its box
        abi::emit_push_reg(ctx.emitter, "x0");
        crate::codegen::literal_defaults::emit_boxed_null_literal_to_result(ctx);
        abi::emit_push_reg(ctx.emitter, "x0");
        super::hashes::materialize_hash_key_aarch64_after_first(ctx, index)?;
        abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
        abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        abi::emit_pop_reg(ctx.emitter, "x3");
        abi::emit_pop_reg(ctx.emitter, "x0");
        ctx.emitter.instruction("mov x4, xzr");                                 // boxed null occupies only the low hash payload word
        abi::emit_load_int_immediate(ctx.emitter, "x5", runtime_value_tag(&PhpType::Mixed) as i64);
        abi::emit_call_label(ctx.emitter, "__rt_hash_set");
        ctx.emitter.instruction("ldr x9, [sp]");                                // republish a hash pointer changed by insertion growth
        ctx.emitter.instruction("str x0, [x9, #8]");                            // keep the owning Mixed cell synchronized
        abi::emit_push_reg(ctx.emitter, "x0");
        super::hashes::materialize_hash_key_aarch64_after_first(ctx, index)?;
        abi::emit_pop_reg(ctx.emitter, "x0");
        abi::emit_call_label(ctx.emitter, "__rt_hash_get");
        ctx.emitter.instruction("add x0, x4, #24");                             // address the newly inserted entry payload
        abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
        abi::emit_pop_reg(ctx.emitter, "x9");
        ctx.emitter.instruction(&format!("b {done_label}"));                    // return the new managed entry cell
    } else {
        super::hashes::emit_undefined_hash_key_warning_aarch64(ctx, index)?;
        abi::emit_pop_reg(ctx.emitter, "x9");
        abi::emit_load_int_immediate(ctx.emitter, "x0", 0);
        ctx.emitter.instruction(&format!("b {done_label}"));                    // foreach source lookup leaves the hash unchanged
    }

    ctx.emitter.label(&null_label);
    abi::emit_pop_reg(ctx.emitter, "x9");
    abi::emit_load_int_immediate(ctx.emitter, "x0", 0);
    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Resolves an element reference through a boxed Mixed container on x86_64.
fn lower_load_mixed_array_elem_ref_cell_x86_64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    index: ValueId,
    create_missing: bool,
) -> Result<()> {
    let indexed_label = ctx.next_label("mixed_array_elem_ref_indexed");
    let hash_label = ctx.next_label("mixed_array_elem_ref_hash");
    let fetch_label = ctx.next_label("mixed_array_elem_ref_fetch");
    let missing_label = ctx.next_label("mixed_array_elem_ref_missing");
    let null_label = ctx.next_label("mixed_array_elem_ref_null");
    let done_label = ctx.next_label("mixed_array_elem_ref_done");
    ctx.load_value_to_reg(array, "rax")?;
    abi::emit_push_reg(ctx.emitter, "rax");
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    ctx.emitter.instruction("cmp rax, 4");                                      // runtime tag 4 identifies an indexed child container
    ctx.emitter.instruction(&format!("je {indexed_label}"));                    // promote indexed children before exposing an element reference
    ctx.emitter.instruction("cmp rax, 5");                                      // runtime tag 5 identifies an associative child container
    ctx.emitter.instruction(&format!("je {hash_label}"));                       // normalize existing hashes to Mixed entry storage
    ctx.emitter.instruction(&format!("jmp {null_label}"));                      // non-array Mixed payloads have no addressable element

    ctx.emitter.label(&indexed_label);
    promote_indexed_payload_into_mixed_cell(ctx);
    ctx.emitter.instruction(&format!("jmp {fetch_label}"));                     // fetch the requested entry from the published hash

    ctx.emitter.label(&hash_label);
    abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");

    ctx.emitter.label(&fetch_label);
    ctx.emitter.instruction("mov r10, QWORD PTR [rsp]");                        // reload the owning Mixed box after container conversion
    ctx.emitter.instruction("mov QWORD PTR [r10], 5");                          // publish associative hash storage in the Mixed tag
    ctx.emitter.instruction("mov QWORD PTR [r10 + 8], rax");                    // write the normalized hash back into the parent entry box
    ctx.emitter.instruction("mov QWORD PTR [r10 + 16], 0");                     // clear the unused high payload word
    abi::emit_push_reg(ctx.emitter, "rax");
    super::hashes::materialize_hash_key_x86_64(ctx, index)?;
    abi::emit_pop_reg(ctx.emitter, "rdi");
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction("test r8, r8");                                     // a missing key cannot supply a managed entry cell
    ctx.emitter.instruction(&format!("jz {missing_label}"));                    // handle a missing key according to address-of versus foreach semantics
    ctx.emitter.instruction("lea rdi, [r8 + 24]");                              // pass the matched hash entry's value-low address
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
    abi::emit_pop_reg(ctx.emitter, "r10");
    ctx.emitter.instruction(&format!("jmp {done_label}"));                      // return the managed tag-11 reference cell

    ctx.emitter.label(&missing_label);
    if create_missing {
        ctx.emitter.instruction("mov r10, QWORD PTR [rsp]");                    // reload the owning Mixed box before inserting the missing key
        ctx.emitter.instruction("mov rax, QWORD PTR [r10 + 8]");                // recover the normalized hash pointer from its box
        abi::emit_push_reg(ctx.emitter, "rax");
        crate::codegen::literal_defaults::emit_boxed_null_literal_to_result(ctx);
        abi::emit_push_reg(ctx.emitter, "rax");
        super::hashes::materialize_hash_key_x86_64_after_first(ctx, index)?;
        abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
        abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
        abi::emit_pop_reg(ctx.emitter, "rcx");
        abi::emit_pop_reg(ctx.emitter, "rdi");
        ctx.emitter.instruction("xor r8d, r8d");                                // boxed null occupies only the low hash payload word
        abi::emit_load_int_immediate(ctx.emitter, "r9", runtime_value_tag(&PhpType::Mixed) as i64);
        abi::emit_call_label(ctx.emitter, "__rt_hash_set");
        ctx.emitter.instruction("mov r10, QWORD PTR [rsp]");                    // republish a hash pointer changed by insertion growth
        ctx.emitter.instruction("mov QWORD PTR [r10 + 8], rax");                // keep the owning Mixed cell synchronized
        abi::emit_push_reg(ctx.emitter, "rax");
        super::hashes::materialize_hash_key_x86_64_after_first(ctx, index)?;
        abi::emit_pop_reg(ctx.emitter, "rdi");
        abi::emit_call_label(ctx.emitter, "__rt_hash_get");
        ctx.emitter.instruction("lea rdi, [r8 + 24]");                          // address the newly inserted entry payload
        abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
        abi::emit_pop_reg(ctx.emitter, "r10");
        ctx.emitter.instruction(&format!("jmp {done_label}"));                  // return the new managed entry cell
    } else {
        super::hashes::emit_undefined_hash_key_warning_x86_64(ctx, index)?;
        abi::emit_pop_reg(ctx.emitter, "r10");
        abi::emit_load_int_immediate(ctx.emitter, "rax", 0);
        ctx.emitter.instruction(&format!("jmp {done_label}"));                  // foreach source lookup leaves the hash unchanged
    }

    ctx.emitter.label(&null_label);
    abi::emit_pop_reg(ctx.emitter, "r10");
    abi::emit_load_int_immediate(ctx.emitter, "rax", 0);
    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Returns the inline storage width for an indexed-array element from its value type.
///
/// `Str` and `TaggedScalar` elements occupy a 16-byte `{ptr,len}` / `{payload,tag}` slot; all
/// other scalar and refcounted-pointer elements occupy a single 8-byte word.
fn ref_cell_element_size(elem_ty: &PhpType) -> i64 {
    if matches!(elem_ty, PhpType::Str | PhpType::TaggedScalar) {
        16
    } else {
        8
    }
}

/// Lowers `LoadArrayElemRefCell` for AArch64: returns the element address in the int result reg.
fn lower_load_array_elem_ref_cell_aarch64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    index: ValueId,
    elem_size: i64,
) -> Result<()> {
    let array_reg = abi::symbol_scratch_reg(ctx.emitter);
    let idx_reg = abi::int_result_reg(ctx.emitter);
    let len_reg = abi::secondary_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.emitter.instruction(&format!("mov x0, {array_reg}"));                   // classify runtime-promoted array storage before address arithmetic
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    let indexed_label = ctx.next_label("array_elem_ref_indexed");
    let hash_label = ctx.next_label("array_elem_ref_hash");
    let null_label = ctx.next_label("array_elem_ref_null");
    let done_label = ctx.next_label("array_elem_ref_done");
    ctx.emitter.instruction("cmp x0, #3");                                      // heap kind 3 identifies a promoted hash receiver
    ctx.emitter.instruction(&format!("b.eq {hash_label}"));                     // hash entries require managed tag-11 reference promotion
    ctx.emitter.instruction(&format!("b {indexed_label}"));                     // ordinary indexed storage still exposes its inline slot

    ctx.emitter.label(&hash_label);
    super::hashes::materialize_hash_key_aarch64(ctx, index)?;
    ctx.load_value_to_reg(array, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction(&format!("cbz x4, {null_label}"));                  // a missing key has no entry that can own a reference cell
    ctx.emitter.instruction("add x0, x4, #24");                                 // pass the matching entry's value-low address
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
    ctx.emitter.instruction(&format!("b {done_label}"));                        // return the managed reference-cell pointer

    ctx.emitter.label(&indexed_label);
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.load_value_to_reg(index, idx_reg)?;
    ctx.emitter.instruction(&format!("cmp {}, #0", idx_reg));                   // check whether the indexed-array offset is negative
    ctx.emitter.instruction(&format!("b.lt {}", null_label));                   // negative offsets yield a null cell pointer
    abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0);            // load the indexed-array logical length
    ctx.emitter.instruction(&format!("cmp {}, {}", idx_reg, len_reg));          // compare the requested offset against the array length
    ctx.emitter.instruction(&format!("b.ge {}", null_label));                   // out-of-bounds offsets yield a null cell pointer
    ctx.emitter.instruction(&format!("add {}, {}, #24", array_reg, array_reg)); // skip the indexed-array header to reach element payloads
    if elem_size == 16 {
        ctx.emitter.instruction(&format!("lsl {}, {}, #4", idx_reg, idx_reg));  // scale the offset by the 16-byte element slot width
    } else {
        ctx.emitter.instruction(&format!("lsl {}, {}, #3", idx_reg, idx_reg));  // scale the offset by the 8-byte element slot width
    }
    ctx.emitter
        .instruction(&format!("add {}, {}, {}", idx_reg, array_reg, idx_reg));  // compute the element address within the array payload
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip the null fallback after computing the element address
    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, idx_reg, 0);                      // materialize a null cell pointer for invalid indices
    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Lowers `LoadArrayElemRefCell` for x86_64: returns the element address in the int result reg.
fn lower_load_array_elem_ref_cell_x86_64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    index: ValueId,
    elem_size: i64,
) -> Result<()> {
    let array_reg = abi::symbol_scratch_reg(ctx.emitter);
    let idx_reg = abi::int_result_reg(ctx.emitter);
    let len_reg = abi::secondary_scratch_reg(ctx.emitter);
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.emitter.instruction(&format!("mov rax, {array_reg}"));                  // classify runtime-promoted array storage before address arithmetic
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    let indexed_label = ctx.next_label("array_elem_ref_indexed");
    let hash_label = ctx.next_label("array_elem_ref_hash");
    let null_label = ctx.next_label("array_elem_ref_null");
    let done_label = ctx.next_label("array_elem_ref_done");
    ctx.emitter.instruction("cmp rax, 3");                                      // heap kind 3 identifies a promoted hash receiver
    ctx.emitter.instruction(&format!("je {hash_label}"));                       // hash entries require managed tag-11 reference promotion
    ctx.emitter.instruction(&format!("jmp {indexed_label}"));                   // ordinary indexed storage still exposes its inline slot

    ctx.emitter.label(&hash_label);
    super::hashes::materialize_hash_key_x86_64(ctx, index)?;
    ctx.load_value_to_reg(array, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_hash_get");
    ctx.emitter.instruction("test r8, r8");                                     // a missing key has no entry that can own a reference cell
    ctx.emitter.instruction(&format!("jz {null_label}"));                       // return null rather than dereferencing a missing entry
    ctx.emitter.instruction("lea rdi, [r8 + 24]");                              // pass the matching entry's value-low address
    abi::emit_call_label(ctx.emitter, "__rt_hash_entry_make_reference");
    ctx.emitter.instruction(&format!("jmp {done_label}"));                      // return the managed reference-cell pointer

    ctx.emitter.label(&indexed_label);
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.load_value_to_reg(index, idx_reg)?;
    ctx.emitter.instruction(&format!("cmp {}, 0", idx_reg));                    // check whether the indexed-array offset is negative
    ctx.emitter.instruction(&format!("jl {}", null_label));                     // negative offsets yield a null cell pointer
    abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0);            // load the indexed-array logical length
    ctx.emitter.instruction(&format!("cmp {}, {}", idx_reg, len_reg));          // compare the requested offset against the array length
    ctx.emitter.instruction(&format!("jge {}", null_label));                    // out-of-bounds offsets yield a null cell pointer
    ctx.emitter
        .instruction(&format!("lea {}, [{} + 24]", array_reg, array_reg));      // skip the indexed-array header to reach element payloads
    if elem_size == 16 {
        ctx.emitter.instruction(&format!("shl {}, 4", idx_reg));                // scale the offset by the 16-byte element slot width
    } else {
        ctx.emitter.instruction(&format!("shl {}, 3", idx_reg));                // scale the offset by the 8-byte element slot width
    }
    ctx.emitter.instruction(&format!("add {}, {}", idx_reg, array_reg));        // compute the element address within the array payload
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip the null fallback after computing the element address
    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, idx_reg, 0);                      // materialize a null cell pointer for invalid indices
    ctx.emitter.label(&done_label);
    store_ref_cell_pointer_result(ctx, inst)
}

/// Stores the materialized reference-cell pointer (in the integer result register) into the
/// instruction's result value as a single machine word, mirroring `LoadPropRefCell` codegen.
fn store_ref_cell_pointer_result(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if let Some(result) = inst.result {
        ctx.store_int_result_value(result)?;
    }
    Ok(())
}

/// Lowers the address of the value inside the boxed Mixed a managed reference cell owns.
pub(super) fn lower_ref_cell_mixed_payload(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let cell = *inst
        .operands
        .first()
        .ok_or_else(|| CodegenIrError::invalid_module("ref_cell_mixed_payload without a cell"))?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(cell, result_reg)?;
    abi::emit_load_from_address(ctx.emitter, result_reg, result_reg, 0);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("add x0, x0, #8"),             // step over the box's tag word
        Arch::X86_64 => ctx.emitter.instruction("add rax, 8"),                  // step over the box's tag word
    }
    store_ref_cell_pointer_result(ctx, inst)
}

/// Lowers an indexed-array element address for by-reference call arguments.
pub(super) fn lower_array_elem_addr(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("array_elem_addr missing result value"))?;
    let array_ty = ctx.value_php_type(array)?;
    require_indexed_array(array_ty.clone(), inst)?;
    require_integer_like_index(ctx.value_php_type(index)?, inst)?;
    let elem_size = array_element_size(&array_ty)?;
    let source_local = source_load_local_slot(ctx, array)?;
    if let Some(slot) = source_local {
        ctx.prepare_mutated_source_local_owner(slot, array)?;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_array_elem_addr_prepare_aarch64(ctx, array, index, elem_size)?,
        Arch::X86_64 => lower_array_elem_addr_prepare_x86_64(ctx, array, index, elem_size)?,
    }
    ctx.store_result_value(array)?;
    if let Some(slot) = source_local {
        ctx.store_mutated_container_writeback_to_local(slot, array)?;
    }
    ctx.writeback_global_array_source(array)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => emit_array_elem_addr_result_aarch64(ctx, array, index, elem_size)?,
        Arch::X86_64 => emit_array_elem_addr_result_x86_64(ctx, array, index, elem_size)?,
    }
    ctx.store_int_result_value(result)
}

/// Lowers an indexed-array element write through target-aware runtime helpers.
pub(super) fn lower_array_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let index = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    let elem_ty = indexed_array_element_type(&ctx.value_php_type(array)?, inst)?;
    let raw_value_ty = ctx.value_php_type(value)?.codegen_repr();
    let promotable_key = matches!(
        ctx.value_ir_type(index)?,
        crate::ir::IrType::I64 | crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed)
    );
    // A promotable `array<int>` local stores a nullable integer as PHP does: an integer in its
    // slot, a `null` as a null hash entry (packed storage has no null slot).
    let nullable_promotable = inst.immediate == Some(Immediate::PromotableArray)
        && elem_ty.codegen_repr() == PhpType::Int
        && raw_value_ty == PhpType::TaggedScalar
        && promotable_key;
    let value_ty = if nullable_promotable {
        PhpType::TaggedScalar
    } else {
        effective_array_set_value_type(ctx, &elem_ty, &raw_value_ty, inst)?
    };
    // A promotable write normalizes a boxed key itself (numeric strings, string hash keys).
    let promotable_write = inst.immediate == Some(Immediate::PromotableArray)
        && promotable_scalar_element(&elem_ty)
        && promotable_key;
    if !promotable_write {
        require_integer_like_index(ctx.value_php_type(index)?, inst)?;
    }
    let source_local = source_load_local_slot(ctx, array)?;
    // A local whose frame slot is BOXED lends this write an unboxed array carrying its own
    // reference, and the storeback below boxes the result anew. Dropping the old box first is
    // the protocol every other container mutation follows (`lower_slot_detach`, the hash
    // writes): without it the old box and the extra reference both outlived the write, so
    // `$a = []; $a[0] = 'x';` in a local another branch assigns `mixed` leaked two blocks each
    // time.
    if let Some(slot) = source_local {
        ctx.prepare_mutated_source_local_owner(slot, array)?;
    }
    if nullable_promotable {
        lower_promotable_scalar_array_set(ctx, array, index, value, &PhpType::Int, &value_ty)?;
    } else if matches!(elem_ty.codegen_repr(), PhpType::Mixed) {
        lower_runtime_polymorphic_array_set(ctx, array, index, value, &raw_value_ty)?;
    } else if promotable_write {
        // Stamps its own packed branch: the promoted branch returns a hash header to keep.
        lower_promotable_scalar_array_set(ctx, array, index, value, &elem_ty.codegen_repr(), &value_ty)?;
    } else {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                lower_array_set_aarch64(ctx, array, index, value, &raw_value_ty, &value_ty)?
            }
            Arch::X86_64 => {
                lower_array_set_x86_64(ctx, array, index, value, &raw_value_ty, &value_ty)?
            }
        }
        stamp_scalar_array_write_result(ctx, &value_ty);
    }
    if let Some(property) = super::objects::in_place_property_container(ctx, array)? {
        // A property lent its own separated array: only a relocated array is published back.
        return property.publish_relocated(ctx, array);
    }
    ctx.store_result_value(array)?;
    if let Some(slot) = source_local {
        ctx.store_mutated_container_writeback_to_local(slot, array)?;
    }
    ctx.writeback_global_array_source(array)?;
    Ok(())
}

/// Returns whether a typed packed element can live raw in a promoted hash entry.
///
/// The promotable write and append store the element under its own runtime tag, so typed reads
/// of the promoted hash (`emit_hash_get_success_*`) find the same raw payload the packed slot
/// held. Only one-word scalars qualify; strings, nullable scalars and refcounted values keep
/// their existing storage rules.
pub(crate) fn promotable_scalar_element(elem_ty: &PhpType) -> bool {
    matches!(elem_ty.codegen_repr(), PhpType::Int | PhpType::Float | PhpType::Bool)
}

/// Writes a one-word scalar into a typed packed local whose storage may already be a hash.
///
/// PHP turns a packed array into a hash the moment an integer key skips a slot or is negative;
/// packed storage would instead zero-fill the gap. This keeps the fast typed write for a key in
/// `[0, count]` (an unsigned compare also sends a negative key to the slow side) and otherwise
/// promotes the array once with `__rt_array_to_hash`, which copies every scalar by value under
/// its own tag, then writes through the hash writer. A receiver already promoted (heap kind 3)
/// writes through the hash writer directly. A boxed key is normalized first (numeric strings
/// become integers); a key that stays a string can only live in a hash. That probe already
/// diagnosed a float key, so every hash write after it normalizes the key again silently; only
/// a null value, which branches before the probe, diagnoses it there.
///
/// Ownership mirrors the indexed setter: the caller hands over one owner of `array`, and the
/// container left in the result register (packed, grown, or the new hash) replaces it. The
/// abandoned packed array is released after the hash copy, which only borrowed it.
fn lower_promotable_scalar_array_set(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
    value_ty: &PhpType,
) -> Result<()> {
    let hash = ctx.next_label("promotable_set_hash");
    let hash_pop = ctx.next_label("promotable_set_hash_pop");
    let promote = ctx.next_label("promotable_set_promote");
    let promote_pop = ctx.next_label("promotable_set_promote_pop");
    let string_key = ctx.next_label("promotable_set_string_key");
    let done = ctx.next_label("promotable_set_done");
    let index_is_mixed_key = matches!(
        ctx.value_ir_type(index)?,
        crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed)
    );
    let nullable = matches!(value_ty, PhpType::TaggedScalar);
    let null_value = ctx.next_label("promotable_set_null_value");
    let probed_key = if index_is_mixed_key {
        super::hashes::HashKeyNormalization::PhpAlreadyDiagnosed
    } else {
        super::hashes::HashKeyNormalization::Php
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if nullable {
                ctx.load_value_to_result(value)?;
                ctx.emitter.instruction(&format!(
                    "cmp x1, #{}",
                    crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
                ));                                                             // a null value has no packed slot to live in
                ctx.emitter.instruction(&format!("b.eq {null_value}"));         // store null as a null hash entry
            }
            if index_is_mixed_key {
                super::hashes::materialize_hash_key_aarch64(ctx, index)?;
                ctx.emitter.instruction("cmn x2, #1");                          // key_hi == -1 marks a normalized integer key
                ctx.emitter.instruction(&format!("b.ne {string_key}"));         // a string key can only live in a hash
            } else {
                ctx.load_value_to_reg(index, "x1")?;
            }
            abi::emit_push_reg(ctx.emitter, "x1");                              // keep the integer key across the storage probes
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction("ldr x9, [x0, #-8]");                       // load the uniform heap-kind header word
            ctx.emitter.instruction("and x9, x9, #0xff");                       // isolate the runtime storage kind
            ctx.emitter.instruction("cmp x9, #3");                              // kind 3 = already promoted to a hash
            ctx.emitter.instruction(&format!("b.eq {hash_pop}"));               // a promoted array writes through the hash writer
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the packed logical length
            ctx.emitter.instruction("ldr x1, [sp]");                            // reload the integer key
            ctx.emitter.instruction("cmp x1, x9");                              // unsigned: a negative key also compares above the length
            ctx.emitter.instruction(&format!("b.hi {promote_pop}"));            // a key past the append slot would leave a gap
            if nullable {
                ctx.load_value_to_result(value)?;
                ctx.emitter.instruction("mov x2, x0");                          // the non-null integer payload fills the packed slot
                abi::emit_pop_reg(ctx.emitter, "x1");                           // the key stays in range: write the packed slot
                ctx.load_value_to_reg(array, "x0")?;
            } else {
                abi::emit_pop_reg(ctx.emitter, "x1");                           // the key stays in range: write the packed slot
                ctx.load_value_to_reg(array, "x0")?;
                ctx.load_value_to_reg(value, "x2")?;
            }
            abi::emit_call_label(ctx.emitter, "__rt_array_set_int");
            stamp_scalar_array_write_result(ctx, value_ty);
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the packed container in x0

            ctx.emitter.label(&promote_pop);
            abi::emit_pop_reg(ctx.emitter, "x1");                               // drop the saved key; the hash writer rematerializes it
            ctx.emitter.instruction(&format!("b {promote}"));                   // promote the packed array before the hash write
            ctx.emitter.label(&hash_pop);
            abi::emit_pop_reg(ctx.emitter, "x1");                               // drop the saved key; the hash writer rematerializes it
            ctx.emitter.instruction(&format!("b {hash}"));                      // write through the already-promoted hash

            ctx.emitter.label(&string_key);
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction("ldr x9, [x0, #-8]");                       // load the uniform heap-kind header word
            ctx.emitter.instruction("and x9, x9, #0xff");                       // isolate the runtime storage kind
            ctx.emitter.instruction("cmp x9, #3");                              // kind 3 = already promoted to a hash
            ctx.emitter.instruction(&format!("b.eq {hash}"));                   // a promoted array writes through the hash writer

            ctx.emitter.label(&promote);
            ctx.load_value_to_reg(array, "x0")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
            abi::emit_push_reg(ctx.emitter, "x0");                              // keep the new hash while the packed owner is released
            ctx.load_value_to_reg(array, "x0")?;
            abi::emit_call_label(ctx.emitter, "__rt_decref_array");
            abi::emit_pop_reg(ctx.emitter, "x0");                               // the hash replaces the packed array as this write's receiver
            ctx.store_result_value(array)?;

            ctx.emitter.label(&hash);
            if nullable {
                emit_promotable_nullable_hash_set_aarch64(ctx, array, index, value, false, probed_key)?;
                ctx.emitter.instruction(&format!("b {done}"));                  // join after the integer hash entry

                ctx.emitter.label(&null_value);
                emit_promote_unless_hash_aarch64(ctx, array)?;
                emit_promotable_nullable_hash_set_aarch64(
                    ctx, array, index, value, true, super::hashes::HashKeyNormalization::Php,
                )?;
            } else {
                super::hashes::lower_hash_set_aarch64_with(
                    ctx, array, index, value, value_ty, elem_ty, probed_key,
                )?;
            }
        }
        Arch::X86_64 => {
            if nullable {
                ctx.load_value_to_result(value)?;
                ctx.emitter.instruction(&format!(
                    "cmp rdx, {}",
                    crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
                ));                                                             // a null value has no packed slot to live in
                ctx.emitter.instruction(&format!("je {null_value}"));           // store null as a null hash entry
            }
            if index_is_mixed_key {
                super::hashes::materialize_hash_key_x86_64(ctx, index)?;
                ctx.emitter.instruction("cmp rdx, -1");                         // key_hi == -1 marks a normalized integer key
                ctx.emitter.instruction(&format!("jne {string_key}"));          // a string key can only live in a hash
            } else {
                ctx.load_value_to_reg(index, "rsi")?;
            }
            abi::emit_push_reg(ctx.emitter, "rsi");                             // keep the integer key across the storage probes
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov r10, QWORD PTR [rdi - 8]");            // load the uniform heap-kind header word
            ctx.emitter.instruction("and r10, 0xff");                           // isolate the runtime storage kind
            ctx.emitter.instruction("cmp r10, 3");                              // kind 3 = already promoted to a hash
            ctx.emitter.instruction(&format!("je {hash_pop}"));                 // a promoted array writes through the hash writer
            ctx.emitter.instruction("mov r10, QWORD PTR [rdi]");                // load the packed logical length
            ctx.emitter.instruction("mov rsi, QWORD PTR [rsp]");                // reload the integer key
            ctx.emitter.instruction("cmp rsi, r10");                            // unsigned: a negative key also compares above the length
            ctx.emitter.instruction(&format!("ja {promote_pop}"));              // a key past the append slot would leave a gap
            if nullable {
                ctx.load_value_to_result(value)?;
                ctx.emitter.instruction("mov rdx, rax");                        // the non-null integer payload fills the packed slot
                abi::emit_pop_reg(ctx.emitter, "rsi");                          // the key stays in range: write the packed slot
                ctx.load_value_to_reg(array, "rdi")?;
            } else {
                abi::emit_pop_reg(ctx.emitter, "rsi");                          // the key stays in range: write the packed slot
                ctx.load_value_to_reg(array, "rdi")?;
                ctx.load_value_to_reg(value, "rdx")?;
            }
            abi::emit_call_label(ctx.emitter, "__rt_array_set_int");
            stamp_scalar_array_write_result(ctx, value_ty);
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the packed container in rax

            ctx.emitter.label(&promote_pop);
            abi::emit_pop_reg(ctx.emitter, "rsi");                              // drop the saved key; the hash writer rematerializes it
            ctx.emitter.instruction(&format!("jmp {promote}"));                 // promote the packed array before the hash write
            ctx.emitter.label(&hash_pop);
            abi::emit_pop_reg(ctx.emitter, "rsi");                              // drop the saved key; the hash writer rematerializes it
            ctx.emitter.instruction(&format!("jmp {hash}"));                    // write through the already-promoted hash

            ctx.emitter.label(&string_key);
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.emitter.instruction("mov r10, QWORD PTR [rdi - 8]");            // load the uniform heap-kind header word
            ctx.emitter.instruction("and r10, 0xff");                           // isolate the runtime storage kind
            ctx.emitter.instruction("cmp r10, 3");                              // kind 3 = already promoted to a hash
            ctx.emitter.instruction(&format!("je {hash}"));                     // a promoted array writes through the hash writer

            ctx.emitter.label(&promote);
            ctx.load_value_to_reg(array, "rdi")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
            abi::emit_push_reg(ctx.emitter, "rax");                             // keep the new hash while the packed owner is released
            ctx.load_value_to_reg(array, "rax")?;
            abi::emit_call_label(ctx.emitter, "__rt_decref_array");
            abi::emit_pop_reg(ctx.emitter, "rax");                              // the hash replaces the packed array as this write's receiver
            ctx.store_result_value(array)?;

            ctx.emitter.label(&hash);
            if nullable {
                emit_promotable_nullable_hash_set_x86_64(ctx, array, index, value, false, probed_key)?;
                ctx.emitter.instruction(&format!("jmp {done}"));                // join after the integer hash entry

                ctx.emitter.label(&null_value);
                emit_promote_unless_hash_x86_64(ctx, array)?;
                emit_promotable_nullable_hash_set_x86_64(
                    ctx, array, index, value, true, super::hashes::HashKeyNormalization::Php,
                )?;
            } else {
                super::hashes::lower_hash_set_x86_64_with(
                    ctx, array, index, value, value_ty, elem_ty, probed_key,
                )?;
            }
        }
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Promotes a packed receiver to a hash (publishing it as `array`), or keeps an existing hash.
fn emit_promote_unless_hash_aarch64(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    let keep = ctx.next_label("promotable_null_keep_hash");
    ctx.load_value_to_reg(array, "x0")?;
    ctx.emitter.instruction("ldr x9, [x0, #-8]");                               // load the uniform heap-kind header word
    ctx.emitter.instruction("and x9, x9, #0xff");                               // isolate the runtime storage kind
    ctx.emitter.instruction("cmp x9, #3");                                      // kind 3 = already promoted to a hash
    ctx.emitter.instruction(&format!("b.eq {keep}"));                           // an existing hash takes the null entry directly
    abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
    abi::emit_push_reg(ctx.emitter, "x0");                                      // keep the new hash while the packed owner is released
    ctx.load_value_to_reg(array, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, "x0");                                       // the hash replaces the packed array as this write's receiver
    ctx.store_result_value(array)?;
    ctx.emitter.label(&keep);
    Ok(())
}

/// Promotes a packed receiver to a hash (publishing it as `array`), or keeps an existing hash.
fn emit_promote_unless_hash_x86_64(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    let keep = ctx.next_label("promotable_null_keep_hash");
    ctx.load_value_to_reg(array, "rdi")?;
    ctx.emitter.instruction("mov r10, QWORD PTR [rdi - 8]");                    // load the uniform heap-kind header word
    ctx.emitter.instruction("and r10, 0xff");                                   // isolate the runtime storage kind
    ctx.emitter.instruction("cmp r10, 3");                                      // kind 3 = already promoted to a hash
    ctx.emitter.instruction(&format!("je {keep}"));                             // an existing hash takes the null entry directly
    abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
    abi::emit_push_reg(ctx.emitter, "rax");                                     // keep the new hash while the packed owner is released
    ctx.load_value_to_reg(array, "rax")?;
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, "rax");                                      // the hash replaces the packed array as this write's receiver
    ctx.store_result_value(array)?;
    ctx.emitter.label(&keep);
    Ok(())
}

/// Writes a nullable integer into a promoted hash: an integer entry, or PHP's null entry.
///
/// `null_entry` selects the null payload (tag 8); otherwise the tagged scalar's integer payload is
/// stored under the integer tag, which is what the typed reads of the promoted hash expect.
/// `normalization` is `PhpAlreadyDiagnosed` when the caller's key probe already diagnosed a float.
fn emit_promotable_nullable_hash_set_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    null_entry: bool,
    normalization: super::hashes::HashKeyNormalization,
) -> Result<()> {
    super::hashes::materialize_hash_key_aarch64_with(ctx, index, normalization)?;
    abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
    if null_entry {
        ctx.emitter.instruction("mov x3, xzr");                                 // a null entry carries no payload
        abi::emit_load_int_immediate(ctx.emitter, "x5", runtime_value_tag(&PhpType::Void) as i64);
    } else {
        ctx.load_value_to_result(value)?;
        ctx.emitter.instruction("mov x3, x0");                                  // the integer payload of the tagged scalar
        abi::emit_load_int_immediate(ctx.emitter, "x5", runtime_value_tag(&PhpType::Int) as i64);
    }
    abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
    ctx.load_value_to_reg(array, "x0")?;
    ctx.emitter.instruction("mov x4, xzr");                                     // scalar entries leave the high payload word empty
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    Ok(())
}

/// Writes a nullable integer into a promoted hash: an integer entry, or PHP's null entry.
///
/// `null_entry` selects the null payload (tag 8); otherwise the tagged scalar's integer payload is
/// stored under the integer tag, which is what the typed reads of the promoted hash expect.
/// `normalization` is `PhpAlreadyDiagnosed` when the caller's key probe already diagnosed a float.
fn emit_promotable_nullable_hash_set_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    null_entry: bool,
    normalization: super::hashes::HashKeyNormalization,
) -> Result<()> {
    super::hashes::materialize_hash_key_x86_64_with(ctx, index, normalization)?;
    abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
    if null_entry {
        ctx.emitter.instruction("xor ecx, ecx");                                // a null entry carries no payload
        abi::emit_load_int_immediate(ctx.emitter, "r9", runtime_value_tag(&PhpType::Void) as i64);
    } else {
        ctx.load_value_to_result(value)?;
        ctx.emitter.instruction("mov rcx, rax");                                // the integer payload of the tagged scalar
        abi::emit_load_int_immediate(ctx.emitter, "r9", runtime_value_tag(&PhpType::Int) as i64);
    }
    abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
    ctx.load_value_to_reg(array, "rdi")?;
    ctx.emitter.instruction("xor r8, r8");                                      // scalar entries leave the high payload word empty
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    Ok(())
}

/// Writes an integer key into `Array(Mixed)` after dispatching on its runtime storage kind.
///
/// A runtime-shaped key write can promote the value before static flow typing observes a string
/// key. The indexed setter and hash setter have different headers and ownership protocols, so the
/// runtime kind must select the helper before either reads storage.
fn lower_runtime_polymorphic_array_set(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    let hash = ctx.next_label("array_set_mixed_hash");
    let done = ctx.next_label("array_set_mixed_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #3");                              // detect runtime-promoted associative storage
            ctx.emitter.instruction(&format!("b.eq {hash}"));                   // hash entries need tag-11-aware write-through
            lower_mixed_array_set_aarch64(ctx, array, index, value, value_ty)?;
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the replacement container in x0

            ctx.emitter.label(&hash);
            super::hashes::lower_hash_set_aarch64(
                ctx,
                array,
                index,
                value,
                value_ty,
                &PhpType::Mixed,
            )?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rax")?;
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp rax, 3");                              // detect runtime-promoted associative storage
            ctx.emitter.instruction(&format!("je {hash}"));                     // hash entries need tag-11-aware write-through
            lower_mixed_array_set_x86_64(ctx, array, index, value, value_ty)?;
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the replacement container in rax

            ctx.emitter.label(&hash);
            super::hashes::lower_hash_set_x86_64(
                ctx,
                array,
                index,
                value,
                value_ty,
                &PhpType::Mixed,
            )?;
        }
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Lowers a boxed-Mixed-key write into a statically `Array(Mixed)` indexed local.
///
/// The key tag is only known at runtime (PHP `foreach` keys are always `Mixed`
/// in EIR), so the write goes through `__rt_array_set_mixed_key`, which keeps
/// integer keys on indexed storage and promotes string keys to a hash. The value
/// is consumed as a boxed `Mixed` cell exactly like `__rt_array_set_mixed`; the
/// key is read (not consumed) by the helper.
pub(super) fn lower_array_set_mixed_key(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    require_indexed_array(ctx.value_php_type(array)?.codegen_repr(), inst)?;
    if let Some(slot) = source_load_local_slot(ctx, array)? {
        // Late Mixed storage leaves the load owning a child lease. Retire its previous box
        // before the consuming mutation so publication cannot abandon that outer owner.
        ctx.prepare_mutated_source_local_owner(slot, array)?;
    }
    let key_ty = ctx.value_php_type(key)?.codegen_repr();
    if !matches!(key_ty, PhpType::Mixed | PhpType::Union(_)) {
        return Err(CodegenIrError::unsupported(format!(
            "array_set_mixed_key key PHP type {:?}",
            key_ty
        )));
    }
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    let helper = match (mixed_key_storeback_retires_source(ctx, array)?,
        matches!(inst.immediate, Some(Immediate::Bool(true)))) {
        (true, true) => "__rt_array_set_mixed_key_owned_refusal_already_diagnosed",
        (true, false) => "__rt_array_set_mixed_key_owned_refusal",
        (false, true) => "__rt_array_set_mixed_key_already_diagnosed",
        (false, false) => "__rt_array_set_mixed_key",
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            lower_array_set_mixed_key_aarch64(ctx, array, key, value, &value_ty, helper)?
        }
        Arch::X86_64 => lower_array_set_mixed_key_x86_64(ctx, array, key, value, &value_ty, helper)?,
    }
    // The storeback to the destination local is driven by the EIR-level
    // `store_local` of this op's result value (emitted by `store_mutated_local`
    // in `ir_lower`), so here we only materialize the call result into its SSA
    // slot. Performing the storeback via `store_result_value`/`store_value_to_local`
    // instead would leave the result SSA value unmaterialized, and the later
    // EIR `store_local <result>` would read an uninitialized slot back into the
    // destination local (clobbering it with garbage on every write).
    store_if_result(ctx, inst)
}

/// Reads a mixed-key (string or int) element from an indexed array local via the
/// `__rt_array_get_mixed_key` runtime helper. Returns a boxed `Mixed` cell;
/// missing keys yield `Mixed(null)`.
pub(super) fn lower_array_get_mixed_key(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    warn_on_missing: bool,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    require_indexed_array(ctx.value_php_type(array)?.codegen_repr(), inst)?;
    let key_ty = ctx.value_php_type(key)?.codegen_repr();
    // Every shape `materialize_hash_key_*` turns into the runtime's (pointer, tagged length)
    // key pair. A `?int` key (TaggedScalar) is Laravel Prompts' `isset($keys[$this->highlighted])`.
    if !matches!(
        key_ty,
        PhpType::Mixed
            | PhpType::Union(_)
            | PhpType::Str
            | PhpType::Void
            | PhpType::Never
            | PhpType::TaggedScalar
            | PhpType::Int
            | PhpType::Bool
            | PhpType::Float
    ) {
        return Err(CodegenIrError::unsupported(format!(
            "array_get_mixed_key key PHP type {:?}",
            key_ty
        )));
    }
    lower_array_get_runtime_mixed(ctx, inst, array, key, warn_on_missing, false)
}

/// Reads the stored boxed element selected by a runtime key for an imminent nested write.
///
/// The runtime helper dispatches on the container's actual packed/hash kind and enables its
/// fetch-for-write flag, so a promoted generic `array` property still returns the retained cell
/// that the leaf write must mutate.
pub(super) fn lower_array_get_mixed_key_for_write(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    require_indexed_array(ctx.value_php_type(array)?.codegen_repr(), inst)?;
    lower_array_get_runtime_mixed(ctx, inst, array, key, false, true)
}

/// Reads an indexed-or-promoted array through its runtime storage metadata and returns a fresh
/// boxed Mixed cell, preserving typed slots when control-flow has widened only the static type.
pub(super) fn lower_array_get_runtime_mixed(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    key: ValueId,
    warn_on_missing: bool,
    for_write: bool,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            super::hashes::materialize_hash_key_aarch64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            ctx.load_value_to_reg(array, "x0")?;
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            let flags = i64::from(warn_on_missing) | (i64::from(for_write) << 1);
            abi::emit_load_int_immediate(ctx.emitter, "x3", flags);
        }
        Arch::X86_64 => {
            super::hashes::materialize_hash_key_x86_64(ctx, key)?;
            abi::emit_push_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.load_value_to_reg(array, "rdi")?;
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            let flags = i64::from(warn_on_missing) | (i64::from(for_write) << 1);
            abi::emit_load_int_immediate(ctx.emitter, "rcx", flags);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_get_mixed_key");
    store_if_result(ctx, inst)
}

/// Boxes or retains a value, then stores it into a `Mixed`-keyed indexed array on AArch64.
fn lower_array_set_mixed_key_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    helper: &str,
) -> Result<()> {
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_)) {
        ctx.load_value_to_result(value)?;
        abi::emit_incref_if_refcounted(ctx.emitter, value_ty);
    } else {
        box_value_for_mixed_container(ctx, value, value_ty)?;
    }
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.load_value_to_reg(array, "x0")?;
    // A raw StoreLocal transfers its existing slot owner into the helper. Stores through a ref
    // cell, static, or global retire their previous owner after publication, so those paths need a
    // separate helper owner. Acquiring for the raw-local path would leak an abandoned array.
    if mixed_key_storeback_retires_source(ctx, array)? {
        abi::emit_incref_if_refcounted(ctx.emitter, &ctx.value_php_type(array)?);
    }
    ctx.load_value_to_reg(key, "x1")?;
    abi::emit_pop_reg(ctx.emitter, "x2");
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Boxes or retains a value, then stores it into a `Mixed`-keyed indexed array on x86_64.
fn lower_array_set_mixed_key_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    key: ValueId,
    value: ValueId,
    value_ty: &PhpType,
    helper: &str,
) -> Result<()> {
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_)) {
        ctx.load_value_to_result(value)?;
        abi::emit_incref_if_refcounted(ctx.emitter, value_ty);
    } else {
        box_value_for_mixed_container(ctx, value, value_ty)?;
    }
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.load_value_to_reg(array, "rax")?;
    // See the AArch64 twin: only a storeback that retires its previous owner needs a distinct
    // owner for the helper. The retain helper consumes and returns the integer result register.
    if mixed_key_storeback_retires_source(ctx, array)? {
        abi::emit_incref_if_refcounted(ctx.emitter, &ctx.value_php_type(array)?);
    }
    ctx.emitter.instruction("mov rdi, rax");                                    // publish the transferred or retained helper owner
    ctx.load_value_to_reg(key, "rsi")?;
    abi::emit_pop_reg(ctx.emitter, "rdx");
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Returns whether the destination storeback retires the owner currently in storage.
fn mixed_key_storeback_retires_source(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<bool> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::invalid_module(
            "array_set_mixed_key destination must be loaded from writable storage",
        ));
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
    };
    match inst_ref.op {
        Op::LoadLocal => Ok(false),
        Op::LoadRefCell | Op::LoadStaticLocal | Op::LoadGlobal => Ok(true),
        other => Err(CodegenIrError::invalid_module(format!(
            "array_set_mixed_key destination was produced by {} instead of a writable load",
            other.name()
        ))),
    }
}

/// Lowers an indexed-array append through the runtime helper for the value type.
pub(super) fn lower_array_push(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let value = expect_operand(inst, 1)?;
    lower_array_push_value(ctx, inst, array, value)
}

/// Appends ONE already-selected value to an indexed array.
///
/// Split out of `lower_array_push` so a variadic `array_push($a, v1, v2, …)` can run it once per
/// value: the append may relocate the array through `__rt_array_grow`, and every step of the
/// write-back — result value, source local, global source — has to happen between appends rather
/// than once at the end.
pub(super) fn lower_array_push_value(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    value: ValueId,
) -> Result<()> {
    let array_ty = ctx.value_php_type(array)?;
    let source_local = source_load_local_slot(ctx, array)?;
    // A HASH receiver is ordinary php: `array_push()` appends under the next free integer key
    // whatever storage the array has. `lower_runtime_promotable_array_push` already dispatches on
    // the runtime heap kind, so a statically associative receiver reaches the same hash append the
    // promoted-at-runtime case does. `twig/twig`'s `ArrayExpression::addElement` is the shape:
    // `array_push($this->nodes, $key, $value)` on a `Node`'s string-keyed child map.
    if matches!(
        array_ty.codegen_repr(),
        PhpType::AssocArray { ref value, .. } if value.codegen_repr() == PhpType::Mixed
    ) {
        lower_runtime_promotable_array_push(ctx, array, value)?;
    } else {
        require_indexed_array(array_ty.clone(), inst)?;
        let elem_ty = indexed_array_element_type(&array_ty, inst)?;
        let stored_type = if matches!(elem_ty.codegen_repr(), PhpType::Void | PhpType::Never) {
            ctx.value_php_type(value)?.codegen_repr()
        } else {
            elem_ty.codegen_repr()
        };
        if let Some(slot) = source_local {
            ctx.prepare_mutated_source_local_owner(slot, array)?;
        }
        // A promotable local keeps its typed scalars raw in a promoted hash, as its typed reads
        // expect.
        let raw_scalar_hash = inst.op == Op::ArrayPush
            && inst.immediate == Some(Immediate::PromotableArray)
            && promotable_scalar_element(&elem_ty);
        lower_runtime_polymorphic_array_push(ctx, array, value, &elem_ty, &stored_type, raw_scalar_hash)?;
        if let Some(property) = super::objects::in_place_property_container(ctx, array)? {
            // A property lent its own separated array: only a relocated array is published back.
            return property.publish_relocated(ctx, array);
        }
    }
    ctx.store_result_value(array)?;
    if let Some(slot) = source_local {
        ctx.store_mutated_container_writeback_to_local(slot, array)?;
    }
    ctx.writeback_global_array_source(array)
}

/// Appends to an `array<mixed>` whose raw storage may have promoted to a hash at runtime.
fn lower_runtime_promotable_array_push(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
) -> Result<()> {
    let hash_case = ctx.next_label("array_push_dynamic_hash");
    let done = ctx.next_label("array_push_dynamic_done");
    ctx.load_value_to_result(array)?;
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #3");                              // heap kind 3 identifies associative storage
            ctx.emitter.instruction(&format!("b.eq {}", hash_case));            // promoted arrays append through the hash helper
            lower_array_push_aarch64(ctx, array, value, &PhpType::Mixed)?;
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 3");                              // heap kind 3 identifies associative storage
            ctx.emitter.instruction(&format!("je {}", hash_case));              // promoted arrays append through the hash helper
            lower_array_push_x86_64(ctx, array, value, &PhpType::Mixed)?;
        }
    }
    abi::emit_jump(ctx.emitter, &done);

    ctx.emitter.label(&hash_case);
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    match ctx.emitter.target.arch {
        Arch::AArch64 => super::hashes::lower_hash_append_aarch64(
            ctx,
            array,
            value,
            &value_ty,
            &PhpType::Mixed,
            // The runtime-promoted hash shares the array's storage owner; nothing to re-prepare.
            &super::receiver_place::ReceiverPlace::Opaque,
            false,
        )?,
        Arch::X86_64 => super::hashes::lower_hash_append_x86_64(
            ctx,
            array,
            value,
            &value_ty,
            &PhpType::Mixed,
            // The runtime-promoted hash shares the array's storage owner; nothing to re-prepare.
            &super::receiver_place::ReceiverPlace::Opaque,
            false,
        )?,
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Appends to an indexed array whose payload may have been promoted to associative hash storage.
///
/// A runtime-shaped key write or a by-reference `foreach` can preserve the static array type while
/// changing the runtime heap kind. Dispatching every append here prevents a typed append after
/// promotion from
/// passing a hash header to an indexed-array helper. Each branch materializes its own owned Mixed
/// payload because indexed append retains then releases the temporary, while hash append consumes
/// the owned payload directly. Scalar storage stamps apply only to the indexed branch because a
/// promoted hash has its own header layout and always stores boxed Mixed values.
fn lower_runtime_polymorphic_array_push(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
    stored_type: &PhpType,
    raw_scalar_hash: bool,
) -> Result<()> {
    // An array literal under construction is packed storage nobody else has seen yet: nothing
    // between its `array_new` and this append can have promoted it to a hash, so the heap-kind
    // dispatch below is dead code. Skipping it halves the code of every literal list; Symfony's
    // `MimeTypes` maps and DI container literals were 2.3M instructions of dispatch alone.
    if ctx.current_inst_is_fresh_literal_push() {
        match ctx.emitter.target.arch {
            Arch::AArch64 => lower_array_push_aarch64(ctx, array, value, elem_ty)?,
            Arch::X86_64 => lower_array_push_x86_64(ctx, array, value, elem_ty)?,
        }
        stamp_scalar_array_write_result(ctx, stored_type);
        return Ok(());
    }
    let hash = ctx.next_label("array_push_hash");
    let indexed = ctx.next_label("array_push_indexed");
    let done = ctx.next_label("array_push_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(array, "x0")?;
            ctx.emitter.instruction(&format!("cbz x0, {indexed}"));             // null receivers take the allocating indexed path
            ctx.emitter.instruction("ldr x9, [x0, #-8]");                       // load the packed storage-kind metadata
            ctx.emitter.instruction("and x9, x9, #0xff");                       // isolate the low storage-kind byte
            ctx.emitter.instruction("cmp x9, #3");                              // kind 3 = storage promoted to a hash
            ctx.emitter.instruction(&format!("b.eq {hash}"));                   // hash append has a distinct header and growth helper
            ctx.emitter.label(&indexed);
            ctx.store_result_value(array)?;
            lower_array_push_aarch64(ctx, array, value, elem_ty)?;
            stamp_scalar_array_write_result(ctx, stored_type);
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the updated container pointer in x0

            ctx.emitter.label(&hash);
            if raw_scalar_hash {
                abi::emit_push_reg(ctx.emitter, "x0");                          // preserve the receiver while the raw value is loaded
                ctx.load_value_to_reg(value, "x1")?;
                abi::emit_pop_reg(ctx.emitter, "x0");                           // recover the receiver for the hash append
                ctx.emitter.instruction("mov x2, xzr");                         // one-word scalars use only the low payload word
                abi::emit_load_int_immediate(
                    ctx.emitter,
                    "x3",
                    runtime_value_tag(&elem_ty.codegen_repr()) as i64,
                );
            } else {
                abi::emit_push_reg(ctx.emitter, "x0");                          // preserve the receiver across value boxing
                prepare_boxed_mixed_value_for_container(ctx, value)?;
                ctx.emitter.instruction("mov x1, x0");                          // pass the owned Mixed cell as the hash entry value
                abi::emit_pop_reg(ctx.emitter, "x0");                           // recover the receiver without reloading a call-clobbered SSA register
                ctx.emitter.instruction("mov x2, xzr");                         // boxed Mixed values use only the low payload word
                abi::emit_load_int_immediate(
                    ctx.emitter,
                    "x3",
                    runtime_value_tag(&PhpType::Mixed) as i64,
                );
            }
            abi::emit_call_label(ctx.emitter, "__rt_hash_append");
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(array, "rax")?;
            ctx.emitter.instruction("test rax, rax");                           // null receivers take the allocating indexed path
            ctx.emitter.instruction(&format!("jz {indexed}"));                  // route null storage to the indexed helper
            ctx.emitter.instruction("mov r10, QWORD PTR [rax - 8]");            // load the packed storage-kind metadata
            ctx.emitter.instruction("and r10d, 0xff");                          // isolate the low storage-kind byte
            ctx.emitter.instruction("cmp r10d, 3");                             // kind 3 = storage promoted to a hash
            ctx.emitter.instruction(&format!("je {hash}"));                     // hash append has a distinct header and growth helper
            ctx.emitter.label(&indexed);
            ctx.store_result_value(array)?;
            lower_array_push_x86_64(ctx, array, value, elem_ty)?;
            stamp_scalar_array_write_result(ctx, stored_type);
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the updated container pointer in rax

            ctx.emitter.label(&hash);
            if raw_scalar_hash {
                abi::emit_push_reg(ctx.emitter, "rax");                         // preserve the receiver while the raw value is loaded
                ctx.load_value_to_reg(value, "rsi")?;
                abi::emit_pop_reg(ctx.emitter, "rdi");                          // pass the receiver as the hash append target
                ctx.emitter.instruction("xor edx, edx");                        // one-word scalars use only the low payload word
                abi::emit_load_int_immediate(
                    ctx.emitter,
                    "rcx",
                    runtime_value_tag(&elem_ty.codegen_repr()) as i64,
                );
            } else {
                abi::emit_push_reg(ctx.emitter, "rax");                         // preserve the receiver across value boxing
                prepare_boxed_mixed_value_for_container(ctx, value)?;
                ctx.emitter.instruction("mov rsi, rax");                        // pass the owned Mixed cell as the hash entry value
                abi::emit_pop_reg(ctx.emitter, "rdi");                          // recover the receiver without reloading a call-clobbered SSA register
                ctx.emitter.instruction("xor edx, edx");                        // boxed Mixed values use only the low payload word
                abi::emit_load_int_immediate(
                    ctx.emitter,
                    "rcx",
                    runtime_value_tag(&PhpType::Mixed) as i64,
                );
            }
            abi::emit_call_label(ctx.emitter, "__rt_hash_append");
        }
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Restores semantic tags after shared word-write helpers specialize an empty array's storage.
/// A pointer write restamps `POINTER_ARRAY_VALUE_TYPE`, which `__rt_array_set_int` clears on the
/// first write into an empty array.
fn stamp_scalar_array_write_result(ctx: &mut FunctionContext<'_>, stored_type: &PhpType) {
    if matches!(
        stored_type,
        PhpType::Float | PhpType::Bool | PhpType::Callable | PhpType::Pointer(_)
    ) {
        // The helper has already performed COW and possible growth. Stamp its returned
        // owner, not the original pointer, so aliases retain their original metadata.
        let result = abi::int_result_reg(ctx.emitter);
        crate::codegen::emit_array_value_type_stamp(ctx.emitter, result, stored_type);
    }
}

/// Lowers appends through a boxed Mixed array cell.
pub(super) fn lower_mixed_array_append(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let receiver = expect_operand(inst, 0)?;
    let value = expect_operand(inst, 1)?;
    lower_mixed_array_append_value(ctx, receiver, value)
}

/// Appends ONE already-selected value through a boxed Mixed array cell.
///
/// The counterpart to `lower_array_push_value`: a variadic push over a `Mixed` receiver runs it
/// once per value. `__rt_mixed_array_append` republishes the container inside the Mixed cell
/// itself, so unlike the typed path there is no pointer for this side to write back.
pub(super) fn lower_mixed_array_append_value(
    ctx: &mut FunctionContext<'_>,
    receiver: ValueId,
    value: ValueId,
) -> Result<()> {
    match ctx.value_php_type(receiver)?.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {}
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "mixed_array_append receiver PHP type {:?}",
                other
            )))
        }
    }
    prepare_boxed_mixed_value_for_container(ctx, value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg(ctx.emitter, "x0");
            ctx.load_value_to_reg(receiver, "x0")?;
            abi::emit_pop_reg(ctx.emitter, "x1");
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "rax");
            ctx.load_value_to_reg(receiver, "rdi")?;
            abi::emit_pop_reg(ctx.emitter, "rsi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_array_append");
    Ok(())
}

/// Lowers PHP indexed-array union through the shared runtime helper.
pub(super) fn lower_array_union(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let left = expect_operand(inst, 0)?;
    let right = expect_operand(inst, 1)?;
    let left_ty = ctx.value_php_type(left)?;
    let right_ty = ctx.value_php_type(right)?;
    require_indexed_array(left_ty.clone(), inst)?;
    require_indexed_array(right_ty.clone(), inst)?;
    require_indexed_array(inst.result_php_type.codegen_repr(), inst)?;
    lower_runtime_polymorphic_array_union(ctx, left, right)?;
    store_if_result(ctx, inst)
}

/// Unions two statically indexed arrays after selecting their runtime storage pair.
///
/// Runtime-shaped key writes may promote either operand to hash storage before a containing flow
/// fact changes. Every pair therefore uses the matching union helper, preserving PHP keys without
/// interpreting a hash header as packed.
fn lower_runtime_polymorphic_array_union(
    ctx: &mut FunctionContext<'_>,
    left: ValueId,
    right: ValueId,
) -> Result<()> {
    let left_hash = ctx.next_label("array_union_left_hash");
    let array_hash = ctx.next_label("array_union_array_hash");
    let hash_array = ctx.next_label("array_union_hash_array");
    let hash_hash = ctx.next_label("array_union_hash_hash");
    let done = ctx.next_label("array_union_runtime_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #32");                         // reserve operand pointers and runtime-kind flags
            ctx.load_value_to_reg(left, "x0")?;
            ctx.emitter.instruction("str x0, [sp]");                            // preserve the left container across kind classification
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("str x0, [sp, #16]");                       // save the left runtime storage kind
            ctx.load_value_to_reg(right, "x0")?;
            ctx.emitter.instruction("str x0, [sp, #8]");                        // preserve the right container across kind classification
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("ldr x9, [sp, #16]");                       // reload the left runtime storage kind
            ctx.emitter.instruction("cmp x9, #3");                              // kind 3 identifies a hash-backed left operand
            ctx.emitter.instruction(&format!("b.eq {left_hash}"));              // choose a hash-left helper when required
            ctx.emitter.instruction("cmp x0, #3");                              // classify the right operand for an indexed left
            ctx.emitter.instruction(&format!("b.eq {array_hash}"));             // indexed plus hash uses the cross-layout helper
            load_array_union_operands_aarch64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_array_union");
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the fresh union result in x0

            ctx.emitter.label(&left_hash);
            ctx.emitter.instruction("cmp x0, #3");                              // classify the right operand for a hash left
            ctx.emitter.instruction(&format!("b.eq {hash_hash}"));              // two hashes use the associative union helper
            ctx.emitter.instruction(&format!("b {hash_array}"));                // hash plus indexed uses the reverse cross-layout helper
            ctx.emitter.label(&array_hash);
            load_array_union_operands_aarch64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_array_hash_union");
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the fresh hash result in x0
            ctx.emitter.label(&hash_array);
            load_array_union_operands_aarch64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_hash_array_union");
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the fresh hash result in x0
            ctx.emitter.label(&hash_hash);
            load_array_union_operands_aarch64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_hash_union");
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add sp, sp, #32");                         // release runtime-kind dispatch temporaries
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("sub rsp, 32");                             // reserve operand pointers and runtime-kind flags
            ctx.load_value_to_reg(left, "rax")?;
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // preserve the left container across kind classification
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");           // save the left runtime storage kind
            ctx.load_value_to_reg(right, "rax")?;
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rax");            // preserve the right container across kind classification
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp QWORD PTR [rsp + 16], 3");             // kind 3 identifies a hash-backed left operand
            ctx.emitter.instruction(&format!("je {left_hash}"));                // choose a hash-left helper when required
            ctx.emitter.instruction("cmp rax, 3");                              // classify the right operand for an indexed left
            ctx.emitter.instruction(&format!("je {array_hash}"));               // indexed plus hash uses the cross-layout helper
            load_array_union_operands_x86_64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_array_union");
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the fresh union result in rax

            ctx.emitter.label(&left_hash);
            ctx.emitter.instruction("cmp rax, 3");                              // classify the right operand for a hash left
            ctx.emitter.instruction(&format!("je {hash_hash}"));                // two hashes use the associative union helper
            ctx.emitter.instruction(&format!("jmp {hash_array}"));              // hash plus indexed uses the reverse cross-layout helper
            ctx.emitter.label(&array_hash);
            load_array_union_operands_x86_64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_array_hash_union");
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the fresh hash result in rax
            ctx.emitter.label(&hash_array);
            load_array_union_operands_x86_64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_hash_array_union");
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the fresh hash result in rax
            ctx.emitter.label(&hash_hash);
            load_array_union_operands_x86_64(ctx);
            abi::emit_call_label(ctx.emitter, "__rt_hash_union");
            ctx.emitter.label(&done);
            ctx.emitter.instruction("add rsp, 32");                             // release runtime-kind dispatch temporaries
        }
    }
    Ok(())
}

/// Reloads staged union operands into the AArch64 argument registers.
fn load_array_union_operands_aarch64(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.instruction("ldr x0, [sp]");                                    // restore the left union operand
    ctx.emitter.instruction("ldr x1, [sp, #8]");                                // restore the right union operand
}

/// Reloads staged union operands into the x86_64 argument registers.
fn load_array_union_operands_x86_64(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                        // restore the left union operand
    ctx.emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // restore the right union operand
}

/// Reports whether a union operand's static type leaves its runtime storage kind open.
pub(super) fn array_union_operand_is_gradual(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Array(elem) if elem.codegen_repr() == PhpType::Mixed)
}

/// Lowers indexed+associative array union through the shared hash runtime helper.
pub(super) fn lower_array_hash_union(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let left = expect_operand(inst, 0)?;
    let right = expect_operand(inst, 1)?;
    require_indexed_array(ctx.value_php_type(left)?, inst)?;
    require_assoc_union_hash_operand(ctx.value_php_type(right)?, inst)?;
    let result_value_ty = require_array_to_hash_result(&inst.result_php_type.codegen_repr(), inst)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let hash_left = ctx.next_label("array_hash_union_hash_left");
            let done = ctx.next_label("array_hash_union_runtime_done");
            ctx.load_value_to_reg(left, "x0")?;
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #3");                              // detect a runtime-promoted left array
            ctx.emitter.instruction(&format!("b.eq {hash_left}"));              // two hash operands use the associative helper
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.load_value_to_reg(right, "x1")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_hash_union");
            ctx.emitter.instruction(&format!("b {done}"));                      // join with the fresh hash result in x0
            ctx.emitter.label(&hash_left);
            abi::emit_pop_reg(ctx.emitter, "x0");
            ctx.load_value_to_reg(right, "x1")?;
            abi::emit_call_label(ctx.emitter, "__rt_hash_union");
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            let hash_left = ctx.next_label("array_hash_union_hash_left");
            let done = ctx.next_label("array_hash_union_runtime_done");
            ctx.load_value_to_reg(left, "rax")?;
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp rax, 3");                              // detect a runtime-promoted left array
            ctx.emitter.instruction(&format!("je {hash_left}"));                // two hash operands use the associative helper
            abi::emit_pop_reg(ctx.emitter, "rdi");
            ctx.load_value_to_reg(right, "rsi")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_hash_union");
            ctx.emitter.instruction(&format!("jmp {done}"));                    // join with the fresh hash result in rax
            ctx.emitter.label(&hash_left);
            abi::emit_pop_reg(ctx.emitter, "rdi");
            ctx.load_value_to_reg(right, "rsi")?;
            abi::emit_call_label(ctx.emitter, "__rt_hash_union");
            ctx.emitter.label(&done);
        }
    }
    convert_hash_union_result_to_mixed_if_needed(ctx, &result_value_ty);
    store_if_result(ctx, inst)
}

/// Lowers an indexed-array element read for AArch64 targets.
fn lower_array_get_aarch64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    index: ValueId,
    elem_ty: &PhpType,
    result_ty: &PhpType,
    warn_on_missing: bool,
    mode: ArrayGetMode,
) -> Result<()> {
    let array_reg = abi::symbol_scratch_reg(ctx.emitter);
    let len_reg = abi::secondary_scratch_reg(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    let null_label = ctx.next_label("array_get_null");
    let null_receiver_label = ctx.next_label("array_get_null_recv");
    let fallback_label = ctx.next_label("array_get_fallback");
    let done_label = ctx.next_label("array_get_done");
    let promoted_label = ctx.next_label("array_get_promoted");
    let boxed_mixed_label = ctx.next_label("array_get_boxed_mixed");

    // An `Array(_)`-typed local can be backed by HASH storage at runtime: a mixed-key write
    // promotes the storage kind while the checker only promotes the STATIC type to `AssocArray` at
    // a provably string-keyed write. The packed payload walk below is only valid on kind-2 storage
    // — on a hash it bounds-checks the index against the header's live-entry count and then reads
    // the header's own fields as if they were elements, which SEGFAULTED. Dispatch on the runtime
    // kind, exactly as the `isset` probe and `__rt_array_get_mixed_key` already do.
    // An array with no element type has no elements to read, and the hash-value materializer has no
    // representation to produce for `Void`/`Never`, so such a receiver keeps the packed-only path:
    // every read of it is a miss either way.
    let elem_is_empty = matches!(elem_ty.codegen_repr(), PhpType::Void | PhpType::Never);
    // The promoted read is emitted speculatively, so it must be *representable* for every element
    // type it is emitted for — an unsupported one fails the compile instead of sitting unreached.
    // `?int` (`TaggedScalar`) has no hash representation on either side of the lookup, so an array
    // of them can never be hash-backed and the packed-only path stays correct.
    let can_read_promoted = !elem_is_empty && super::hashes::hash_get_supports_value_type(elem_ty);
    // Runtime producers expose their result arrays through boxed Mixed slots even when a trusted
    // signature gives callers a concrete element type. Keep the static fast path, but honor the
    // value-type stamp before interpreting the payload width. Write-oriented reads need the actual
    // parent slot and therefore continue through their dedicated storage helpers.
    let can_read_boxed_mixed = matches!(mode, ArrayGetMode::Retaining)
        && !matches!(elem_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
    // Gate on the IR type, NOT the PHP type: `Op::IChecked*` — what `$i++` lowers to — reports a
    // PHP type of `Mixed` while its runtime value is a RAW INTEGER. Unboxing that as a cell pointer
    // reads garbage, and every read through an incremented loop counter silently returned nothing.
    let index_is_mixed_key = matches!(
        ctx.value_ir_type(index)?,
        crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed)
    );
    ctx.load_value_to_reg(array, array_reg)?;
    // -- guard the receiver before reading its storage-kind metadata --
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        array_reg,
        len_reg,
        &null_receiver_label,
    );
    if can_read_promoted {
        ctx.emitter
            .instruction(
            &format!("ldr {}, [{}, #-8]", len_reg, array_reg)
        );                                                                      // load the storage-kind metadata word from the array header
        ctx.emitter
            .instruction(
            &format!("and {}, {}, #0xff", len_reg, len_reg)
        );                                                                      // isolate the low byte holding the storage kind
        ctx.emitter.instruction(&format!("cmp {}, #3", len_reg));               // kind 3 = storage was promoted to a hash at runtime
        ctx.emitter.instruction(&format!("b.eq {}", promoted_label));           // a promoted array has no packed payload to index into
    }

    // A `Mixed` key arrives as a boxed cell, not an integer. Materialize it into the normalized
    // (key_lo, key_hi) pair — which also applies PHP's numeric-string rule — and reject a genuine
    // string key outright: packed storage never holds one.
    if index_is_mixed_key {
        super::hashes::materialize_hash_key_aarch64(ctx, index)?;
        ctx.emitter.instruction("cmn x2, #1");                                  // key_hi == -1 marks an integer key
        ctx.emitter.instruction(&format!("b.ne {}", null_label));               // a string key never exists in packed storage
        ctx.emitter.instruction(&format!("mov {}, x1", result_reg));            // adopt the normalized integer key as the offset
    } else {
        ctx.load_value_to_reg(index, result_reg)?;
    }
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.emitter.instruction(&format!("cmp {}, #0", result_reg));                // check whether the indexed-array offset is negative
    ctx.emitter.instruction(&format!("b.lt {}", null_label));                   // negative indexed-array offsets read as null
    abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0);
    ctx.emitter.instruction(&format!("cmp {}, {}", result_reg, len_reg));       // compare the requested offset against the indexed-array length
    ctx.emitter.instruction(&format!("b.ge {}", null_label));                   // out-of-range indexed-array offsets read as null
    if can_read_boxed_mixed {
        ctx.emitter.instruction(&format!("ldr {}, [{}, #-8]", len_reg, array_reg)); // load the packed indexed-array value-type stamp
        ctx.emitter.instruction(&format!("ubfx {}, {}, #8, #7", len_reg, len_reg)); // isolate the runtime element value-type tag
        ctx.emitter.instruction(&format!(
            "cmp {}, #{}",
            len_reg,
            runtime_value_tag(&PhpType::Mixed)
        )); // compare against boxed Mixed slots
        ctx.emitter.instruction(&format!("b.eq {}", boxed_mixed_label));        // use the runtime slot representation instead of the static payload width
    }
    emit_array_get_in_bounds_aarch64(ctx, array_reg, result_reg, elem_ty, result_ty, mode)?;
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip the null fallback after a successful indexed-array read

    if can_read_boxed_mixed {
        ctx.emitter.label(&boxed_mixed_label);
        ctx.emitter.instruction(&format!("add {}, {}, #24", array_reg, array_reg)); // skip the indexed-array header to reach boxed Mixed slots
        ctx.emitter.instruction(&format!("ldr {}, [{}, {}, lsl #3]", result_reg, array_reg, result_reg)); // load the selected boxed Mixed cell
        super::mixed_property_runtime::cast_loaded_mixed_pointer_to_result(
            ctx,
            &elem_ty.codegen_repr(),
        )?;
        if matches!(result_ty, PhpType::TaggedScalar) {
            crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
        }
        ctx.emitter.instruction(&format!("b {}", done_label));                  // join the ordinary successful-read result path
    }

    // -- promoted to hash storage: read through the hash, materializing the SAME representation
    //    the packed path produces, so the op's result type is unchanged --
    if can_read_promoted {
        ctx.emitter.label(&promoted_label);
        super::hashes::materialize_hash_key_aarch64(ctx, index)?;
        ctx.load_value_to_reg(array, "x0")?;
        abi::emit_call_label(ctx.emitter, "__rt_hash_get");
        ctx.emitter.instruction(&format!("cbz x0, {}", null_label));            // a missing key falls through to the shared null/warning path
        super::hashes::emit_hash_get_success_aarch64(ctx, elem_ty, result_ty, false)?;
        ctx.emitter.instruction(&format!("b {}", done_label));                  // skip the null fallback after a promoted-hash read
    }

    ctx.emitter.label(&null_label);
    if warn_on_missing {
        emit_undefined_array_key_warning(ctx, inst);
    }
    abi::emit_jump(ctx.emitter, &fallback_label);
    ctx.emitter.label(&null_receiver_label);
    if warn_on_missing {
        emit_array_offset_on_null_warning_at(ctx, inst);
    }
    ctx.emitter.label(&fallback_label);
    emit_array_get_null_fallback(ctx, result_ty, !warn_on_missing);
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers an indexed-array element write for AArch64 targets.
fn lower_array_set_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    raw_value_ty: &PhpType,
    value_ty: &PhpType,
) -> Result<()> {
    if matches!(value_ty, PhpType::Mixed) {
        return lower_mixed_array_set_aarch64(ctx, array, index, value, raw_value_ty);
    }
    ctx.load_value_to_reg(array, "x0")?;
    ctx.load_value_to_reg(index, "x1")?;
    match value_ty {
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(value, "x2")?;
            abi::emit_load_int_immediate(ctx.emitter, "x3", crate::codegen_support::array_entry_runtime_tag(value_ty) as i64); // hash entry tag if this write promotes the array
            abi::emit_call_label(ctx.emitter, "__rt_array_set_int");
        }
        PhpType::Callable => {
            // `__rt_array_set_callable` retains the descriptor for the array owner, releases
            // the descriptor it overwrites, and stamps the storage `value_type 10` so the
            // array's own destructor releases it too. The plain int setter did none of that,
            // which leaked one descriptor per replacement (bug #45161).
            ctx.load_value_to_reg(value, "x0")?;
            ctx.emitter.instruction("mov x2, x0");                              // pass the descriptor to the callable-aware setter
            ctx.load_value_to_reg(array, "x0")?;
            ctx.load_value_to_reg(index, "x1")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_set_callable");
        }
        PhpType::Str => {
            ctx.load_string_value_to_regs(value, "x2", "x3")?;
            let staged = super::ownership::stage_string_byte_view(ctx, value, "x2", "x3");
            abi::emit_call_label(ctx.emitter, "__rt_array_set_str");
            super::ownership::release_string_byte_stage(ctx, staged);
        }
        other if other.is_refcounted() => {
            ctx.load_value_to_reg(value, "x2")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_set_refcounted");
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_set value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Lowers an indexed-array element read for x86_64 targets.
fn lower_array_get_x86_64(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    index: ValueId,
    elem_ty: &PhpType,
    result_ty: &PhpType,
    warn_on_missing: bool,
    mode: ArrayGetMode,
) -> Result<()> {
    let array_reg = abi::symbol_scratch_reg(ctx.emitter);
    let len_reg = abi::secondary_scratch_reg(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    let null_label = ctx.next_label("array_get_null");
    let null_receiver_label = ctx.next_label("array_get_null_recv");
    let fallback_label = ctx.next_label("array_get_fallback");
    let done_label = ctx.next_label("array_get_done");
    let promoted_label = ctx.next_label("array_get_promoted");
    let boxed_mixed_label = ctx.next_label("array_get_boxed_mixed");

    // Storage-kind guarded exactly like the AArch64 twin: an `Array(_)`-typed local can be
    // hash-backed at runtime, and walking its packed payload then reads the hash header's own
    // fields as elements.
    // See the AArch64 twin: an array with no element type keeps the packed-only path.
    let elem_is_empty = matches!(elem_ty.codegen_repr(), PhpType::Void | PhpType::Never);
    // See the AArch64 twin: the promoted read is emitted speculatively, so an element type the hash
    // path cannot materialize (`?int` — `TaggedScalar`) fails the compile rather than sitting
    // unreached. Such an array can never be hash-backed, so the packed-only path stays correct.
    let can_read_promoted = !elem_is_empty && super::hashes::hash_get_supports_value_type(elem_ty);
    // See the AArch64 twin: runtime-produced boxed Mixed slots must be read according to their
    // value-type stamp even when the trusted static result type is concrete.
    let can_read_boxed_mixed = matches!(mode, ArrayGetMode::Retaining)
        && !matches!(elem_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
    // Gate on the IR type, NOT the PHP type: `Op::IChecked*` — what `$i++` lowers to — reports a
    // PHP type of `Mixed` while its runtime value is a RAW INTEGER. Unboxing that as a cell pointer
    // reads garbage, and every read through an incremented loop counter silently returned nothing.
    let index_is_mixed_key = matches!(
        ctx.value_ir_type(index)?,
        crate::ir::IrType::Heap(crate::ir::IrHeapKind::Mixed)
    );
    ctx.load_value_to_reg(array, array_reg)?;
    // -- guard the receiver before reading its storage-kind metadata --
    crate::codegen::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        array_reg,
        len_reg,
        &null_receiver_label,
    );
    if can_read_promoted {
        ctx.emitter
            .instruction(
            &format!("mov {}, QWORD PTR [{} - 8]", len_reg, array_reg)
        );                                                                      // load the storage-kind metadata word from the array header
        ctx.emitter.instruction(&format!("and {}, 0xff", len_reg));             // isolate the low byte holding the storage kind
        ctx.emitter.instruction(&format!("cmp {}, 3", len_reg));                // kind 3 = storage was promoted to a hash at runtime
        ctx.emitter.instruction(&format!("je {}", promoted_label));             // a promoted array has no packed payload to index into
    }

    // See the AArch64 twin: a `Mixed` key is materialized, not loaded as an integer.
    if index_is_mixed_key {
        super::hashes::materialize_hash_key_x86_64(ctx, index)?;
        ctx.emitter.instruction("cmp rdx, -1");                                 // key_hi == -1 marks an integer key
        ctx.emitter.instruction(&format!("jne {}", null_label));                // a string key never exists in packed storage
        ctx.emitter.instruction(&format!("mov {}, rsi", result_reg));           // adopt the normalized integer key as the offset
    } else {
        ctx.load_value_to_reg(index, result_reg)?;
    }
    ctx.load_value_to_reg(array, array_reg)?;
    ctx.emitter.instruction(&format!("cmp {}, 0", result_reg));                 // check whether the indexed-array offset is negative
    ctx.emitter.instruction(&format!("jl {}", null_label));                     // negative indexed-array offsets read as null
    abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0);
    ctx.emitter.instruction(&format!("cmp {}, {}", result_reg, len_reg));       // compare the requested offset against the indexed-array length
    ctx.emitter.instruction(&format!("jge {}", null_label));                    // out-of-range indexed-array offsets read as null
    if can_read_boxed_mixed {
        ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{} - 8]", len_reg, array_reg)); // load the packed indexed-array value-type stamp
        ctx.emitter.instruction(&format!("shr {}, 8", len_reg));                // move the runtime element value-type tag into the low bits
        ctx.emitter.instruction(&format!("and {}, 0x7f", len_reg));             // isolate the runtime element value-type tag
        ctx.emitter.instruction(&format!(
            "cmp {}, {}",
            len_reg,
            runtime_value_tag(&PhpType::Mixed)
        )); // compare against boxed Mixed slots
        ctx.emitter.instruction(&format!("je {}", boxed_mixed_label));          // use the runtime slot representation instead of the static payload width
    }
    emit_array_get_in_bounds_x86_64(ctx, array_reg, result_reg, elem_ty, result_ty, mode)?;
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip the null fallback after a successful indexed-array read

    if can_read_boxed_mixed {
        ctx.emitter.label(&boxed_mixed_label);
        ctx.emitter.instruction(&format!("lea {}, [{} + 24]", array_reg, array_reg)); // skip the indexed-array header to reach boxed Mixed slots
        ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{} + {} * 8]", result_reg, array_reg, result_reg)); // load the selected boxed Mixed cell
        super::mixed_property_runtime::cast_loaded_mixed_pointer_to_result(
            ctx,
            &elem_ty.codegen_repr(),
        )?;
        if matches!(result_ty, PhpType::TaggedScalar) {
            crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
        }
        ctx.emitter.instruction(&format!("jmp {}", done_label));                // join the ordinary successful-read result path
    }

    // -- promoted to hash storage: read through the hash, materializing the SAME representation
    //    the packed path produces, so the op's result type is unchanged --
    if can_read_promoted {
        ctx.emitter.label(&promoted_label);
        super::hashes::materialize_hash_key_x86_64(ctx, index)?;
        ctx.load_value_to_reg(array, "rdi")?;
        abi::emit_call_label(ctx.emitter, "__rt_hash_get");
        ctx.emitter.instruction("test rax, rax");                               // did the promoted hash storage hold the key?
        ctx.emitter.instruction(&format!("jz {}", null_label));                 // a missing key falls through to the shared null/warning path
        super::hashes::emit_hash_get_success_x86_64(ctx, elem_ty, result_ty, false)?;
        ctx.emitter.instruction(&format!("jmp {}", done_label));                // skip the null fallback after a promoted-hash read
    }

    ctx.emitter.label(&null_label);
    if warn_on_missing {
        emit_undefined_array_key_warning(ctx, inst);
    }
    abi::emit_jump(ctx.emitter, &fallback_label);
    ctx.emitter.label(&null_receiver_label);
    if warn_on_missing {
        emit_array_offset_on_null_warning_at(ctx, inst);
    }
    ctx.emitter.label(&fallback_label);
    emit_array_get_null_fallback(ctx, result_ty, !warn_on_missing);
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Lowers an indexed-array element write for x86_64 targets.
fn lower_array_set_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    raw_value_ty: &PhpType,
    value_ty: &PhpType,
) -> Result<()> {
    if matches!(value_ty, PhpType::Mixed) {
        return lower_mixed_array_set_x86_64(ctx, array, index, value, raw_value_ty);
    }
    ctx.load_value_to_reg(array, "rdi")?;
    ctx.load_value_to_reg(index, "rsi")?;
    match value_ty {
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(value, "rdx")?;
            abi::emit_load_int_immediate(ctx.emitter, "rcx", crate::codegen_support::array_entry_runtime_tag(value_ty) as i64); // hash entry tag if this write promotes the array
            abi::emit_call_label(ctx.emitter, "__rt_array_set_int");
        }
        PhpType::Callable => {
            // `__rt_array_set_callable` retains the descriptor for the array owner, releases
            // the descriptor it overwrites, and stamps the storage `value_type 10` so the
            // array's own destructor releases it too. The plain int setter did none of that,
            // which leaked one descriptor per replacement (bug #45161).
            ctx.load_value_to_reg(value, "rax")?;
            ctx.emitter.instruction("mov rdx, rax");                            // pass the descriptor to the callable-aware setter
            ctx.load_value_to_reg(array, "rdi")?;
            ctx.load_value_to_reg(index, "rsi")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_set_callable");
        }
        PhpType::Str => {
            ctx.load_string_value_to_regs(value, "rdx", "rcx")?;
            let staged = super::ownership::stage_string_byte_view(ctx, value, "rdx", "rcx");
            abi::emit_call_label(ctx.emitter, "__rt_array_set_str");
            super::ownership::release_string_byte_stage(ctx, staged);
        }
        other if other.is_refcounted() => {
            ctx.load_value_to_reg(value, "rdx")?;
            abi::emit_call_label(ctx.emitter, "__rt_array_set_refcounted");
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_set value PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Emits the in-bounds indexed-array payload load for AArch64.
fn emit_array_get_in_bounds_aarch64(
    ctx: &mut FunctionContext<'_>,
    array_reg: &str,
    index_reg: &str,
    elem_ty: &PhpType,
    result_ty: &PhpType,
    mode: ArrayGetMode,
) -> Result<()> {
    if let ArrayGetMode::ForWrite { helper } = mode {
        emit_array_get_for_write_in_bounds_aarch64(ctx, array_reg, index_reg, helper);
        return Ok(());
    }
    let widened_done = if !matches!(elem_ty, PhpType::Void | PhpType::Never | PhpType::Mixed) {
        let typed = ctx.next_label("array_get_typed_payload");
        let done = ctx.next_label("array_get_widened_done");
        ctx.emitter.instruction(&format!("ldr x11, [{}, #-8]", array_reg));     // load the runtime indexed-array value type
        ctx.emitter.instruction("ubfx x11, x11, #8, #7");                       // isolate the value type without the COW flag
        ctx.emitter.instruction("cmp x11, #7");                                 // tag 7 means the slots were widened to boxed Mixed
        ctx.emitter.instruction(&format!("b.ne {}", typed));                    // preserve the ordinary typed-slot fast path
        ctx.emitter.instruction(&format!("add {}, {}, #24", array_reg, array_reg)); // move to the pointer-sized Mixed payload base
        let load_widened = format!(
            "ldr x0, [{}, {}, lsl #3]",
            array_reg, index_reg
        );
        ctx.emitter.instruction(&load_widened);                                 // load the boxed element using its widened slot layout
        let unbox_label = if matches!(elem_ty.codegen_repr(), PhpType::Buffer(_)) { "__rt_mixed_unbox_lenient" } else { "__rt_mixed_unbox" }; // a buffer element is a handle in a tag-15 box
        abi::emit_call_label(ctx.emitter, unbox_label);
        materialize_widened_array_payload_aarch64(ctx, elem_ty, result_ty);
        ctx.emitter.instruction(&format!("b {}", done));                        // skip the original static-layout load
        ctx.emitter.label(&typed);
        Some(done)
    } else {
        None
    };
    match elem_ty {
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, index_reg, 0x7fff_ffff_ffff_fffe);
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter
                .instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach element payloads
            ctx.emitter
                .instruction(
                &format!("ldr {}, [{}, {}, lsl #3]", index_reg, array_reg, index_reg)
            );                                                                  // load the selected pointer-sized indexed-array element
            if matches!(elem_ty, PhpType::Callable) {
                abi::emit_incref_if_refcounted(ctx.emitter, elem_ty);
            }
            if matches!(result_ty, PhpType::TaggedScalar) {
                crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
            }
        }
        PhpType::Float => {
            ctx.emitter
                .instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach float payloads
            ctx.emitter
                .instruction(
                &format!("ldr d0, [{}, {}, lsl #3]", array_reg, index_reg)
            );                                                                  // load the selected indexed-array float element
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            ctx.emitter
                .instruction(
                &format!("lsl {}, {}, #4", index_reg, index_reg)
            );                                                                  // scale the string-array offset by the pointer-plus-length slot size
            ctx.emitter
                .instruction(
                &format!("add {}, {}, {}", array_reg, array_reg, index_reg)
            );                                                                  // move to the selected string slot within the indexed array
            ctx.emitter
                .instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header before loading the string slot
            abi::emit_load_from_address(ctx.emitter, ptr_reg, array_reg, 0);
            abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 8);
        }
        PhpType::TaggedScalar => {
            let tag_reg = crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter);
            ctx.emitter
                .instruction(
                &format!("lsl {}, {}, #4", index_reg, index_reg)
            );                                                                  // scale the tagged-scalar offset by the payload-plus-tag slot size
            ctx.emitter
                .instruction(
                &format!("add {}, {}, {}", array_reg, array_reg, index_reg)
            );                                                                  // move to the selected tagged-scalar slot within the indexed array
            ctx.emitter
                .instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header before loading the tagged-scalar slot
            abi::emit_load_from_address(ctx.emitter, index_reg, array_reg, 0);
            abi::emit_load_from_address(ctx.emitter, tag_reg, array_reg, 8);
        }
        PhpType::Mixed => {
            ctx.emitter
                .instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach Mixed cell payloads
            ctx.emitter
                .instruction(
                &format!("ldr {}, [{}, {}, lsl #3]", index_reg, array_reg, index_reg)
            );                                                                  // load the selected boxed Mixed cell
            emit_mixed_array_get_deref_invoker_ref_cell(ctx, index_reg);
        }
        other if other.is_refcounted() => {
            ctx.emitter
                .instruction(
                &format!("add {}, {}, #24", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach pointer payloads
            ctx.emitter
                .instruction(
                &format!("ldr {}, [{}, {}, lsl #3]", index_reg, array_reg, index_reg)
            );                                                                  // load the selected refcounted indexed-array element
            abi::emit_incref_if_refcounted(ctx.emitter, other);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_get element PHP type {:?}",
                other
            )));
        }
    }
    if let Some(done) = widened_done {
        ctx.emitter.label(&done);
    }
    Ok(())
}

/// Emits the in-bounds indexed-array payload load for x86_64.
fn emit_array_get_in_bounds_x86_64(
    ctx: &mut FunctionContext<'_>,
    array_reg: &str,
    index_reg: &str,
    elem_ty: &PhpType,
    result_ty: &PhpType,
    mode: ArrayGetMode,
) -> Result<()> {
    if let ArrayGetMode::ForWrite { helper } = mode {
        emit_array_get_for_write_in_bounds_x86_64(ctx, array_reg, index_reg, helper);
        return Ok(());
    }
    let widened_done = if !matches!(elem_ty, PhpType::Void | PhpType::Never | PhpType::Mixed) {
        let typed = ctx.next_label("array_get_typed_payload");
        let done = ctx.next_label("array_get_widened_done");
        let load_value_type = format!(
            "mov rcx, QWORD PTR [{} - 8]",
            array_reg
        );
        ctx.emitter.instruction(&load_value_type);                              // load the runtime indexed-array value type
        ctx.emitter.instruction("shr rcx, 8");                                  // move the value type byte into the low bits
        ctx.emitter.instruction("and rcx, 0x7f");                               // isolate the value type without the COW flag
        ctx.emitter.instruction("cmp rcx, 7");                                  // tag 7 means the slots were widened to boxed Mixed
        ctx.emitter.instruction(&format!("jne {}", typed));                     // preserve the ordinary typed-slot fast path
        ctx.emitter.instruction(&format!("lea {}, [{} + 24]", array_reg, array_reg)); // move to the pointer-sized Mixed payload base
        let load_widened = format!(
            "mov rax, QWORD PTR [{} + {} * 8]",
            array_reg, index_reg
        );
        ctx.emitter.instruction(&load_widened);                                 // load the boxed element using its widened slot layout
        let unbox_label = if matches!(elem_ty.codegen_repr(), PhpType::Buffer(_)) { "__rt_mixed_unbox_lenient" } else { "__rt_mixed_unbox" }; // a buffer element is a handle in a tag-15 box
        abi::emit_call_label(ctx.emitter, unbox_label);
        materialize_widened_array_payload_x86_64(ctx, elem_ty, result_ty);
        ctx.emitter.instruction(&format!("jmp {}", done));                      // skip the original static-layout load
        ctx.emitter.label(&typed);
        Some(done)
    } else {
        None
    };
    match elem_ty {
        PhpType::Void | PhpType::Never => {
            abi::emit_load_int_immediate(ctx.emitter, index_reg, 0x7fff_ffff_ffff_fffe);
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter
                .instruction(
                &format!("lea {}, [{} + 24]", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach element payloads
            ctx.emitter
                .instruction(
                &format!("mov {}, QWORD PTR [{} + {} * 8]", index_reg, array_reg, index_reg)
            );                                                                  // load the selected pointer-sized indexed-array element
            if matches!(elem_ty, PhpType::Callable) {
                abi::emit_incref_if_refcounted(ctx.emitter, elem_ty);
            }
            if matches!(result_ty, PhpType::TaggedScalar) {
                crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
            }
        }
        PhpType::Float => {
            ctx.emitter
                .instruction(
                &format!("lea {}, [{} + 24]", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach float payloads
            ctx.emitter
                .instruction(
                &format!("movsd xmm0, QWORD PTR [{} + {} * 8]", array_reg, index_reg)
            );                                                                  // load the selected indexed-array float element
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            ctx.emitter.instruction(&format!("shl {}, 4", index_reg));          // scale the string-array offset by the pointer-plus-length slot size
            ctx.emitter
                .instruction(
                &format!("add {}, {}", array_reg, index_reg)
            );                                                                  // move to the selected string slot within the indexed array
            ctx.emitter.instruction(&format!("add {}, 24", array_reg));         // skip the indexed-array header before loading the string slot
            abi::emit_load_from_address(ctx.emitter, ptr_reg, array_reg, 0);
            abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 8);
        }
        PhpType::TaggedScalar => {
            let tag_reg = crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter);
            ctx.emitter.instruction(&format!("shl {}, 4", index_reg));          // scale the tagged-scalar offset by the payload-plus-tag slot size
            ctx.emitter
                .instruction(
                &format!("add {}, {}", array_reg, index_reg)
            );                                                                  // move to the selected tagged-scalar slot within the indexed array
            ctx.emitter.instruction(&format!("add {}, 24", array_reg));         // skip the indexed-array header before loading the tagged-scalar slot
            abi::emit_load_from_address(ctx.emitter, index_reg, array_reg, 0);
            abi::emit_load_from_address(ctx.emitter, tag_reg, array_reg, 8);
        }
        PhpType::Mixed => {
            ctx.emitter
                .instruction(
                &format!("lea {}, [{} + 24]", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach Mixed cell payloads
            ctx.emitter
                .instruction(
                &format!("mov {}, QWORD PTR [{} + {} * 8]", index_reg, array_reg, index_reg)
            );                                                                  // load the selected boxed Mixed cell
            emit_mixed_array_get_deref_invoker_ref_cell(ctx, index_reg);
        }
        other if other.is_refcounted() => {
            ctx.emitter
                .instruction(
                &format!("lea {}, [{} + 24]", array_reg, array_reg)
            );                                                                  // skip the indexed-array header to reach pointer payloads
            ctx.emitter
                .instruction(
                &format!("mov {}, QWORD PTR [{} + {} * 8]", index_reg, array_reg, index_reg)
            );                                                                  // load the selected refcounted indexed-array element
            abi::emit_incref_if_refcounted(ctx.emitter, other);
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_get element PHP type {:?}",
                other
            )));
        }
    }
    if let Some(done) = widened_done {
        ctx.emitter.label(&done);
    }
    Ok(())
}

/// Adapts an unboxed Mixed slot to a statically concrete AArch64 array result.
fn materialize_widened_array_payload_aarch64(
    ctx: &mut FunctionContext<'_>,
    elem_ty: &PhpType,
    result_ty: &PhpType,
) {
    match elem_ty {
        PhpType::Int
        | PhpType::Bool
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter.instruction("mov x0, x1");                              // move the unboxed low word into the integer result register
            if matches!(elem_ty, PhpType::Callable) {
                abi::emit_incref_if_refcounted(ctx.emitter, elem_ty);
            }
            if matches!(result_ty, PhpType::TaggedScalar) {
                crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
            }
        }
        PhpType::Float => ctx.emitter.instruction("fmov d0, x1"),               // move the unboxed float bits into the float result register
        PhpType::Str => {}
        PhpType::TaggedScalar => {
            ctx.emitter.instruction("mov x9, x0");                              // preserve the runtime scalar tag
            ctx.emitter.instruction("mov x0, x1");                              // move the unboxed payload into the scalar result register
            ctx.emitter.instruction("mov x1, x9");                              // pair the payload with its runtime tag
        }
        other if other.is_refcounted() => {
            ctx.emitter.instruction("mov x0, x1");                              // return the unboxed pointer-backed payload
            abi::emit_incref_if_refcounted(ctx.emitter, other);
        }
        _ => {}
    }
}

/// Adapts an unboxed Mixed slot to a statically concrete x86_64 array result.
fn materialize_widened_array_payload_x86_64(
    ctx: &mut FunctionContext<'_>,
    elem_ty: &PhpType,
    result_ty: &PhpType,
) {
    match elem_ty {
        PhpType::Int
        | PhpType::Bool
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter.instruction("mov rax, rdi");                            // move the unboxed low word into the integer result register
            if matches!(elem_ty, PhpType::Callable) {
                abi::emit_incref_if_refcounted(ctx.emitter, elem_ty);
            }
            if matches!(result_ty, PhpType::TaggedScalar) {
                crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
            }
        }
        PhpType::Float => ctx.emitter.instruction("movq xmm0, rdi"),            // move the unboxed float bits into the float result register
        PhpType::Str => {
            ctx.emitter.instruction("mov rax, rdi");                            // move the unboxed string pointer into the string result register
        }
        PhpType::TaggedScalar => {
            ctx.emitter.instruction("mov r10, rax");                            // preserve the runtime scalar tag
            ctx.emitter.instruction("mov rax, rdi");                            // move the unboxed payload into the scalar result register
            ctx.emitter.instruction("mov rdx, r10");                            // pair the payload with its runtime tag
        }
        other if other.is_refcounted() => {
            ctx.emitter.instruction("mov rax, rdi");                            // return the unboxed pointer-backed payload
            abi::emit_incref_if_refcounted(ctx.emitter, other);
        }
        _ => {}
    }
}

/// Emits the in-bounds copy-on-write element fetch for AArch64.
///
/// Computes the element slot address, separates the container it holds through `helper`, and
/// stores the (possibly new) pointer straight back into that slot. The store is unconditional
/// because the helper returns the original pointer untouched whenever no split was needed, and
/// it is what keeps the refcounts balanced on the split path: the `ensure_unique` helpers drop
/// one reference from the shared original, and the slot it came from is exactly the owner giving
/// that reference up, taking the fresh clone in exchange.
///
/// The slot address is spilled across the call because both scratch registers used here are
/// caller-saved. Result: the unique element pointer in the integer result register, BORROWED —
/// the parent slot owns it.
fn emit_array_get_for_write_in_bounds_aarch64(
    ctx: &mut FunctionContext<'_>,
    array_reg: &str,
    index_reg: &str,
    helper: &str,
) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    ctx.emitter.instruction(&format!("add {}, {}, #24", array_reg, array_reg)); // skip the indexed-array header to reach element payloads
    ctx.emitter
        .instruction(
        &format!("add {}, {}, {}, lsl #3", array_reg, array_reg, index_reg)
    );                                                                          // address the selected element slot within the payload
    abi::emit_push_reg(ctx.emitter, array_reg);                                // preserve the element slot address across the copy-on-write helper call
    abi::emit_load_from_address(ctx.emitter, result_reg, array_reg, 0);
    abi::emit_call_label(ctx.emitter, helper);
    abi::emit_pop_reg(ctx.emitter, array_reg);                                 // restore the element slot address after the copy-on-write helper call
    abi::emit_store_to_address(ctx.emitter, result_reg, array_reg, 0);
}

/// Emits the in-bounds copy-on-write element fetch for x86_64. Mirrors the AArch64 shape.
fn emit_array_get_for_write_in_bounds_x86_64(
    ctx: &mut FunctionContext<'_>,
    array_reg: &str,
    index_reg: &str,
    helper: &str,
) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    ctx.emitter
        .instruction(
        &format!("lea {}, [{} + 24]", array_reg, array_reg)
    );                                                                          // skip the indexed-array header to reach element payloads
    ctx.emitter
        .instruction(
        &format!("lea {}, [{} + {} * 8]", array_reg, array_reg, index_reg)
    );                                                                          // address the selected element slot within the payload
    abi::emit_push_reg(ctx.emitter, array_reg);                                // preserve the element slot address across the copy-on-write helper call
    abi::emit_load_from_address(ctx.emitter, "rdi", array_reg, 0);
    abi::emit_call_label(ctx.emitter, helper);
    abi::emit_pop_reg(ctx.emitter, array_reg);                                 // restore the element slot address after the copy-on-write helper call
    abi::emit_store_to_address(ctx.emitter, result_reg, array_reg, 0);
}

/// Copies a loaded Mixed slot into a fresh zval cell, dereferencing ref-cell markers first.
pub(super) fn emit_mixed_array_get_deref_invoker_ref_cell(
    ctx: &mut FunctionContext<'_>,
    mixed_reg: &str,
) {
    let ref_label = ctx.next_label("array_get_mixed_ref_cell");
    let done_label = ctx.next_label("array_get_mixed_done");
    let tag_reg = abi::secondary_scratch_reg(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cbz {}, {}", mixed_reg, done_label));    // null gap cells read as PHP null and carry no tag word to inspect
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("test {}, {}", mixed_reg, mixed_reg));    // null gap cells read as PHP null and carry no tag word to inspect
            ctx.emitter.instruction(&format!("jz {}", done_label));             // skip marker detection for null gap cells
        }
    }
    abi::emit_load_from_address(ctx.emitter, tag_reg, mixed_reg, 0);
    emit_branch_if_invoker_ref_cell_tag(ctx, tag_reg, &ref_label);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rsi, rdx");                                // adapt the unboxed high payload word to the boxing helper ABI
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&ref_label);
    emit_box_loaded_invoker_ref_cell_value_as_mixed(ctx, mixed_reg);
    ctx.emitter.label(&done_label);
}

/// Boxes the current value referenced by a loaded invoker ref-cell marker.
pub(super) fn emit_box_loaded_invoker_ref_cell_value_as_mixed(
    ctx: &mut FunctionContext<'_>,
    mixed_reg: &str,
) {
    let ref_cell_reg = abi::symbol_scratch_reg(ctx.emitter);
    let tag_reg = abi::secondary_scratch_reg(ctx.emitter);
    let lo_reg = abi::tertiary_scratch_reg(ctx.emitter);
    let hi_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x12",
        Arch::X86_64 => "rdx",
    };
    let string_hi_label = ctx.next_label("array_get_mixed_ref_string_hi");
    let mixed_cell_label = ctx.next_label("array_get_mixed_ref_cell");
    let box_label = ctx.next_label("array_get_mixed_ref_box");
    let done_label = ctx.next_label("array_get_mixed_ref_done");
    let ordinary_label = ctx.next_label("array_get_mixed_ref_not_tagged_scalar");

    abi::emit_load_from_address(ctx.emitter, ref_cell_reg, mixed_reg, 8);
    abi::emit_load_from_address(ctx.emitter, tag_reg, mixed_reg, 16);
    abi::emit_load_from_address(ctx.emitter, lo_reg, ref_cell_reg, 0);
    abi::emit_load_int_immediate(ctx.emitter, hi_reg, 0);
    crate::codegen_support::callable_invoker_args::emit_tagged_scalar_ref_source(
        ctx.emitter, tag_reg, ref_cell_reg, &box_label, &ordinary_label,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(
                &format!("cmp {}, #{}", tag_reg, runtime_value_tag(&PhpType::Mixed))
            );                                                                  // check whether the ref-cell stores a boxed Mixed handle
            ctx.emitter.instruction(&format!("b.eq {}", mixed_cell_label));     // retain and forward boxed Mixed values without reboxing their pointer
            ctx.emitter.instruction(&format!("cmp {}, #1", tag_reg));           // check whether the referenced value is a string slot
            ctx.emitter.instruction(&format!("b.eq {}", string_hi_label));      // load string length only for string ref-cells
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(
                &format!("cmp {}, {}", tag_reg, runtime_value_tag(&PhpType::Mixed))
            );                                                                  // check whether the ref-cell stores a boxed Mixed handle
            ctx.emitter.instruction(&format!("je {}", mixed_cell_label));       // retain and forward boxed Mixed values without reboxing their pointer
            ctx.emitter.instruction(&format!("cmp {}, 1", tag_reg));            // check whether the referenced value is a string slot
            ctx.emitter.instruction(&format!("je {}", string_hi_label));        // load string length only for string ref-cells
        }
    }
    abi::emit_jump(ctx.emitter, &box_label);

    ctx.emitter.label(&string_hi_label);
    abi::emit_load_from_address(ctx.emitter, hi_reg, ref_cell_reg, 8);

    ctx.emitter.label(&box_label);
    emit_box_runtime_payload_as_mixed(ctx.emitter, tag_reg, lo_reg, hi_reg);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&mixed_cell_label);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, result_reg, lo_reg);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rsi, rdx");                                // adapt the unboxed high payload word to the boxing helper ABI
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");

    ctx.emitter.label(&done_label);
}

/// Branches when a loaded Mixed tag is an invoker ref-cell marker.
pub(super) fn emit_branch_if_invoker_ref_cell_tag(
    ctx: &mut FunctionContext<'_>,
    tag_reg: &str,
    label: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(
                &format!("cmp {}, #{}", tag_reg, INVOKER_ARG_REF_CELL_TAG)
            );                                                                  // check for a by-reference variadic marker
            ctx.emitter.instruction(&format!("b.eq {}", label));                // dereference marker slots instead of returning the marker
            ctx.emitter.instruction(&format!("cmp {}, #{}", tag_reg, ARRAY_GLOBAL_REF_CELL_TAG)); // check for an owning global-reference marker
            ctx.emitter.instruction(&format!("b.eq {}", label));                // both marker kinds expose the same referenced-cell layout
            ctx.emitter.instruction(&format!("cmp {}, #{}", tag_reg, ARRAY_LOCAL_REF_CELL_TAG)); // check for an owning local-reference marker
            ctx.emitter.instruction(&format!("b.eq {}", label));                // every marker kind exposes the same referenced-cell layout
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(
                &format!("cmp {}, {}", tag_reg, INVOKER_ARG_REF_CELL_TAG)
            );                                                                  // check for a by-reference variadic marker
            ctx.emitter.instruction(&format!("je {}", label));                  // dereference marker slots instead of returning the marker
            ctx.emitter.instruction(&format!("cmp {}, {}", tag_reg, ARRAY_GLOBAL_REF_CELL_TAG)); // check for an owning global-reference marker
            ctx.emitter.instruction(&format!("je {}", label));                  // both marker kinds expose the same referenced-cell layout
            ctx.emitter.instruction(&format!("cmp {}, {}", tag_reg, ARRAY_LOCAL_REF_CELL_TAG)); // check for an owning local-reference marker
            ctx.emitter.instruction(&format!("je {}", label));                  // every marker kind exposes the same referenced-cell layout
        }
    }
}

/// Publishes the raise site's `FILE`/`LINE` for the diagnostic that is about to be raised.
///
/// php appends ` in FILE on line N` to every displayed diagnostic and hands both to a
/// `set_error_handler()` callback, but the runtime warning helpers are SHARED code with no
/// source position of their own: `__rt_warn_undefined_array_key_int` is one symbol serving every
/// missing-key read in the program. The position therefore travels out of band, written here —
/// at the lowered site, which does know it — into three globals that the next flush in
/// `__rt_diag_warning` reads AND CLEARS. A raise site that does not call this leaves them zero
/// and its diagnostic reports no location, which is why the clear matters: an uninstrumented
/// site must not inherit an instrumented one's line.
///
/// Cheap where it sits: these are the cold miss paths, and the whole sequence is three stores.
/// Skipped entirely when no PHP dispatch function was compiled in, so a build that cannot have
/// an error handler keeps exactly the code it had.
///
/// The registers are chosen to survive the raise-site ABI: on AArch64 the value goes through
/// x10 and the symbol address through x9 (the warning helpers take their key in x0/x1/x2), and
/// on x86_64 through r10 with RIP-relative stores (the helpers take rax/rdi/rsi).
pub(super) fn emit_publish_diag_location(ctx: &mut FunctionContext<'_>) {
    if !ctx.module.required_runtime_features.diag_user_handler {
        return;
    }
    let Some(span) = ctx.current_instruction_span() else {
        return;
    };
    // A synthetic node carries a line far above any real one (`Span::SYNTHETIC_LINE_BASE`) and a
    // missing span degrades to 0; neither is a position php would print, so both report none.
    if span.line == 0 {
        return;
    }
    let Some(file) = diag_location_file(ctx) else {
        return;
    };
    let (file_label, file_len) = ctx.data.add_string(file.as_bytes());
    let value_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    let fragment_labels = crate::eval_aot::is_eir_fragment_function_name(&ctx.function.name)
        .then(|| (ctx.next_label("diag_static_file"), ctx.next_label("diag_file_done")));
    if let Some((static_file, file_done)) = &fragment_labels {
        // A literal eval fragment compiled ahead of time is shared by every `eval()` site with
        // the same text; php names the site that ran it, `FILE(LINE) : eval()'d code`, which
        // that site stored before the call. Outside such a call the host file stands.
        abi::emit_load_symbol_to_reg(ctx.emitter, value_reg, "_rt_eval_site_file", 0);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbz {value_reg}, {static_file}")); // no eval site published: name the host file
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("test {value_reg}, {value_reg}")); // was an eval site published by the caller?
                ctx.emitter.instruction(&format!("je {static_file}"));          // no eval site published: name the host file
            }
        }
        abi::emit_store_reg_to_symbol(ctx.emitter, value_reg, "_rt_diag_file_ptr", 0);
        abi::emit_load_symbol_to_reg(ctx.emitter, value_reg, "_rt_eval_site_file", 8);
        abi::emit_store_reg_to_symbol(ctx.emitter, value_reg, "_rt_diag_file_len", 0);
        abi::emit_jump(ctx.emitter, file_done);
        ctx.emitter.label(static_file);
    }
    abi::emit_symbol_address(ctx.emitter, value_reg, &file_label);
    abi::emit_store_reg_to_symbol(ctx.emitter, value_reg, "_rt_diag_file_ptr", 0);
    abi::emit_load_int_immediate(ctx.emitter, value_reg, file_len as i64);
    abi::emit_store_reg_to_symbol(ctx.emitter, value_reg, "_rt_diag_file_len", 0);
    if let Some((_, file_done)) = &fragment_labels {
        ctx.emitter.label(file_done);
    }
    abi::emit_load_int_immediate(ctx.emitter, value_reg, i64::from(span.source_line()));
    abi::emit_store_reg_to_symbol(ctx.emitter, value_reg, "_rt_diag_line", 0);
}

/// Returns the source file the currently lowered function came from.
///
/// A function the autoloader or an `include` contributed is recorded in
/// `declared_function_source_files`; top-level code and anything else falls back to the entry
/// script, which is the file `__FILE__` resolves to there.
fn diag_location_file(ctx: &FunctionContext<'_>) -> Option<String> {
    // The instruction's own span knows its file, which covers class methods and closures of an
    // included file (the function map lists plain functions only, under folded spellings).
    if let Some(file) = ctx.span_source_file(ctx.current_instruction_span()) {
        return Some(file.to_string());
    }
    if let Some(file) = ctx
        .module
        .declared_function_source_files
        .get(&ctx.function.name)
    {
        return Some(file.clone());
    }
    ctx.module
        .source_path
        .as_ref()
        .cloned()
}

/// Emits PHP's undefined integer array-key warning for the key in the result register.
fn emit_undefined_array_key_warning(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    emit_publish_diag_location(ctx);
    // The warning helper reads the offending key from the integer result register; publish
    // the source line without clobbering it.
    let key = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, key);
    super::core_builtins::publish_diagnostic_site(ctx, inst);
    abi::emit_pop_reg(ctx.emitter, key);
    abi::emit_call_label(ctx.emitter, "__rt_warn_undefined_array_key_int");
}

/// Emits PHP's warning for a direct array-offset read whose receiver is null.
pub(super) fn emit_array_offset_on_null_warning(ctx: &mut FunctionContext<'_>) {
    emit_publish_diag_location(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_warn_array_offset_on_null");
}

/// Publishes the source line, then emits the null-receiver array-offset warning.
///
/// The indexed read's hot path skips the diagnostic-site publication; only this cold warning
/// path reads the published file/line.
pub(super) fn emit_array_offset_on_null_warning_at(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) {
    super::core_builtins::publish_diagnostic_site(ctx, inst);
    emit_array_offset_on_null_warning(ctx);
}

/// Emits the null/miss fallback in the result shape expected by the array element type.
///
/// `miss_reads_as_null` is true for the *silent* read variants — the ones `??`, `isset()` and
/// `empty()` lower to — where the caller goes on to ask whether the read produced PHP null.
/// Only those get the float null marker; a warned read keeps materializing `0.0` so a plain
/// `$a[$missing]` in value position renders as it always has. See `emit_float_null_sentinel`.
pub(super) fn emit_array_get_null_fallback(
    ctx: &mut FunctionContext<'_>,
    elem_ty: &PhpType,
    miss_reads_as_null: bool,
) {
    match elem_ty {
        PhpType::TaggedScalar => {
            crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
        }
        PhpType::Float if miss_reads_as_null => {
            crate::codegen::sentinels::emit_float_null_sentinel(ctx.emitter);
        }
        PhpType::Float => match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("fmov d0, xzr");                        // materialize a stable zero float for an out-of-bounds array read
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("xorpd xmm0, xmm0");                    // materialize a stable zero float for an out-of-bounds array read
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
        // A missing pointer element reads as the null pointer word, which is PHP null there; a
        // missing buffer element reads as handle 0, which every buffer operation rejects.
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

/// Lowers an indexed-array append for AArch64 targets.
fn lower_array_push_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    let value_ty = ctx.value_php_type(value)?;
    let scalar_tag = scalar_slot_element_tag(elem_ty, &value_ty);
    if array_push_value_needs_mixed_unbox(elem_ty, &value_ty) {
        return lower_array_push_unboxed_mixed_aarch64(ctx, array, value, elem_ty);
    }
    if array_push_value_needs_mixed_box(elem_ty, &value_ty) {
        return lower_mixed_array_push_aarch64(ctx, array, value, &value_ty);
    }
    match value_ty {
        PhpType::TaggedScalar if elem_ty.codegen_repr() == PhpType::TaggedScalar => {
            lower_array_push_tagged_scalar_aarch64(ctx, array, value)?;
        }
        PhpType::Int if scalar_tag.is_none() => {
            ctx.load_value_to_reg(value, "x1")?;
            ctx.load_value_to_reg(array, "x0")?;
            emit_array_push_int_fast_path_aarch64(ctx);
        }
        PhpType::Int | PhpType::Bool | PhpType::Pointer(_) | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(value, "x1")?;
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
        }
        PhpType::TaggedScalar if elem_ty.codegen_repr() == PhpType::Int => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
            ctx.emitter.instruction("mov x1, x0");                              // pass the nullable integer payload after PHP null-to-zero coercion
            if scalar_tag.is_none() {
                ctx.load_value_to_reg(array, "x0")?;
                emit_array_push_int_fast_path_aarch64(ctx);
            } else {
                ctx.load_value_to_reg(array, "x9")?;
                ctx.emitter.instruction("mov x0, x9");                          // pass the indexed-array receiver to the append helper
                abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
            }
        }
        PhpType::Callable => {
            ctx.load_value_to_reg(value, "x0")?;
            abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
            ctx.emitter.instruction("mov x1, x0");                              // pass an array-owned callable descriptor to the append helper
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
            emit_callable_array_stamp_after_push(ctx);
        }
        PhpType::Float => {
            ctx.load_value_to_reg(value, "x1")?;
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
        }
        PhpType::Str => {
            ctx.load_string_value_to_regs(value, "x1", "x2")?;
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the string append helper
            let staged = super::ownership::stage_string_byte_view(ctx, value, "x1", "x2");
            abi::emit_call_label(ctx.emitter, "__rt_array_push_str");
            super::ownership::release_string_byte_stage(ctx, staged);
        }
        other if other.is_refcounted() => {
            ctx.load_value_to_reg(value, "x1")?;
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the refcounted append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_push for PHP type {:?}",
                other
            )));
        }
    }
    emit_scalar_slot_element_tag(ctx, scalar_tag);
    Ok(())
}

/// Restamps the header tag of an array whose elements share the raw 8-byte int slot.
///
/// `__rt_array_push_int` takes float and bool payloads too -- the slot is identical -- and
/// stamps `value_type` 0 on the first append to an empty array, which says "int". That is the
/// only element description a reader holding nothing but the array has, and float and bool do
/// not RENDER like an int: a double's bits would print as a huge integer and `false` would
/// print as `0` instead of the empty string. `implode()` reached through a `mixed`/union
/// operand is exactly such a reader (issues #689 and #640), as is zval packing.
///
/// A no-op for every other element type: string, refcounted and tagged-scalar appends already
/// stamp their own tag, and an int array wants the 0 the helper wrote.
fn emit_scalar_slot_element_tag(ctx: &mut FunctionContext<'_>, tag: Option<PhpType>) {
    let Some(tag) = tag else {
        return;
    };
    crate::codegen::emit_array_value_type_stamp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        &tag,
    );
}

/// Picks the element type an 8-byte-slot append should stamp, if any.
///
/// The ARRAY's element type decides, except when the checker still sees the array as empty:
/// `$a = []` appended inside a loop keeps its `array<never>` back-edge type at every push, so
/// there the value being written is the only description of the slot. A heterogeneous array is
/// not reachable here -- a `mixed` element type boxes instead of taking this path.
fn scalar_slot_element_tag(elem_ty: &PhpType, value_ty: &PhpType) -> Option<PhpType> {
    let from_array = elem_ty.codegen_repr();
    if matches!(from_array, PhpType::Float | PhpType::Bool | PhpType::Pointer(_)) {
        return Some(from_array);
    }
    if !matches!(from_array, PhpType::Never | PhpType::Void) {
        return None;
    }
    let from_value = value_ty.codegen_repr();
    matches!(from_value, PhpType::Float | PhpType::Bool | PhpType::Pointer(_)).then_some(from_value)
}

/// Appends one raw int inline when the receiver is unique, shaped and has spare capacity.
///
/// AArch64 input: `x0` = indexed-array receiver, `x1` = int payload. A null receiver, a shared
/// array, the first append into an empty array, a full array or any non-int value type falls
/// back to `__rt_array_push_int`, which owns COW, shape specialization and growth. On return
/// `x0` is the append result (the unchanged receiver on the fast path).
fn emit_array_push_int_fast_path_aarch64(ctx: &mut FunctionContext<'_>) {
    let slow = ctx.next_label("array_push_int_slow");
    let done = ctx.next_label("array_push_int_done");
    ctx.emitter.instruction(&format!("cbz x0, {slow}"));                        // null receivers need the allocating slow path
    ctx.emitter.instruction("ldr w9, [x0, #-12]");                              // load the indexed-array refcount
    ctx.emitter.instruction("cmp w9, #1");                                      // can this owner append without a COW split?
    ctx.emitter.instruction(&format!("b.hi {slow}"));                           // shared arrays still need ensure_unique
    ctx.emitter.instruction("ldr x9, [x0]");                                    // load the current logical length
    ctx.emitter.instruction(&format!("cbz x9, {slow}"));                        // the first append still specializes the empty-array shape
    ctx.emitter.instruction("ldr x10, [x0, #8]");                               // load the current capacity
    ctx.emitter.instruction("cmp x9, x10");                                     // is there room for one more scalar slot?
    ctx.emitter.instruction(&format!("b.hs {slow}"));                           // full arrays still need the growth path
    ctx.emitter.instruction("ldr x10, [x0, #-8]");                              // load the packed array metadata
    ctx.emitter.instruction("ubfx x10, x10, #8, #7");                           // isolate the value type from the COW flag
    ctx.emitter.instruction(&format!("cbnz x10, {slow}"));                      // only the int shape stores a raw word inline
    ctx.emitter.instruction("add x10, x0, #24");                                // compute the payload base
    ctx.emitter.instruction("str x1, [x10, x9, lsl #3]");                       // store the appended int in the next slot
    ctx.emitter.instruction("add x9, x9, #1");                                  // advance the logical length
    ctx.emitter.instruction("str x9, [x0]");                                    // publish the updated length
    ctx.emitter.instruction(&format!("b {done}"));                              // skip the slow helper after the inline append
    ctx.emitter.label(&slow);
    abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
    ctx.emitter.label(&done);
}

/// Appends one raw int inline when the receiver is unique, shaped and has spare capacity.
///
/// x86_64 input: `rdi` = indexed-array receiver, `rsi` = int payload. The slow helper keeps the
/// same null/shared/empty/full/non-int fallback contract as the AArch64 path.
fn emit_array_push_int_fast_path_x86_64(ctx: &mut FunctionContext<'_>) {
    let slow = ctx.next_label("array_push_int_slow");
    let done = ctx.next_label("array_push_int_done");
    ctx.emitter.instruction("test rdi, rdi");                                   // null receivers need the allocating slow path
    ctx.emitter.instruction(&format!("jz {slow}"));                             // route null storage to the helper
    ctx.emitter.instruction("mov r10d, DWORD PTR [rdi - 12]");                  // load the indexed-array refcount
    ctx.emitter.instruction("cmp r10d, 1");                                     // can this owner append without a COW split?
    ctx.emitter.instruction(&format!("ja {slow}"));                             // shared arrays still need ensure_unique
    ctx.emitter.instruction("mov r10, QWORD PTR [rdi]");                        // load the current logical length
    ctx.emitter.instruction("test r10, r10");                                   // is this the first append into an empty array?
    ctx.emitter.instruction(&format!("jz {slow}"));                             // the first append still specializes the empty-array shape
    ctx.emitter.instruction("mov r11, QWORD PTR [rdi + 8]");                    // load the current capacity
    ctx.emitter.instruction("cmp r10, r11");                                    // is there room for one more scalar slot?
    ctx.emitter.instruction(&format!("jae {slow}"));                            // full arrays still need the growth path
    ctx.emitter.instruction("mov r11, QWORD PTR [rdi - 8]");                    // load the packed array metadata
    ctx.emitter.instruction("shr r11, 8");                                      // move the value type into the low bits
    ctx.emitter.instruction("and r11d, 0x7f");                                  // ignore the persistent COW flag
    ctx.emitter.instruction(&format!("jnz {slow}"));                            // only the int shape stores a raw word inline
    ctx.emitter.instruction("mov QWORD PTR [rdi + 24 + r10 * 8], rsi");         // store the appended int in the next slot
    ctx.emitter.instruction("add r10, 1");                                      // advance the logical length
    ctx.emitter.instruction("mov QWORD PTR [rdi], r10");                        // publish the updated length
    ctx.emitter.instruction("mov rax, rdi");                                    // the append result is the unchanged receiver, as the slow helper returns it
    ctx.emitter.instruction(&format!("jmp {done}"));                            // skip the slow helper after the inline append
    ctx.emitter.label(&slow);
    abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
    ctx.emitter.label(&done);
}

/// Lowers an indexed-array append for x86_64 targets.
fn lower_array_push_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    let value_ty = ctx.value_php_type(value)?;
    let scalar_tag = scalar_slot_element_tag(elem_ty, &value_ty);
    if array_push_value_needs_mixed_unbox(elem_ty, &value_ty) {
        return lower_array_push_unboxed_mixed_x86_64(ctx, array, value, elem_ty);
    }
    if array_push_value_needs_mixed_box(elem_ty, &value_ty) {
        return lower_mixed_array_push_x86_64(ctx, array, value, &value_ty);
    }
    match value_ty {
        PhpType::TaggedScalar if elem_ty.codegen_repr() == PhpType::TaggedScalar => {
            lower_array_push_tagged_scalar_x86_64(ctx, array, value)?;
        }
        PhpType::Int if scalar_tag.is_none() => {
            ctx.load_value_to_reg(value, "rsi")?;
            ctx.load_value_to_reg(array, "rdi")?;
            emit_array_push_int_fast_path_x86_64(ctx);
        }
        PhpType::Int | PhpType::Bool | PhpType::Pointer(_) | PhpType::Buffer(_) => {
            ctx.load_value_to_reg(array, "r11")?;
            ctx.load_value_to_reg(value, "rsi")?;
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
        }
        PhpType::TaggedScalar if elem_ty.codegen_repr() == PhpType::Int => {
            ctx.load_value_to_result(value)?;
            crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
            ctx.emitter.instruction("mov rsi, rax");                            // pass the nullable integer payload after PHP null-to-zero coercion
            if scalar_tag.is_none() {
                ctx.load_value_to_reg(array, "rdi")?;
                emit_array_push_int_fast_path_x86_64(ctx);
            } else {
                ctx.load_value_to_reg(array, "r11")?;
                ctx.emitter.instruction("mov rdi, r11");                        // pass the indexed-array receiver to the append helper
                abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
            }
        }
        PhpType::Callable => {
            ctx.load_value_to_reg(value, "rax")?;
            abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
            ctx.emitter.instruction("mov rsi, rax");                            // pass an array-owned callable descriptor to the append helper
            ctx.load_value_to_reg(array, "r11")?;
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
            emit_callable_array_stamp_after_push(ctx);
        }
        PhpType::Float => {
            ctx.load_value_to_reg(array, "r11")?;
            ctx.load_value_to_reg(value, "rsi")?;
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
        }
        PhpType::Str => {
            ctx.load_value_to_reg(array, "r11")?;
            ctx.load_string_value_to_regs(value, "rsi", "rdx")?;
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the string append helper
            let staged = super::ownership::stage_string_byte_view(ctx, value, "rsi", "rdx");
            abi::emit_call_label(ctx.emitter, "__rt_array_push_str");
            super::ownership::release_string_byte_stage(ctx, staged);
        }
        other if other.is_refcounted() => {
            ctx.load_value_to_reg(array, "r11")?;
            ctx.load_value_to_reg(value, "rsi")?;
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the refcounted append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_push for PHP type {:?}",
                other
            )));
        }
    }
    emit_scalar_slot_element_tag(ctx, scalar_tag);
    Ok(())
}

/// Returns true when an append into a Mixed array must box a concrete value first.
fn array_push_value_needs_mixed_box(elem_ty: &PhpType, value_ty: &PhpType) -> bool {
    matches!(elem_ty.codegen_repr(), PhpType::Mixed)
        && !matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
}

/// Returns true when a boxed Mixed value should be unboxed before a typed append.
fn array_push_value_needs_mixed_unbox(elem_ty: &PhpType, value_ty: &PhpType) -> bool {
    !matches!(elem_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
}

/// Appends an inline tagged scalar into a 16-byte tagged-scalar indexed array on AArch64.
fn lower_array_push_tagged_scalar_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
) -> Result<()> {
    let check_label = ctx.next_label("array_push_tagged_check");
    let grow_label = ctx.next_label("array_push_tagged_grow");
    let done_label = ctx.next_label("array_push_tagged_done");
    ctx.load_value_to_result(value)?;
    ctx.emitter.instruction("sub sp, sp, #32");                                 // reserve spill slots for the tagged payload and mutable array pointer
    ctx.emitter.instruction("str x0, [sp, #0]");                                // save the tagged-scalar payload across uniqueness and growth calls
    ctx.emitter.instruction("str x1, [sp, #8]");                                // save the tagged-scalar runtime tag across uniqueness and growth calls
    ctx.load_value_to_reg(array, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    ctx.emitter.instruction("str x0, [sp, #16]");                               // preserve the unique indexed-array pointer across the capacity check
    ctx.emitter.instruction("ldr x9, [x0]");                                    // load length before first-write tagged-scalar shape specialization
    ctx.emitter.instruction(&format!("cbnz x9, {}", check_label));              // existing arrays already have their tagged-scalar shape fixed
    ctx.emitter.instruction("mov x10, #16");                                    // tagged-scalar slots store payload and runtime tag words
    ctx.emitter.instruction("str x10, [x0, #16]");                              // elem_size = 16 before growth can copy tagged-scalar slots
    emit_tagged_scalar_array_value_type_stamp(ctx, "x0");
    ctx.emitter.label(&check_label);
    ctx.emitter.instruction("ldr x0, [sp, #16]");                               // reload the current indexed-array pointer before checking capacity
    ctx.emitter.instruction("ldr x9, [x0]");                                    // load the current logical length
    ctx.emitter.instruction("ldr x10, [x0, #8]");                               // load the current capacity
    ctx.emitter.instruction("cmp x9, x10");                                     // is the tagged-scalar array already full?
    ctx.emitter.instruction(&format!("b.ge {}", grow_label));                   // grow before writing when the append would exceed capacity
    ctx.emitter.instruction("lsl x10, x9, #4");                                 // convert length to a byte offset for 16-byte tagged-scalar slots
    ctx.emitter.instruction("add x10, x0, x10");                                // move to the selected append slot base
    ctx.emitter.instruction("add x10, x10, #24");                               // skip the indexed-array header before storing the slot
    ctx.emitter.instruction("ldr x11, [sp, #0]");                               // reload the tagged-scalar payload for the appended slot
    ctx.emitter.instruction("ldr x12, [sp, #8]");                               // reload the tagged-scalar runtime tag for the appended slot
    ctx.emitter.instruction("str x11, [x10]");                                  // store the tagged-scalar payload word in the append slot
    ctx.emitter.instruction("str x12, [x10, #8]");                              // store the tagged-scalar runtime tag word in the append slot
    ctx.emitter.instruction("add x9, x9, #1");                                  // advance the indexed-array logical length
    ctx.emitter.instruction("str x9, [x0]");                                    // publish the updated logical length
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip the growth path after storing the tagged-scalar slot
    ctx.emitter.label(&grow_label);
    ctx.emitter.instruction("ldr x0, [sp, #16]");                               // reload the unique indexed-array pointer for growth
    abi::emit_call_label(ctx.emitter, "__rt_array_grow");
    ctx.emitter.instruction("str x0, [sp, #16]");                               // preserve the grown indexed-array pointer before retrying the append
    ctx.emitter.instruction(&format!("b {}", check_label));                     // retry the capacity check against the grown storage
    ctx.emitter.label(&done_label);
    ctx.emitter.instruction("add sp, sp, #32");                                 // release tagged-scalar append spill slots
    Ok(())
}

/// Appends an inline tagged scalar into a 16-byte tagged-scalar indexed array on x86_64.
fn lower_array_push_tagged_scalar_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
) -> Result<()> {
    let check_label = ctx.next_label("array_push_tagged_check");
    let grow_label = ctx.next_label("array_push_tagged_grow");
    let done_label = ctx.next_label("array_push_tagged_done");
    ctx.load_value_to_result(value)?;
    ctx.emitter.instruction("sub rsp, 32");                                     // reserve spill slots for the tagged payload and mutable array pointer
    ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                        // save the tagged-scalar payload across uniqueness and growth calls
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                    // save the tagged-scalar runtime tag across uniqueness and growth calls
    ctx.load_value_to_reg(array, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");                   // preserve the unique indexed-array pointer across the capacity check
    ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                        // load length before first-write tagged-scalar shape specialization
    ctx.emitter.instruction("test r10, r10");                                   // is this the first append into a tagged-scalar array?
    ctx.emitter.instruction(&format!("jnz {}", check_label));                   // existing arrays already have their tagged-scalar shape fixed
    ctx.emitter.instruction("mov QWORD PTR [rax + 16], 16");                    // elem_size = 16 before growth can copy tagged-scalar slots
    emit_tagged_scalar_array_value_type_stamp(ctx, "rax");
    ctx.emitter.label(&check_label);
    ctx.emitter.instruction("mov rax, QWORD PTR [rsp + 16]");                   // reload the current indexed-array pointer before checking capacity
    ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                        // load the current logical length
    ctx.emitter.instruction("mov r11, QWORD PTR [rax + 8]");                    // load the current capacity
    ctx.emitter.instruction("cmp r10, r11");                                    // is the tagged-scalar array already full?
    ctx.emitter.instruction(&format!("jae {}", grow_label));                    // grow before writing when the append would exceed capacity
    ctx.emitter.instruction("mov rcx, r10");                                    // copy the logical length before scaling it into a byte offset
    ctx.emitter.instruction("shl rcx, 4");                                      // convert length to a byte offset for 16-byte tagged-scalar slots
    ctx.emitter.instruction("lea rcx, [rax + rcx + 24]");                       // compute the address of the next tagged-scalar append slot
    ctx.emitter.instruction("mov r8, QWORD PTR [rsp]");                         // reload the tagged-scalar payload for the appended slot
    ctx.emitter.instruction("mov r9, QWORD PTR [rsp + 8]");                     // reload the tagged-scalar runtime tag for the appended slot
    ctx.emitter.instruction("mov QWORD PTR [rcx], r8");                         // store the tagged-scalar payload word in the append slot
    ctx.emitter.instruction("mov QWORD PTR [rcx + 8], r9");                     // store the tagged-scalar runtime tag word in the append slot
    ctx.emitter.instruction("add r10, 1");                                      // advance the indexed-array logical length
    ctx.emitter.instruction("mov QWORD PTR [rax], r10");                        // publish the updated logical length
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip the growth path after storing the tagged-scalar slot
    ctx.emitter.label(&grow_label);
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the unique indexed-array pointer to the growth helper
    abi::emit_call_label(ctx.emitter, "__rt_array_grow");
    ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax");                   // preserve the grown indexed-array pointer before retrying the append
    ctx.emitter.instruction(&format!("jmp {}", check_label));                   // retry the capacity check against the grown storage
    ctx.emitter.label(&done_label);
    ctx.emitter.instruction("add rsp, 32");                                     // release tagged-scalar append spill slots
    Ok(())
}

/// Appends an unboxed Mixed payload into a typed indexed array on AArch64.
fn lower_array_push_unboxed_mixed_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    ctx.load_value_to_reg(value, "x0")?;
    let unbox_label = if matches!(elem_ty.codegen_repr(), PhpType::Buffer(_)) { "__rt_mixed_unbox_lenient" } else { "__rt_mixed_unbox" }; // a buffer element is a handle in a tag-15 box
    abi::emit_call_label(ctx.emitter, unbox_label);
    match elem_ty.codegen_repr() {
        PhpType::Callable => {
            // The box keeps its descriptor; the array slot takes a reference of its own.
            abi::emit_push_reg(ctx.emitter, "x1");
            ctx.emitter.instruction("mov x0, x1");                              // retain the unboxed callable descriptor for the array slot
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            abi::emit_pop_reg(ctx.emitter, "x11");
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x1, x11");                             // pass the retained descriptor to the append helper
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
            emit_callable_array_stamp_after_push(ctx);
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter.instruction("mov x11, x1");                             // keep the unboxed scalar payload while loading the array receiver
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x1, x11");                             // pass the unboxed scalar payload to the append helper
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
        }
        PhpType::Str => {
            ctx.emitter.instruction("mov x11, x1");                             // keep the unboxed string pointer while loading the array receiver
            ctx.emitter.instruction("mov x12, x2");                             // keep the unboxed string length while loading the array receiver
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x1, x11");                             // pass the unboxed string pointer to the string append helper
            ctx.emitter.instruction("mov x2, x12");                             // pass the unboxed string length to the string append helper
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the string append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_str");
        }
        other if other.is_refcounted() => {
            ctx.emitter.instruction("mov x11, x1");                             // keep the unboxed heap payload while loading the array receiver
            ctx.load_value_to_reg(array, "x9")?;
            ctx.emitter.instruction("mov x1, x11");                             // pass the unboxed heap payload to the append helper
            ctx.emitter.instruction("mov x0, x9");                              // pass the indexed-array receiver to the refcounted append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_push unboxed Mixed into PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Appends an unboxed Mixed payload into a typed indexed array on x86_64 targets.
fn lower_array_push_unboxed_mixed_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    elem_ty: &PhpType,
) -> Result<()> {
    ctx.load_value_to_reg(value, "rax")?;
    let unbox_label = if matches!(elem_ty.codegen_repr(), PhpType::Buffer(_)) { "__rt_mixed_unbox_lenient" } else { "__rt_mixed_unbox" }; // a buffer element is a handle in a tag-15 box
    abi::emit_call_label(ctx.emitter, unbox_label);
    match elem_ty.codegen_repr() {
        PhpType::Callable => {
            // The box keeps its descriptor; the array slot takes a reference of its own.
            abi::emit_push_reg(ctx.emitter, "rdi");
            ctx.emitter.instruction("mov rax, rdi");                            // retain the unboxed callable descriptor for the array slot
            abi::emit_call_label(ctx.emitter, "__rt_incref");
            abi::emit_pop_reg(ctx.emitter, "r10");
            ctx.load_value_to_reg(array, "r11")?;
            ctx.emitter.instruction("mov rsi, r10");                            // pass the retained descriptor to the append helper
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
            emit_callable_array_stamp_after_push(ctx);
        }
        PhpType::Int
        | PhpType::Bool
        | PhpType::Float
        | PhpType::Pointer(_)
        | PhpType::Buffer(_) => {
            ctx.emitter.instruction("mov r10, rdi");                            // keep the unboxed scalar payload while loading the array receiver
            ctx.load_value_to_reg(array, "r11")?;
            ctx.emitter.instruction("mov rsi, r10");                            // pass the unboxed scalar payload to the append helper
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_int");
        }
        PhpType::Str => {
            ctx.emitter.instruction("mov r10, rdi");                            // keep the unboxed string pointer while loading the array receiver
            ctx.emitter.instruction("mov r9, rdx");                             // keep the unboxed string length while loading the array receiver
            ctx.load_value_to_reg(array, "r11")?;
            ctx.emitter.instruction("mov rsi, r10");                            // pass the unboxed string pointer to the string append helper
            ctx.emitter.instruction("mov rdx, r9");                             // pass the unboxed string length to the string append helper
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the string append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_str");
        }
        other if other.is_refcounted() => {
            ctx.emitter.instruction("mov r10, rdi");                            // keep the unboxed heap payload while loading the array receiver
            ctx.load_value_to_reg(array, "r11")?;
            ctx.emitter.instruction("mov rsi, r10");                            // pass the unboxed heap payload to the append helper
            ctx.emitter.instruction("mov rdi, r11");                            // pass the indexed-array receiver to the refcounted append helper
            abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_push unboxed Mixed into PHP type {:?}",
                other
            )));
        }
    }
    Ok(())
}

/// Materializes the appended value as an owned boxed Mixed cell.
pub(super) fn prepare_boxed_mixed_value_for_container(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    let value_ty = ctx.value_php_type(value)?.codegen_repr();
    if matches!(value_ty, PhpType::Mixed | PhpType::Union(_)) {
        ctx.load_value_to_result(value)?;
        abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
    } else {
        box_value_for_mixed_container(ctx, value, &value_ty)?;
    }
    Ok(())
}

/// Boxes a concrete AArch64 value and appends the owned Mixed cell to a Mixed array.
fn lower_mixed_array_push_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    box_value_for_mixed_container(ctx, value, value_ty)?;
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.load_value_to_reg(array, "x9")?;
    ctx.emitter.instruction("mov x1, x0");                                      // pass the boxed Mixed payload to the refcounted append helper
    ctx.emitter.instruction("mov x0, x9");                                      // pass the indexed-array receiver to the refcounted append helper
    abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
    emit_release_pushed_refcounted_temp_after_array_push(ctx.emitter, &PhpType::Mixed);
    Ok(())
}

/// Boxes a concrete x86_64 value and appends the owned Mixed cell to a Mixed array.
fn lower_mixed_array_push_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    box_value_for_mixed_container(ctx, value, value_ty)?;
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.load_value_to_reg(array, "r11")?;
    ctx.emitter.instruction("mov rsi, rax");                                    // pass the boxed Mixed payload to the refcounted append helper
    ctx.emitter.instruction("mov rdi, r11");                                    // pass the indexed-array receiver to the refcounted append helper
    abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
    emit_release_pushed_refcounted_temp_after_array_push(ctx.emitter, &PhpType::Mixed);
    Ok(())
}

/// Boxes or retains a value, then stores it into a Mixed indexed array on AArch64.
fn lower_mixed_array_set_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    let value_ty = value_ty.codegen_repr();
    let fresh_boxed_value = !matches!(value_ty, PhpType::Mixed | PhpType::Union(_));
    if fresh_boxed_value {
        box_value_for_mixed_container(ctx, value, &value_ty)?;
    } else {
        ctx.load_value_to_result(value)?;
        abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
    }
    abi::emit_push_reg(ctx.emitter, "x0");
    ctx.load_value_to_reg(array, "x0")?;
    ctx.load_value_to_reg(index, "x1")?;
    abi::emit_pop_reg(ctx.emitter, "x2");
    emit_mixed_array_set_ref_marker_writeback_aarch64(ctx, !fresh_boxed_value);
    Ok(())
}

/// Boxes or retains a value, then stores it into a Mixed indexed array on x86_64.
fn lower_mixed_array_set_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    let value_ty = value_ty.codegen_repr();
    let fresh_boxed_value = !matches!(value_ty, PhpType::Mixed | PhpType::Union(_));
    if fresh_boxed_value {
        box_value_for_mixed_container(ctx, value, &value_ty)?;
    } else {
        ctx.load_value_to_result(value)?;
        abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
    }
    abi::emit_push_reg(ctx.emitter, "rax");
    ctx.load_value_to_reg(array, "rdi")?;
    ctx.load_value_to_reg(index, "rsi")?;
    abi::emit_pop_reg(ctx.emitter, "rdx");
    emit_mixed_array_set_ref_marker_writeback_x86_64(ctx, !fresh_boxed_value);
    Ok(())
}

/// Stores a boxed-Mixed value through an invoker ref-cell marker on AArch64.
///
/// Only the borrowed invoker (11) and request-global (12) markers are written here. A local
/// reference marker (13) goes to `__rt_array_set_mixed`, whose `__rt_ref_marker_store` also
/// releases the box the reference held -- this inline transfer overwrote it and leaked it.
///
/// `retained_value` says the value is a Mixed operand retained for this write rather than a
/// box made here. A by-reference variadic slot holds a marker, and the marker paths below
/// consume a fresh, unshared box: they free its wrapper or hand it to the caller's cell. A
/// retained operand used to bypass this check entirely and overwrite the marker, so
/// `$rest[0] = f()` with a `mixed` result never reached the caller's variable. It is detached
/// into a fresh box first, only once a marker is found, so ordinary writes keep sharing it.
fn emit_mixed_array_set_ref_marker_writeback_aarch64(
    ctx: &mut FunctionContext<'_>,
    retained_value: bool,
) {
    let runtime_label = ctx.next_label("mixed_array_set_runtime");
    let marker_label = ctx.next_label("mixed_array_set_ref_marker");
    let mixed_cell_label = ctx.next_label("mixed_array_set_ref_mixed_cell");
    let done_label = ctx.next_label("mixed_array_set_done");
    let tagged_label = ctx.next_label("mixed_array_set_ref_tagged_scalar");
    let published_label = ctx.next_label("mixed_array_set_ref_raw_published");

    ctx.emitter.instruction("cmp x1, #0");                                      // reject negative indexes before checking for by-reference markers
    ctx.emitter.instruction(&format!("b.lt {}", runtime_label));                // let the runtime setter drop ignored negative-index writes
    ctx.emitter.instruction("ldr x9, [x0]");                                    // load the current logical length of the indexed array
    ctx.emitter.instruction("cmp x1, x9");                                      // only existing slots can hold by-reference marker cells
    ctx.emitter.instruction(&format!("b.hs {}", runtime_label));                // delegate appends and gap writes to the runtime setter
    ctx.emitter.instruction("ldr x12, [x0, #-8]");                              // load the container's packed element runtime tag
    ctx.emitter.instruction("ubfx x12, x12, #8, #7");                           // isolate the indexed-array element tag
    ctx.emitter.instruction(&format!("cmp x12, #{}", runtime_value_tag(&PhpType::Mixed))); // only boxed-Mixed slots can contain reference markers
    ctx.emitter.instruction(&format!("b.ne {}", runtime_label));                // raw scalar or heap payloads use the ordinary setter
    ctx.emitter.instruction("add x10, x0, #24");                                // compute the boxed-Mixed payload base for indexed slots
    ctx.emitter.instruction("ldr x11, [x10, x1, lsl #3]");                      // load the existing boxed Mixed slot
    ctx.emitter.instruction(&format!("cbz x11, {}", runtime_label));            // null gap slots are ordinary array writes
    abi::emit_symbol_address(ctx.emitter, "x12", "_heap_buf");
    ctx.emitter.instruction("cmp x11, x12");                                    // reject raw scalar payloads below the managed heap
    ctx.emitter.instruction(&format!("b.lo {}", runtime_label));                // only heap cells can carry reference-marker tags
    abi::emit_symbol_address(ctx.emitter, "x13", "_heap_off");
    ctx.emitter.instruction("ldr x13, [x13]");                                  // load the live managed-heap extent
    ctx.emitter.instruction("add x13, x12, x13");                               // compute the first address beyond the live heap
    ctx.emitter.instruction("cmp x11, x13");                                    // reject static, foreign, or stale payload pointers
    ctx.emitter.instruction(&format!("b.hs {}", runtime_label));                // delegate non-heap payload replacement to the runtime setter
    ctx.emitter.instruction("ldr x12, [x11]");                                  // load the existing Mixed tag for marker detection
    ctx.emitter.instruction(&format!("cmp x12, #{}", INVOKER_ARG_REF_CELL_TAG)); // check whether the slot aliases caller storage
    ctx.emitter.instruction(&format!("b.eq {}", marker_label));                 // borrowed invoker markers use the shared write-through path
    ctx.emitter.instruction(&format!("cmp x12, #{}", ARRAY_GLOBAL_REF_CELL_TAG)); // check whether the slot owns a global reference cell
    ctx.emitter.instruction(&format!("b.ne {}", runtime_label));                // local reference markers and ordinary boxes go to the runtime setter
    ctx.emitter.label(&marker_label);
    if retained_value {
        ctx.emitter.instruction("stp x0, x11, [sp, #-16]!");                    // preserve the array result and the marker across the detach
        ctx.emitter.instruction("str x2, [sp, #-16]!");                         // preserve the retained Mixed operand
        ctx.emitter.instruction("mov x0, x2");                                  // detach the retained operand into a fresh unshared box
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
        ctx.emitter.instruction("ldr x12, [sp]");                               // reload the retained operand
        ctx.emitter.instruction("str x0, [sp]");                                // keep the fresh box for the marker write
        ctx.emitter.instruction("mov x0, x12");                                 // drop the reference this write retained
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        ctx.emitter.instruction("ldr x2, [sp], #16");                           // the fresh box is the value the marker paths consume
        ctx.emitter.instruction("ldp x0, x11, [sp], #16");                      // restore the array result and the marker
    }
    ctx.emitter.instruction("ldr x12, [x11, #16]");                             // load the source runtime tag carried by the by-reference marker
    ctx.emitter.instruction("ldr x10, [x11, #8]");                              // load the caller ref-cell address from the marker payload
    ctx.emitter
        .instruction(
        &format!("cmp x12, #{}", runtime_value_tag(&PhpType::Mixed))
    );                                                                          // check whether the caller ref-cell stores a boxed Mixed handle
    ctx.emitter.instruction(&format!("b.eq {}", mixed_cell_label));             // transfer boxed Mixed replacements as handles rather than payload words
    ctx.emitter.instruction(&format!("cmp x12, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // source shape12 stores an inline nullable integer
    ctx.emitter.instruction(&format!("b.eq {tagged_label}"));                   // write the replacement PHP tag into its second word
    // Release the concrete occupant this write replaces. The caller ref-cell holds a raw
    // pointer for an array, hash, object or string, and overwriting it orphans that occupant.
    // `__rt_decref_any` validates the pointer against the managed heap window, so a `.rodata`
    // string the ownership analysis must not free is skipped; a scalar source tag carries no
    // pointer and is left alone. A callable source tag (10) is heap-backed but is not released
    // here: the eval bridge cannot stage a concrete callable ref-cell today.
    let release_occupant = ctx.next_label("ref_marker_release_occupant");
    let keep_occupant = ctx.next_label("ref_marker_keep_occupant");
    for tag in [1u8, 4, 5, 6] {
        ctx.emitter.instruction(&format!("cmp x12, #{}", tag));                 // heap-backed concrete occupant?
        ctx.emitter.instruction(&format!("b.eq {}", release_occupant));         // release it before the overwrite
    }
    ctx.emitter.instruction(&format!("b {}", keep_occupant));                   // a scalar word has no occupant to release
    ctx.emitter.label(&release_occupant);
    ctx.emitter.instruction("stp x0, x10, [sp, #-16]!");                        // preserve the array result and ref-cell address
    ctx.emitter.instruction("str x2, [sp, #-16]!");                             // preserve the fresh wrapper across the release
    ctx.emitter.instruction("ldr x0, [x10]");                                   // the old occupant pointer
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    ctx.emitter.instruction("ldr x2, [sp], #16");                               // restore the fresh wrapper
    ctx.emitter.instruction("ldp x0, x10, [sp], #16");                          // restore the array result and ref-cell address
    ctx.emitter.label(&keep_occupant);
    ctx.emitter.instruction("ldr x12, [x2, #8]");                               // load the replacement Mixed low payload word
    ctx.emitter.instruction("str x12, [x10]");                                  // write the replacement low word through the caller ref-cell
    ctx.emitter.instruction("ldr x12, [x2, #16]");                              // load the replacement Mixed high payload word
    ctx.emitter.instruction("str x12, [x10, #8]");                              // write the replacement high word through the caller ref-cell
    ctx.emitter.instruction(&format!("b {published_label}"));                   // ordinary raw pairs already published their high word
    ctx.emitter.label(&tagged_label);
    let scalar_valid = ctx.next_label("mixed_array_set_ref_tagged_valid");
    let scalar_invalid = ctx.next_label("mixed_array_set_ref_tagged_invalid");
    ctx.emitter.instruction("ldr x12, [x2]");                                   // validate the actual PHP tag before touching caller storage
    crate::codegen_support::callable_invoker_args::emit_tagged_scalar_ref_assignment_guard(
        ctx.emitter, "x12", &scalar_valid, &scalar_invalid,
    );
    ctx.emitter.label(&scalar_invalid);
    crate::codegen_support::callable_invoker_args::emit_tagged_scalar_ref_assignment_pending_error(ctx.emitter, "x2");
    abi::emit_call_label(ctx.emitter, "__rt_throw_current");
    ctx.emitter.label(&scalar_valid);
    ctx.emitter.instruction("ldr x12, [x2, #8]");                               // load the replacement nullable-integer payload
    ctx.emitter.instruction("str x12, [x10]");                                  // publish the new scalar payload
    ctx.emitter.instruction("ldr x12, [x2]");                                   // load the replacement PHP tag instead of its unused high payload
    ctx.emitter.instruction("str x12, [x10, #8]");                              // preserve null versus integer zero in the tagged slot
    ctx.emitter.label(&published_label);
    ctx.emitter.instruction("str x0, [sp, #-16]!");                             // preserve the array result while freeing only the Mixed wrapper
    ctx.emitter.instruction("mov x0, x2");                                      // pass the consumed fresh Mixed wrapper to heap_free
    abi::emit_call_label(ctx.emitter, "__rt_heap_free");
    ctx.emitter.instruction("ldr x0, [sp], #16");                               // restore the array pointer as the ArraySet result
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip the runtime setter after marker write-through

    ctx.emitter.label(&mixed_cell_label);
    let payload = ctx.next_label("mixed_array_set_ref_phpref_payload");
    crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
        ctx.emitter, "x10", "x12", "x13", &payload,
    );
    // The cell is the caller variable's storage and OWNS the box it holds, so overwriting it
    // has to release the old one exactly as `__rt_array_set_mixed` does for an ordinary slot.
    // Without this the caller's previous box — and the payload it pins — is orphaned at
    // refcount 1 on every write-back, which is the leak reported in issue #1062.
    //
    // Safe to release AFTER the store and not before: this whole emitter runs only when the
    // incoming value was freshly boxed here (`fresh_boxed_value`), so the handle in `x2` is a
    // refcount-1 cell allocated at this store and can never be the occupant being released,
    // not even for `$items[0] = $items[0]`.
    ctx.emitter.instruction("ldr x11, [x10]");                                  // load the boxed Mixed the caller ref-cell currently owns
    ctx.emitter.instruction("str x2, [x10]");                                   // transfer the fresh boxed Mixed handle into the caller ref-cell
    ctx.emitter.instruction("str x0, [sp, #-16]!");                             // preserve the array result across the replaced-box release
    ctx.emitter.instruction("mov x0, x11");                                     // pass the replaced boxed Mixed to the release helper
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    ctx.emitter.instruction("ldr x0, [sp], #16");                               // restore the array pointer as the ArraySet result
    ctx.emitter.instruction(&format!("b {}", done_label));                      // skip the runtime setter after handle transfer

    ctx.emitter.label(&runtime_label);
    abi::emit_call_label(ctx.emitter, "__rt_array_set_mixed");
    ctx.emitter.label(&done_label);
}

/// Stores a fresh boxed-Mixed value through an invoker ref-cell marker on x86_64.
fn emit_mixed_array_set_ref_marker_writeback_x86_64(
    ctx: &mut FunctionContext<'_>,
    retained_value: bool,
) {
    let runtime_label = ctx.next_label("mixed_array_set_runtime");
    let marker_label = ctx.next_label("mixed_array_set_ref_marker");
    let mixed_cell_label = ctx.next_label("mixed_array_set_ref_mixed_cell");
    let done_label = ctx.next_label("mixed_array_set_done");
    let tagged_label = ctx.next_label("mixed_array_set_ref_tagged_scalar");
    let published_label = ctx.next_label("mixed_array_set_ref_raw_published");

    ctx.emitter.instruction("cmp rsi, 0");                                      // reject negative indexes before checking for by-reference markers
    ctx.emitter.instruction(&format!("jl {}", runtime_label));                  // let the runtime setter drop ignored negative-index writes
    ctx.emitter.instruction("mov r9, QWORD PTR [rdi]");                         // load the current logical length of the indexed array
    ctx.emitter.instruction("cmp rsi, r9");                                     // only existing slots can hold by-reference marker cells
    ctx.emitter.instruction(&format!("jae {}", runtime_label));                 // delegate appends and gap writes to the runtime setter
    ctx.emitter.instruction("mov r11, QWORD PTR [rdi - 8]");                    // load the container's packed element runtime tag
    ctx.emitter.instruction("shr r11, 8");                                      // move the indexed-array element tag into the low bits
    ctx.emitter.instruction("and r11, 0x7f");                                   // isolate the seven-bit runtime value tag
    ctx.emitter.instruction(&format!("cmp r11, {}", runtime_value_tag(&PhpType::Mixed))); // only boxed-Mixed slots can contain reference markers
    ctx.emitter.instruction(&format!("jne {}", runtime_label));                 // raw scalar or heap payloads use the ordinary setter
    ctx.emitter.instruction("mov r10, QWORD PTR [rdi + 24 + rsi * 8]");         // load the existing boxed Mixed slot
    ctx.emitter.instruction("test r10, r10");                                   // check whether the existing slot is a null gap
    ctx.emitter.instruction(&format!("jz {}", runtime_label));                  // null gap slots are ordinary array writes
    abi::emit_symbol_address(ctx.emitter, "r11", "_heap_buf");
    ctx.emitter.instruction("cmp r10, r11");                                    // reject raw scalar payloads below the managed heap
    ctx.emitter.instruction(&format!("jb {}", runtime_label));                  // only heap cells can carry reference-marker tags
    abi::emit_symbol_address(ctx.emitter, "r8", "_heap_off");
    ctx.emitter.instruction("mov r8, QWORD PTR [r8]");                          // load the live managed-heap extent
    ctx.emitter.instruction("add r8, r11");                                     // compute the first address beyond the live heap
    ctx.emitter.instruction("cmp r10, r8");                                     // reject static, foreign, or stale payload pointers
    ctx.emitter.instruction(&format!("jae {}", runtime_label));                 // delegate non-heap payload replacement to the runtime setter
    ctx.emitter.instruction("mov r11, QWORD PTR [r10]");                        // load the existing Mixed tag for marker detection
    ctx.emitter.instruction(&format!("cmp r11, {}", INVOKER_ARG_REF_CELL_TAG)); // check whether the slot aliases caller storage
    ctx.emitter.instruction(&format!("je {}", marker_label));                   // borrowed invoker markers use the shared write-through path
    ctx.emitter.instruction(&format!("cmp r11, {}", ARRAY_GLOBAL_REF_CELL_TAG)); // check whether the slot owns a global reference cell
    ctx.emitter.instruction(&format!("jne {}", runtime_label));                 // local reference markers and ordinary boxes go to the runtime setter
    ctx.emitter.label(&marker_label);
    if retained_value {
        abi::emit_push_reg(ctx.emitter, "rdi");
        abi::emit_push_reg(ctx.emitter, "r10");
        abi::emit_push_reg(ctx.emitter, "rdx");
        ctx.emitter.instruction("mov rax, rdx");                                // detach the retained operand into a fresh unshared box
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
        ctx.emitter.instruction("mov r11, QWORD PTR [rsp]");                    // reload the retained operand
        ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                    // keep the fresh box for the marker write
        ctx.emitter.instruction("mov rax, r11");                                // drop the reference this write retained
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_pop_reg(ctx.emitter, "rdx");
        abi::emit_pop_reg(ctx.emitter, "r10");
        abi::emit_pop_reg(ctx.emitter, "rdi");
    }
    ctx.emitter.instruction("mov r11, QWORD PTR [r10 + 16]");                   // load the source runtime tag carried by the by-reference marker
    ctx.emitter.instruction("mov r10, QWORD PTR [r10 + 8]");                    // load the caller ref-cell address from the marker payload
    ctx.emitter
        .instruction(
        &format!("cmp r11, {}", runtime_value_tag(&PhpType::Mixed))
    );                                                                          // check whether the caller ref-cell stores a boxed Mixed handle
    ctx.emitter.instruction(&format!("je {}", mixed_cell_label));               // transfer boxed Mixed replacements as handles rather than payload words
    ctx.emitter.instruction(&format!("cmp r11, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // source shape12 stores an inline nullable integer
    ctx.emitter.instruction(&format!("je {tagged_label}"));                     // write the replacement PHP tag into its second word
    // See the AArch64 arm: release the replaced concrete occupant, range-checked so a
    // `.rodata` string the ownership analysis must not free is skipped.
    let release_occupant = ctx.next_label("ref_marker_release_occupant");
    let keep_occupant = ctx.next_label("ref_marker_keep_occupant");
    for tag in [1u8, 4, 5, 6] {
        ctx.emitter.instruction(&format!("cmp r11, {}", tag));                  // heap-backed concrete occupant?
        ctx.emitter.instruction(&format!("je {}", release_occupant));           // release it before the overwrite
    }
    ctx.emitter.instruction(&format!("jmp {}", keep_occupant));                 // a scalar word has no occupant to release
    ctx.emitter.label(&release_occupant);
    ctx.emitter.instruction("sub rsp, 32");                                     // reserve an aligned spill for the result, ref-cell and wrapper
    ctx.emitter.instruction("mov QWORD PTR [rsp], rdi");                        // preserve the array result
    ctx.emitter.instruction("mov QWORD PTR [rsp + 8], r10");                    // preserve the ref-cell address
    ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                   // preserve the fresh wrapper
    ctx.emitter.instruction("mov rax, QWORD PTR [r10]");                        // the old occupant pointer
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                        // restore the array result
    ctx.emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                    // restore the ref-cell address
    ctx.emitter.instruction("mov rdx, QWORD PTR [rsp + 16]");                   // restore the fresh wrapper
    ctx.emitter.instruction("add rsp, 32");                                     // release the aligned spill
    ctx.emitter.label(&keep_occupant);
    ctx.emitter.instruction("mov r11, QWORD PTR [rdx + 8]");                    // load the replacement Mixed low payload word
    ctx.emitter.instruction("mov QWORD PTR [r10], r11");                        // write the replacement low word through the caller ref-cell
    ctx.emitter.instruction("mov r11, QWORD PTR [rdx + 16]");                   // load the replacement Mixed high payload word
    ctx.emitter.instruction("mov QWORD PTR [r10 + 8], r11");                    // write the replacement high word through the caller ref-cell
    ctx.emitter.instruction(&format!("jmp {published_label}"));                 // ordinary raw pairs already published their high word
    ctx.emitter.label(&tagged_label);
    let scalar_valid = ctx.next_label("mixed_array_set_ref_tagged_valid");
    let scalar_invalid = ctx.next_label("mixed_array_set_ref_tagged_invalid");
    ctx.emitter.instruction("mov r11, QWORD PTR [rdx]");                        // validate the actual PHP tag before touching caller storage
    crate::codegen_support::callable_invoker_args::emit_tagged_scalar_ref_assignment_guard(
        ctx.emitter, "r11", &scalar_valid, &scalar_invalid,
    );
    ctx.emitter.label(&scalar_invalid);
    crate::codegen_support::callable_invoker_args::emit_tagged_scalar_ref_assignment_pending_error(ctx.emitter, "rdx");
    abi::emit_call_label(ctx.emitter, "__rt_throw_current");
    ctx.emitter.label(&scalar_valid);
    ctx.emitter.instruction("mov r11, QWORD PTR [rdx + 8]");                    // load the replacement nullable-integer payload
    ctx.emitter.instruction("mov QWORD PTR [r10], r11");                        // publish the new scalar payload
    ctx.emitter.instruction("mov r11, QWORD PTR [rdx]");                        // load the replacement PHP tag instead of its unused high payload
    ctx.emitter.instruction("mov QWORD PTR [r10 + 8], r11");                    // preserve null versus integer zero in the tagged slot
    ctx.emitter.label(&published_label);
    abi::emit_push_reg(ctx.emitter, "rdi");
    ctx.emitter.instruction("mov rax, rdx");                                    // pass the consumed fresh Mixed wrapper to heap_free
    abi::emit_call_label(ctx.emitter, "__rt_heap_free");
    abi::emit_pop_reg(ctx.emitter, "rax");
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip the runtime setter after marker write-through

    ctx.emitter.label(&mixed_cell_label);
    let payload = ctx.next_label("mixed_array_set_ref_phpref_payload");
    crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
        ctx.emitter, "r10", "r11", "r8", &payload,
    );
    // See the AArch64 arm: the cell owns the box it holds, so the replaced one is released
    // here rather than orphaned (issue #1062), after the store rather than before it.
    ctx.emitter.instruction("mov r11, QWORD PTR [r10]");                        // load the boxed Mixed the caller ref-cell currently owns
    ctx.emitter.instruction("mov QWORD PTR [r10], rdx");                        // transfer the fresh boxed Mixed handle into the caller ref-cell
    abi::emit_push_reg(ctx.emitter, "rdi");
    ctx.emitter.instruction("mov rax, r11");                                    // pass the replaced boxed Mixed to the release helper
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, "rax");
    ctx.emitter.instruction(&format!("jmp {}", done_label));                    // skip the runtime setter after handle transfer

    ctx.emitter.label(&runtime_label);
    abi::emit_call_label(ctx.emitter, "__rt_array_set_mixed");
    ctx.emitter.label(&done_label);
}

/// Boxes a value for a Mixed array, consuming owned producers when possible.
fn box_value_for_mixed_container(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    value_ty: &PhpType,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    let staged = if matches!(value_ty.codegen_repr(), PhpType::Str) {
        let (pointer_reg, length_reg) = abi::string_result_regs(ctx.emitter);
        super::ownership::stage_string_byte_view(ctx, value, pointer_reg, length_reg)
    } else {
        false
    };
    // A `?ptr<T>` boxes by its declared type, so address 0 is stored as PHP null.
    let raw_ty = ctx.raw_value_php_type(value)?;
    let box_ty = if crate::types::is_nullable_pointer_type(&raw_ty) {
        raw_ty
    } else if matches!(raw_ty, PhpType::Resource(_)) {
        // The box must carry the resource tag, which the integer representation would drop.
        raw_ty
    } else {
        value_ty.codegen_repr()
    };
    if ctx.value_can_own_mixed_box_source(value)? {
        emit_box_current_owned_value_as_mixed(ctx.emitter, &box_ty);
    } else {
        emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
    }
    super::ownership::release_string_byte_stage(ctx, staged);
    Ok(())
}

/// Returns the PHP element type for an indexed-array operand.
fn indexed_array_element_type(array_ty: &PhpType, inst: &Instruction) -> Result<PhpType> {
    match array_ty {
        PhpType::Array(elem_ty) => Ok(elem_ty.codegen_repr()),
        other => Err(CodegenIrError::unsupported(format!(
            "{} for PHP type {:?}",
            inst.op.name(),
            other
        ))),
    }
}

/// Returns whether storing a `value` class instance into an `element` class slot is an upcast.
///
/// Mirrors `indexed_object_write_keeps_element` in `ir_lower::stmt::array_write_storage`: the
/// value is the element class, one of its subclasses, or an implementation of the element
/// interface. The non-nominal `object` element (an empty class name) never qualifies.
fn object_write_is_nominal_upcast(ctx: &FunctionContext<'_>, value: &str, element: &str) -> bool {
    !element.is_empty()
        && (super::objects::object_type_is_a(ctx, value, element)
            || super::array_access_runtime::class_implements_interface(ctx, value, element))
}

/// Resolves the runtime value type that an indexed array write can store.
fn effective_array_set_value_type(
    ctx: &FunctionContext<'_>,
    elem_ty: &PhpType,
    value_ty: &PhpType,
    inst: &Instruction,
) -> Result<PhpType> {
    let elem_ty = elem_ty.codegen_repr();
    let value_ty = value_ty.codegen_repr();
    if matches!(elem_ty, PhpType::Mixed) {
        return Ok(PhpType::Mixed);
    }
    if matches!(elem_ty, PhpType::Never | PhpType::Void) {
        return require_supported_array_set_value(value_ty, inst);
    }
    // Every pointer is one raw word and every object one counted object pointer, whatever the
    // target or class. Lowering keeps an object element only for a nominal upcast
    // (`ir_lower::stmt::array_write_storage`); the same rule is checked again here, so a
    // lowering bug that stores an unrelated class fails the build instead of letting a
    // statically resolved property offset read another class's slot.
    if elem_ty == value_ty
        || matches!((&elem_ty, &value_ty), (PhpType::Pointer(_), PhpType::Pointer(_)))
        || matches!((&elem_ty, &value_ty), (PhpType::Object(element), PhpType::Object(value))
            if object_write_is_nominal_upcast(ctx, value, element))
    {
        return require_supported_array_set_value(value_ty, inst);
    }
    Err(CodegenIrError::unsupported(format!(
        "array_set element PHP type {:?} with value PHP type {:?}",
        elem_ty, value_ty
    )))
}

/// Rejects indexed-array write payload types that do not have Phase 04 storage lowering yet.
fn require_supported_array_set_value(value_ty: PhpType, inst: &Instruction) -> Result<PhpType> {
    if matches!(
        value_ty,
        PhpType::Int
            | PhpType::Bool
            | PhpType::Callable
            | PhpType::Float
            | PhpType::Str
            | PhpType::TaggedScalar
            | PhpType::Pointer(_)
            | PhpType::Buffer(_)
    ) {
        return Ok(value_ty);
    }
    if value_ty.is_refcounted() {
        return Ok(value_ty);
    }
    Err(CodegenIrError::unsupported(format!(
        "{} value PHP type {:?}",
        inst.op.name(),
        value_ty
    )))
}

/// Verifies that an indexed-array write uses an integer-like offset value.
fn require_integer_like_index(index_ty: PhpType, inst: &Instruction) -> Result<()> {
    if matches!(index_ty.codegen_repr(), PhpType::Int | PhpType::Bool | PhpType::Callable) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} index PHP type {:?}",
        inst.op.name(),
        index_ty
    )))
}

/// Rejects array-get result shapes that do not match the lowered array element type.
fn require_array_get_result(elem_ty: &PhpType, inst: &Instruction) -> Result<()> {
    let result_ty = inst.result_php_type.codegen_repr();
    if crate::codegen::sentinels::null_repr_is_tagged()
        && matches!(elem_ty, PhpType::Int)
        && result_ty == PhpType::TaggedScalar
    {
        return Ok(());
    }
    if matches!(elem_ty, PhpType::TaggedScalar) && result_ty == PhpType::TaggedScalar {
        return Ok(());
    }
    if matches!(elem_ty, PhpType::Int | PhpType::Bool | PhpType::Callable | PhpType::Float | PhpType::Str)
        && (result_ty == *elem_ty || result_ty == PhpType::Mixed)
    {
        return Ok(());
    }
    // A pointer element is one raw word whatever its target tag, as in pointer properties.
    if matches!((elem_ty, &result_ty), (PhpType::Pointer(_), PhpType::Pointer(_))) {
        return Ok(());
    }
    // A buffer handle is one raw word too, boxed like an integer for a `mixed` result.
    if matches!(elem_ty, PhpType::Buffer(_))
        && (result_ty == *elem_ty || result_ty == PhpType::Mixed)
    {
        return Ok(());
    }
    if elem_ty.is_refcounted() && result_ty == *elem_ty {
        return Ok(());
    }
    if matches!(elem_ty, PhpType::Void | PhpType::Never)
        && matches!(result_ty, PhpType::Void | PhpType::Never)
    {
        return Ok(());
    }
    if matches!(elem_ty, PhpType::Void | PhpType::Never) && result_ty == PhpType::Mixed {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "array_get element PHP type {:?} with result PHP type {:?}",
        elem_ty, inst.result_php_type
    )))
}

/// Verifies that `array_to_mixed` produces an indexed array with boxed Mixed slots.
fn require_array_to_mixed_result(result_ty: &PhpType, inst: &Instruction) -> Result<()> {
    match result_ty {
        PhpType::Array(elem_ty) if elem_ty.codegen_repr() == PhpType::Mixed => Ok(()),
        other => Err(CodegenIrError::unsupported(format!(
            "{} result PHP type {:?}",
            inst.op.name(),
            other
        ))),
    }
}

/// Verifies that `array_to_hash` produces hash-capable storage.
fn require_array_to_hash_result(result_ty: &PhpType, inst: &Instruction) -> Result<PhpType> {
    match result_ty {
        PhpType::AssocArray { value, .. } => Ok(value.codegen_repr()),
        PhpType::Array(value) if value.codegen_repr() == PhpType::Mixed => Ok(PhpType::Mixed),
        other => Err(CodegenIrError::unsupported(format!(
            "{} result PHP type {:?}",
            inst.op.name(),
            other
        ))),
    }
}

/// Verifies that `array_to_hash` can normalize either runtime PHP array representation.
fn require_php_array(ty: PhpType, inst: &Instruction) -> Result<()> {
    if matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        inst.op.name(),
        ty
    )))
}

/// Verifies that a cross-array union operand uses associative hash storage.
fn require_assoc_union_hash_operand(ty: PhpType, inst: &Instruction) -> Result<()> {
    if matches!(ty.codegen_repr(), PhpType::AssocArray { .. }) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} hash operand PHP type {:?}",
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

/// Ensures indexed-array storage is unique and addressable on AArch64.
fn lower_array_elem_addr_prepare_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    elem_size: i64,
) -> Result<()> {
    let grow_check = ctx.next_label("array_elem_addr_grow_check");
    let ready = ctx.next_label("array_elem_addr_ready");
    let fill_loop = ctx.next_label("array_elem_addr_fill_loop");
    let store_len = ctx.next_label("array_elem_addr_store_len");
    let done = ctx.next_label("array_elem_addr_done");
    ctx.load_value_to_reg(index, "x1")?;
    ctx.emitter.instruction("cmp x1, #0");                                      // reject negative by-reference offsets by clamping to slot zero
    ctx.emitter.instruction("csel x1, xzr, x1, lt");                            // keep generated code memory-safe for unsupported negative offsets
    abi::emit_push_reg(ctx.emitter, "x1");
    ctx.load_value_to_reg(array, "x0")?;
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    abi::emit_pop_reg(ctx.emitter, "x1");
    ctx.emitter.label(&grow_check);
    ctx.emitter.instruction("ldr x10, [x0, #8]");                               // load indexed-array capacity before exposing an element address
    ctx.emitter.instruction("cmp x1, x10");                                     // does the referenced slot fit in the current allocation?
    ctx.emitter.instruction(&format!("b.lo {}", ready));                        // skip growth once the slot is addressable
    abi::emit_push_reg(ctx.emitter, "x1");
    abi::emit_call_label(ctx.emitter, "__rt_array_grow");
    abi::emit_pop_reg(ctx.emitter, "x1");
    ctx.emitter.instruction(&format!("b {}", grow_check));                      // keep growing until the by-reference slot fits
    ctx.emitter.label(&ready);
    ctx.emitter.instruction("ldr x9, [x0]");                                    // load current logical length before filling missing by-reference slots
    ctx.emitter.instruction("cmp x1, x9");                                      // is the referenced slot already inside the logical array length?
    ctx.emitter.instruction(&format!("b.lo {}", done));                         // existing slots can be referenced without extending length
    ctx.emitter.instruction("mov x11, x9");                                     // start zero-filling at the previous logical end
    ctx.emitter.label(&fill_loop);
    ctx.emitter.instruction("cmp x11, x1");                                     // have all gap slots before the referenced slot been initialized?
    ctx.emitter.instruction(&format!("b.ge {}", store_len));                    // stop filling before the referenced slot
    emit_zero_array_slot_aarch64(ctx, elem_size, "x0", "x11")?;
    ctx.emitter.instruction("add x11, x11, #1");                                // advance to the next gap slot
    ctx.emitter.instruction(&format!("b {}", fill_loop));                       // continue zero-filling until the referenced slot
    ctx.emitter.label(&store_len);
    ctx.emitter.instruction("add x11, x1, #1");                                 // compute new logical length after materializing the reference slot
    ctx.emitter.instruction("str x11, [x0]");                                   // publish the extended indexed-array length
    ctx.emitter.label(&done);
    Ok(())
}

/// Ensures indexed-array storage is unique and addressable on x86_64.
fn lower_array_elem_addr_prepare_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    elem_size: i64,
) -> Result<()> {
    let grow_check = ctx.next_label("array_elem_addr_grow_check");
    let ready = ctx.next_label("array_elem_addr_ready");
    let fill_loop = ctx.next_label("array_elem_addr_fill_loop");
    let store_len = ctx.next_label("array_elem_addr_store_len");
    let done = ctx.next_label("array_elem_addr_done");
    ctx.load_value_to_reg(index, "rsi")?;
    ctx.emitter.instruction("xor r10, r10");                                    // prepare the safe fallback offset for unsupported negative indexes
    ctx.emitter.instruction("cmp rsi, 0");                                      // check whether the by-reference offset is negative
    ctx.emitter.instruction("cmovl rsi, r10");                                  // clamp negative offsets to slot zero to avoid invalid addresses
    abi::emit_push_reg(ctx.emitter, "rsi");
    ctx.load_value_to_reg(array, "rdi")?;
    abi::emit_call_label(ctx.emitter, "__rt_array_ensure_unique");
    abi::emit_pop_reg(ctx.emitter, "rsi");
    ctx.emitter.label(&grow_check);
    ctx.emitter.instruction("mov r10, QWORD PTR [rax + 8]");                    // load indexed-array capacity before exposing an element address
    ctx.emitter.instruction("cmp rsi, r10");                                    // does the referenced slot fit in the current allocation?
    ctx.emitter.instruction(&format!("jb {}", ready));                          // skip growth once the slot is addressable
    abi::emit_push_reg(ctx.emitter, "rsi");
    ctx.emitter.instruction("mov rdi, rax");                                    // pass the current indexed-array pointer to the growth helper
    abi::emit_call_label(ctx.emitter, "__rt_array_grow");
    abi::emit_pop_reg(ctx.emitter, "rsi");
    ctx.emitter.instruction(&format!("jmp {}", grow_check));                    // keep growing until the by-reference slot fits
    ctx.emitter.label(&ready);
    ctx.emitter.instruction("mov r9, QWORD PTR [rax]");                         // load current logical length before filling missing by-reference slots
    ctx.emitter.instruction("cmp rsi, r9");                                     // is the referenced slot already inside the logical array length?
    ctx.emitter.instruction(&format!("jb {}", done));                           // existing slots can be referenced without extending length
    ctx.emitter.instruction("mov r11, r9");                                     // start zero-filling at the previous logical end
    ctx.emitter.label(&fill_loop);
    ctx.emitter.instruction("cmp r11, rsi");                                    // have all gap slots before the referenced slot been initialized?
    ctx.emitter.instruction(&format!("jae {}", store_len));                     // stop filling before the referenced slot
    emit_zero_array_slot_x86_64(ctx, elem_size, "rax", "r11")?;
    ctx.emitter.instruction("add r11, 1");                                      // advance to the next gap slot
    ctx.emitter.instruction(&format!("jmp {}", fill_loop));                     // continue zero-filling until the referenced slot
    ctx.emitter.label(&store_len);
    ctx.emitter.instruction("lea r11, [rsi + 1]");                              // compute new logical length after materializing the reference slot
    ctx.emitter.instruction("mov QWORD PTR [rax], r11");                        // publish the extended indexed-array length
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits one zero-filled indexed-array slot on AArch64.
fn emit_zero_array_slot_aarch64(
    ctx: &mut FunctionContext<'_>,
    elem_size: i64,
    array_reg: &str,
    index_reg: &str,
) -> Result<()> {
    match elem_size {
        8 => {
            ctx.emitter.instruction(&format!("add x12, {}, #24", array_reg));   // compute the base address of pointer-sized indexed-array slots
            ctx.emitter
                .instruction(
                &format!("str xzr, [x12, {}, lsl #3]", index_reg)
            );                                                                  // initialize the missing by-reference slot to null
        }
        16 => {
            ctx.emitter.instruction(&format!("lsl x12, {}, #4", index_reg));    // scale the gap index by the two-word slot size
            ctx.emitter.instruction(&format!("add x12, {}, x12", array_reg));   // move to the selected two-word indexed-array slot
            ctx.emitter.instruction("add x12, x12, #24");                       // skip the indexed-array header before clearing the slot
            ctx.emitter.instruction("stp xzr, xzr, [x12]");                     // initialize both words of the missing by-reference slot
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_elem_addr element size {}",
                other
            )));
        }
    }
    Ok(())
}

/// Emits one zero-filled indexed-array slot on x86_64.
fn emit_zero_array_slot_x86_64(
    ctx: &mut FunctionContext<'_>,
    elem_size: i64,
    array_reg: &str,
    index_reg: &str,
) -> Result<()> {
    match elem_size {
        8 => {
            let clear_slot = format!(
                "mov QWORD PTR [{} + 24 + {} * 8], 0",
                array_reg, index_reg
            );
            ctx.emitter.instruction(&clear_slot);                               // initialize the missing by-reference slot to null
        }
        16 => {
            ctx.emitter.instruction(&format!("mov r12, {}", index_reg));        // copy the gap index before scaling for a two-word slot
            ctx.emitter.instruction("shl r12, 4");                              // scale the gap index by the two-word slot size
            ctx.emitter
                .instruction(
                &format!("mov QWORD PTR [{} + 24 + r12], 0", array_reg)
            );                                                                  // initialize the first word of the missing slot
            ctx.emitter
                .instruction(
                &format!("mov QWORD PTR [{} + 32 + r12], 0", array_reg)
            );                                                                  // initialize the second word of the missing slot
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_elem_addr element size {}",
                other
            )));
        }
    }
    Ok(())
}

/// Computes the final element-slot address on AArch64.
fn emit_array_elem_addr_result_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    elem_size: i64,
) -> Result<()> {
    // A spilled index beyond the unscaled frame range uses x9 as its address scratch.
    // Load it first so the array base is not replaced by the index's stack address.
    ctx.load_value_to_reg(index, "x10")?;
    ctx.load_value_to_reg(array, "x9")?;
    ctx.emitter.instruction("cmp x10, #0");                                     // keep negative by-reference offsets aligned with the materialized slot
    ctx.emitter.instruction("csel x10, xzr, x10, lt");                          // clamp unsupported negative offsets to the safe slot
    match elem_size {
        8 => {
            ctx.emitter.instruction("add x0, x9, #24");                         // compute the base address of pointer-sized indexed-array slots
            ctx.emitter.instruction("add x0, x0, x10, lsl #3");                 // return the selected by-reference element slot address
        }
        16 => {
            ctx.emitter.instruction("lsl x10, x10, #4");                        // scale the element index by the two-word slot size
            ctx.emitter.instruction("add x0, x9, #24");                         // compute the base address of two-word indexed-array slots
            ctx.emitter.instruction("add x0, x0, x10");                         // return the selected by-reference element slot address
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_elem_addr element size {}",
                other
            )));
        }
    }
    Ok(())
}

/// Computes the final element-slot address on x86_64.
fn emit_array_elem_addr_result_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
    elem_size: i64,
) -> Result<()> {
    ctx.load_value_to_reg(array, "r10")?;
    ctx.load_value_to_reg(index, "r11")?;
    ctx.emitter.instruction("xor r12, r12");                                    // prepare the safe fallback offset for unsupported negative indexes
    ctx.emitter.instruction("cmp r11, 0");                                      // keep negative by-reference offsets aligned with the materialized slot
    ctx.emitter.instruction("cmovl r11, r12");                                  // clamp unsupported negative offsets to the safe slot
    match elem_size {
        8 => {
            ctx.emitter.instruction("lea rax, [r10 + 24 + r11 * 8]");           // return the selected pointer-sized by-reference slot address
        }
        16 => {
            ctx.emitter.instruction("shl r11, 4");                              // scale the element index by the two-word slot size
            ctx.emitter.instruction("lea rax, [r10 + 24 + r11]");               // return the selected two-word by-reference slot address
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "array_elem_addr element size {}",
                other
            )));
        }
    }
    Ok(())
}

/// Returns the local/ref-cell slot loaded by an array operand when it can be written back after growth.
fn source_load_local_slot(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<LocalSlotId>> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
    };
    if matches!(inst_ref.op, Op::LoadLocal | Op::LoadRefCell) {
        if let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate {
            return Ok(Some(slot));
        }
    }
    Ok(None)
}

/// Returns the runtime element-slot width for an indexed-array PHP type.
fn array_element_size(ty: &PhpType) -> Result<i64> {
    match ty {
        PhpType::Array(elem) => {
            if matches!(
                elem.codegen_repr(),
                PhpType::Str | PhpType::TaggedScalar | PhpType::Never
            ) {
                Ok(16)
            } else {
                Ok(8)
            }
        }
        other => Err(CodegenIrError::unsupported(format!(
            "array_new result PHP type {:?}",
            other
        ))),
    }
}

/// Stamps an indexed array as carrying inline tagged-scalar `{payload, tag}` slots.
fn emit_tagged_scalar_array_value_type_stamp(ctx: &mut FunctionContext<'_>, array_reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x10, [{}, #-8]", array_reg)); // load the packed indexed-array metadata before replacing value_type bits
            ctx.emitter.instruction("mov x11, #0x80ff");                        // preserve heap kind and persistent COW metadata only
            ctx.emitter.instruction("and x10, x10, x11");                       // clear stale indexed-array value_type bits
            ctx.emitter
                .instruction(
                &format!("mov x11, #{}", TAGGED_SCALAR_ARRAY_VALUE_TYPE)
            );                                                                  // value_type 11 = inline tagged-scalar slots
            ctx.emitter.instruction("lsl x11, x11, #8");                        // move the tagged-scalar value_type into the packed kind word
            ctx.emitter.instruction("orr x10, x10, x11");                       // combine stable metadata with the tagged-scalar value_type tag
            ctx.emitter.instruction(&format!("str x10, [{}, #-8]", array_reg)); // publish tagged-scalar indexed-array metadata
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(
                &format!("mov r10, QWORD PTR [{} - 8]", array_reg)
            );                                                                  // load the packed indexed-array metadata before replacing value_type bits
            ctx.emitter.instruction("mov r11, 0xffffffff000080ff");             // preserve heap marker, indexed-array kind, and persistent COW metadata
            ctx.emitter.instruction("and r10, r11");                            // clear stale indexed-array value_type bits
            ctx.emitter
                .instruction(
                &format!("or r10, 0x{:x}", TAGGED_SCALAR_ARRAY_VALUE_TYPE << 8)
            );                                                                  // add value_type 11 for inline tagged-scalar slots
            ctx.emitter
                .instruction(
                &format!("mov QWORD PTR [{} - 8], r10", array_reg)
            );                                                                  // publish tagged-scalar indexed-array metadata
        }
    }
}

/// Verifies that an array opcode receives an indexed array.
fn require_indexed_array(ty: PhpType, inst: &Instruction) -> Result<()> {
    if matches!(ty, PhpType::Array(_)) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} for PHP type {:?}",
        inst.op.name(),
        ty
    )))
}

/// Returns the capacity immediate attached to an array allocation.
fn expect_capacity(inst: &Instruction) -> Result<u32> {
    match inst.immediate {
        Some(Immediate::Capacity(capacity)) => Ok(capacity),
        _ => Err(CodegenIrError::invalid_module(format!(
            "{} missing capacity immediate",
            inst.op.name()
        ))),
    }
}

/// Lowers `Op::SlotDetach` — writes PHP null into `container[key]`, releasing whatever was there.
///
/// This is the nested-append lowering's ownership hand-off. After the bucket has been read into
/// the append temporary, it is owned twice (the container slot and the temporary), which would
/// make the upcoming push copy-on-write clone it. Nulling the slot drops the count back to one,
/// so the push mutates in place; the write-back that follows re-publishes the bucket into the
/// same slot. It cannot free the bucket: it only ever runs after the read has taken its
/// reference, so the count it decrements is at least two.
///
/// No new runtime helper and no new ABI knowledge: the two storage kinds go through the very
/// call sites `lower_hash_set` and `lower_array_set` already use, with a null payload
/// substituted for the value. `__rt_hash_set` may grow or rehash the table, and
/// `__rt_array_set_refcounted` may copy-on-write split the array, so both return a possibly-new
/// container pointer — which the receiver write-back below republishes.
pub(super) fn lower_slot_detach(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let container = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let container_ty = ctx.value_php_type(container)?.codegen_repr();
    let source_local = source_load_local_slot(ctx, container)?;
    if let Some(slot) = source_local {
        ctx.prepare_mutated_source_local_owner(slot, container)?;
    }
    match container_ty {
        PhpType::AssocArray { .. } => match ctx.emitter.target.arch {
            Arch::AArch64 => lower_slot_detach_hash_aarch64(ctx, container, key)?,
            Arch::X86_64 => lower_slot_detach_hash_x86_64(ctx, container, key)?,
        },
        PhpType::Array(_) => match ctx.emitter.target.arch {
            Arch::AArch64 => lower_slot_detach_indexed_aarch64(ctx, container, key)?,
            Arch::X86_64 => lower_slot_detach_indexed_x86_64(ctx, container, key)?,
        },
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "slot_detach container PHP type {:?}",
                other
            )));
        }
    }
    ctx.store_result_value(container)?;
    if let Some(slot) = source_local {
        ctx.store_mutated_container_writeback_to_local(slot, container)?;
    }
    ctx.writeback_global_array_source(container)?;
    Ok(())
}

/// Emits the AArch64 hash-storage slot detach: `__rt_hash_set(table, key, null)`.
///
/// Mirrors `lower_hash_set_aarch64`'s call sequence exactly, minus the value materialization:
/// PHP null is the `(value_lo = 0, value_hi = 0, value_tag = 8)` triple. The key is
/// materialized before the table is loaded because key normalization may call a helper, which
/// would clobber `x0`.
fn lower_slot_detach_hash_aarch64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
) -> Result<()> {
    super::hashes::materialize_hash_key_aarch64(ctx, key)?;
    ctx.load_value_to_reg(hash, "x0")?;
    ctx.emitter.instruction("mov x3, xzr");                                     // value_lo = 0 (PHP null has no payload)
    ctx.emitter.instruction("mov x4, xzr");                                     // value_hi = 0
    abi::emit_load_int_immediate(ctx.emitter, "x5", 8);
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    Ok(())
}

/// Emits the x86_64 hash-storage slot detach: `__rt_hash_set(table, key, null)`.
///
/// `__rt_hash_set`'s SysV ABI is `rdi = table, rsi = key_lo, rdx = key_hi, rcx = value_lo,
/// r8 = value_hi, r9 = value_tag -> rax = table`.
fn lower_slot_detach_hash_x86_64(
    ctx: &mut FunctionContext<'_>,
    hash: ValueId,
    key: ValueId,
) -> Result<()> {
    super::hashes::materialize_hash_key_x86_64(ctx, key)?;
    ctx.load_value_to_reg(hash, "rdi")?;
    ctx.emitter.instruction("xor ecx, ecx");                                    // value_lo = 0 (PHP null has no payload)
    ctx.emitter.instruction("xor r8d, r8d");                                    // value_hi = 0
    abi::emit_load_int_immediate(ctx.emitter, "r9", 8);
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    Ok(())
}

/// Emits the AArch64 indexed-storage slot detach: `__rt_array_set_refcounted(array, index, 0)`.
///
/// A null payload makes the helper skip its element-type stamp and its retain (an incref of a
/// null pointer is a no-op), while still releasing the element it overwrites.
fn lower_slot_detach_indexed_aarch64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
) -> Result<()> {
    ctx.load_value_to_reg(array, "x0")?;
    ctx.load_value_to_reg(index, "x1")?;
    ctx.emitter.instruction("mov x2, xzr");                                     // payload = null: release the old element, store nothing
    abi::emit_call_label(ctx.emitter, "__rt_array_set_refcounted");
    Ok(())
}

/// Emits the x86_64 indexed-storage slot detach: `__rt_array_set_refcounted(array, index, 0)`.
fn lower_slot_detach_indexed_x86_64(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    index: ValueId,
) -> Result<()> {
    ctx.load_value_to_reg(array, "rdi")?;
    ctx.load_value_to_reg(index, "rsi")?;
    ctx.emitter.instruction("xor edx, edx");                                    // payload = null: release the old element, store nothing
    abi::emit_call_label(ctx.emitter, "__rt_array_set_refcounted");
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::codegen::generate_user_asm_from_ir;
    use crate::codegen::platform::{Arch, Target};
    use std::path::Path;

    /// `array_splice($a, …, $a)` copies its replacement on EVERY supported target.
    ///
    /// The self-replacement snapshot (issue #676) is the first user of `Op::ArrayCloneShallow`,
    /// so `lower_array_clone_shallow` is the only thing standing between the copy and the
    /// aliased pointer that produced the wrong answer. The executable codegen shards run on
    /// `macos-aarch64`, `linux-aarch64` and `linux-x86_64`; `ios-arm64` and `ios-sim-arm64` are
    /// covered by compile tests like this one, so a target whose lowering stopped emitting the
    /// call — or rejected the opcode outright, as every target did before this change — would
    /// otherwise only surface as a wrong answer on a device.
    #[test]
    fn test_array_splice_self_replacement_clones_on_every_supported_target() {
        let source = r#"<?php
$a = [1, 2, 3];
array_splice($a, 1, 1, $a);
echo implode(",", $a);
"#;
        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(target).expect("target");
            let module = crate::ir_lower::tests::lower_source_at_for_target(
                source,
                Path::new("main.php"),
                Path::new("."),
                target,
            );
            let asm = generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{}: {error:?}", target.as_str()));
            let call = match target.arch {
                Arch::AArch64 => "bl __rt_array_clone_shallow",
                Arch::X86_64 => "call __rt_array_clone_shallow",
            };
            let call = target.transform_assembly(call);
            assert!(
                asm.contains(&call),
                "{} must copy the self-replacement before the splice ({call})",
                target.as_str()
            );
        }
    }

    /// An object offset write stays guarded by the nominal upcast rule in the backend.
    ///
    /// Lowering keeps `array<Actor>` storage for a `Player` write only because `Player` extends
    /// `Actor`. With that relation removed from the class graph, the same EIR stores an
    /// unrelated class into the element slot, and every target must refuse it instead of
    /// compiling a write whose statically resolved property offsets would read the wrong slot.
    #[test]
    fn test_object_offset_write_requires_nominal_upcast_on_every_supported_target() {
        let source = "<?php abstract class Actor { abstract public function value(): int; } \
            final class Player extends Actor { public function value(): int { return 42; } } \
            function run(): void { array<Actor> $items = [new Player()]; \
            $items[0] = new Player(); echo $items[0]->value(); } run();";
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut module = crate::ir_lower::tests::lower_source_at_for_target(
                source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
            );
            generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{name}: upcast write rejected: {error:?}"));
            module.class_infos.get_mut("Player").expect("Player class info").parent = None;
            let error = format!(
                "{:?}",
                generate_user_asm_from_ir(&module, false, false)
                    .expect_err("an unrelated class write must not compile")
            );
            assert!(
                error.contains("array_set element PHP type"),
                "{name}: unexpected error: {error}"
            );
        }
    }
}
