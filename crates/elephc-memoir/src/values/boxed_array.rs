//! Purpose:
//! Emits storage preparation for boxed indexed and associative arrays.
//!
//! Called from:
//! - Compiler array mutation and fetch-for-write emitters.
//!
//! Key details:
//! - The emitted helpers build, separate and publish storage while callers select the write semantics.

use crate::{abi, Arch, Emitter};
use crate::layout::emit_branch_if_null_container;

/// Selects payload-only survival for an append whose cell has no stored owner.
pub fn emit_pending_append_mode(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("str xzr, [sp, #48]");                          // ordinary writes and stored-cell survivors keep normal COW
            emitter.instruction("cbz x3, __rt_mixed_array_gfw_mode_ready");     // only pending appends inspect payload-only survival
            emitter.instruction("cbz x0, __rt_mixed_array_gfw_mode_ready");     // absent cells have no payload identity to preserve
            emitter.instruction("ldr x9, [x0]");                                // load the candidate cell tag
            crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::INDEXED_ARRAY); // indexed arrays can have a separately boxed payload owner
            emitter.instruction("b.eq __rt_mixed_array_gfw_mode_array");        // inspect their cell and payload counts
            crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::ASSOC_ARRAY); // hashes follow the same ownership rule
            emitter.instruction("b.ne __rt_mixed_array_gfw_mode_ready");        // scalar and object receivers use ordinary semantics
            emitter.label("__rt_mixed_array_gfw_mode_array");
            crate::heap_refcount::emit_load_owner_count(emitter, "w9", "x0");
            emitter.instruction("cmp w9, #1");                                  // the compiler lease is the one expected cell owner
            emitter.instruction("b.hi __rt_mixed_array_gfw_mode_ready");        // a stored cell owner keeps ordinary write-through semantics
            emitter.instruction("ldr x9, [x0, #8]");                            // load the selected array or hash payload
            crate::heap_refcount::emit_load_owner_count(emitter, "w9", "x9");
            emitter.instruction("cmp w9, #2");                                  // one selected-cell lease and exactly one PHP payload owner
            emitter.instruction("cset x9, eq");                                 // multiple independent copies must never share the detached write
            emitter.instruction("str x9, [sp, #48]");                           // preserve it through conversion, lookup, and insertion
            emitter.label("__rt_mixed_array_gfw_mode_ready");
        }
        Arch::X86_64 => {
            emitter.instruction("mov QWORD PTR [rbp - 56], 0");                 // ordinary writes and stored-cell survivors keep normal COW
            emitter.instruction("test rcx, rcx");                               // is this a parent selected by a pending append?
            emitter.instruction("jz __rt_mixed_array_gfw_mode_ready");          // no, retain ordinary write semantics
            emitter.instruction("test rdi, rdi");                               // absent cells have no payload identity to preserve
            emitter.instruction("jz __rt_mixed_array_gfw_mode_ready");          // keep the detached-null path unchanged
            emitter.instruction("mov r10, QWORD PTR [rdi]");                    // load the candidate cell tag
            crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::INDEXED_ARRAY); // indexed arrays can have separately boxed payload owners
            emitter.instruction("je __rt_mixed_array_gfw_mode_array");          // inspect their cell and payload counts
            crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::ASSOC_ARRAY); // hashes follow the same ownership rule
            emitter.instruction("jne __rt_mixed_array_gfw_mode_ready");         // scalar and object receivers use ordinary semantics
            emitter.label("__rt_mixed_array_gfw_mode_array");
            crate::heap_refcount::emit_compare_owner_count_x86_64(emitter, "rdi", 1);
            emitter.instruction("ja __rt_mixed_array_gfw_mode_ready");          // a stored cell owner keeps ordinary write-through semantics
            emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                // load the selected array or hash payload
            crate::heap_refcount::emit_compare_owner_count_x86_64(emitter, "r10", 2);
            emitter.instruction("sete r10b");                                   // multiple independent copies must never share the detached write
            emitter.instruction("movzx r10, r10b");                             // materialize a complete mode word
            emitter.instruction("mov QWORD PTR [rbp - 56], r10");               // preserve it through conversion, lookup, and insertion
            emitter.label("__rt_mixed_array_gfw_mode_ready");
        }
    }
}

/// Promotes a uniquely owned packed payload in its existing Mixed cell and returns the new hash.
pub fn emit_promote_unique_indexed_payload(emitter: &mut impl Emitter, failed: &str, done: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    if arm {
        emitter.instruction("sub sp, sp, #48");                                 // retain the terminal cell and both container owners across conversion
        emitter.instruction("stp x29, x30, [sp, #32]");                         // preserve linkage for allocation and release helpers
        emitter.instruction("str x0, [sp]");                                    // keep the exact cell whose representation will change
        emitter.instruction("ldr x0, [x0, #8]");                                // borrow its current indexed payload
        emitter.instruction("str x0, [sp, #8]");                                // retain the old payload address until ownership transfers
    } else {
        emitter.instruction("push rbp");                                        // preserve linkage and align nested helper calls
        emitter.instruction("mov rbp, rsp");                                    // establish the conversion frame
        emitter.instruction("sub rsp, 32");                                     // retain the terminal cell and both container owners
        emitter.instruction("mov QWORD PTR [rsp], rax");                        // keep the exact terminal cell for in-place publication
        emitter.instruction("mov rax, QWORD PTR [rax + 8]");                    // borrow its current indexed payload
        emitter.instruction("mov QWORD PTR [rsp + 8], rax");                    // preserve the old payload until conversion completes
    }
    abi::emit_call_label(emitter, "__rt_heap_kind");
    crate::heap_kind::emit_compare_kind(emitter, if arm { "x0" } else { "eax" }, crate::layout::ARRAY_KIND); // require a real indexed allocation before inspecting its ownership
    emitter.instruction(&if arm { format!("b.ne {failed}") } else { format!("jne {failed}") }); // preserve the old cell when the payload cannot be promoted
    if arm {
        emitter.instruction("ldr x0, [sp, #8]");                                // recover the verified indexed allocation
        crate::heap_refcount::emit_load_owner_count(emitter, "w9", "x0");
        emitter.instruction("cmp w9, #1");                                      // promotion can preserve all observers only for a unique payload
    } else {
        emitter.instruction("mov rdi, QWORD PTR [rsp + 8]");                    // adapt the verified allocation to the indexed conversion ABI
        crate::heap_refcount::emit_compare_owner_count_x86_64(emitter, "rdi", 1);
    }
    emitter.instruction(&if arm { format!("b.ne {failed}") } else { format!("jne {failed}") }); // preserve the old cell when the payload cannot be promoted
    abi::emit_call_label(emitter, "__rt_array_to_hash");
    if arm {
        emitter.instruction("str x0, [sp, #16]");                               // preserve the new owned hash across old-container release
        crate::emit_load_value_tag(emitter, "x9", crate::ValueTag::MIXED);    // subsequent captures can mix strings, false, and preserved elements
        emitter.instruction("str x9, [x0, #16]");                               // declare heterogeneous hash payloads
        emitter.instruction("ldr x9, [sp]");                                    // recover the existing terminal Mixed cell
        crate::layout::emit_store_mixed_low(emitter, "x0", "x9");
        crate::layout::emit_store_mixed_tag_immediate(emitter, crate::ValueTag::ASSOC_ARRAY, "x9");
        crate::layout::emit_clear_mixed_high(emitter, "x9");
        emitter.instruction("ldr x0, [sp, #8]");                                // consume the old container after all children acquired new owners
    } else {
        emitter.instruction("mov QWORD PTR [rsp + 16], rax");                   // preserve the new owned hash across old-container release
        crate::emit_store_array_value_type(emitter, "rax", 16, crate::ValueTag::MIXED); // subsequent captures use heterogeneous entry tags
        emitter.instruction("mov r10, QWORD PTR [rsp]");                        // recover the existing terminal Mixed cell
        crate::layout::emit_store_mixed_low(emitter, "rax", "r10");
        crate::layout::emit_store_mixed_tag_immediate(emitter, crate::ValueTag::ASSOC_ARRAY, "r10");
        crate::layout::emit_clear_mixed_high(emitter, "r10");
        emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                    // consume the old indexed owner after every child was retained
    }
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.instruction(if arm { "ldr x0, [sp, #16]" } else { "mov rax, QWORD PTR [rsp + 16]" }); // borrow the published hash for the current capture write
    emitter.emit_jump(done);
    emitter.label(failed);
    emitter.instruction(if arm { "mov x0, #0" } else { "xor eax, eax" });       // return unsupported without changing the original cell or payload
    emitter.label(done);
    if arm {
        emitter.instruction("ldp x29, x30, [sp, #32]");                         // restore linkage after conversion or an unchanged failure
        emitter.instruction("add sp, sp, #48");                                 // retire only local conversion storage
    } else {
        emitter.instruction("leave");                                           // restore the caller while preserving the selected hash or zero
    }
    emitter.instruction("ret");                                                 // return the borrowed destination without an extra owner
}

/// Selects the register that holds a boxed array whose payload will be replaced.
pub fn replacement_cell_register(emitter: &impl Emitter) -> &'static str {
    match emitter.arch() {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    }
}

/// Publishes the owned array on top of the stack and retires the displaced payload.
pub fn emit_install_stacked_payload(emitter: &mut impl Emitter, tag: crate::ValueTag) {
    debug_assert!(matches!(tag, crate::ValueTag::INDEXED_ARRAY | crate::ValueTag::ASSOC_ARRAY));
    let cell = replacement_cell_register(emitter);
    let next = match emitter.arch() {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r11",
    };
    crate::layout::emit_load_mixed_low(emitter, emitter.int_result_reg(), cell);
    emitter.emit_load_temporary_stack_slot(next, 0);
    crate::layout::emit_store_mixed_low(emitter, next, cell);
    crate::layout::emit_store_mixed_tag_immediate(emitter, tag, cell);
    crate::layout::emit_clear_mixed_high(emitter, cell);
    emitter.emit_call_label("__rt_decref_any");
}

/// Emits empty-cell construction and hash payload preparation in runtime order.
pub fn emit_storage_helpers(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emit_mixed_new_empty_array_cell_aarch64(emitter);
            emit_mixed_cell_promote_to_hash_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_mixed_new_empty_array_cell_x86_64(emitter);
            emit_mixed_cell_promote_to_hash_x86_64(emitter);
        }
    }
}

/// Accepts an array cell in the first C argument and consumes its old owner only when splitting.
pub fn emit_cell_ensure_unique(emitter: &mut impl Emitter) {
    let arg = abi::int_arg_reg_name(emitter, 0);
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_array_cell_ensure_unique");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, arg, 8);
    abi::emit_reg_move(emitter, result, arg);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, __rt_array_cell_invalid");             // null is not a boxed PHP array
            emitter.instruction("ldr x9, [x0]");                                // validate the cell tag before reading allocation metadata
            crate::emit_compare_value_tag_range(emitter, "x9", "x9", crate::ARRAY_VALUE_TAGS); // only the two PHP array layouts can be mutated
            emitter.instruction("b.hi __rt_array_cell_invalid");                // reject scalar, object and resource cells
            emitter.instruction("ldr w9, [x0, #-12]");                          // inspect the outer cell's owner count
            emitter.instruction("cmp w9, #1");                                  // unique cells can retain their address
            emitter.instruction("b.ls __rt_array_cell_unique");                 // skip allocation when no value alias shares this cell
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // null is not a boxed PHP array
            emitter.instruction("jz __rt_array_cell_invalid");                  // reject null before dereferencing its tag
            emitter.instruction("mov r10, QWORD PTR [rax]");                    // validate the cell tag before reading allocation metadata
            crate::emit_compare_value_tag_range(emitter, "r10", "r10", crate::ARRAY_VALUE_TAGS); // only the two PHP array layouts can be mutated
            emitter.instruction("ja __rt_array_cell_invalid");                  // reject scalar, object and resource cells
            emitter.instruction("cmp DWORD PTR [rax - 12], 1");                 // inspect the outer cell's owner count
            emitter.instruction("jbe __rt_array_cell_unique");                  // skip allocation when no value alias shares this cell
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_clone");
    // A split can retire the final external owner of a cyclic old cell.
    abi::store_at_offset(emitter, result, 16);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, result, 16);
    abi::emit_jump(emitter, "__rt_array_cell_unique");
    emitter.label("__rt_array_cell_invalid");
    abi::emit_load_int_immediate(emitter, result, 0);
    emitter.label("__rt_array_cell_unique");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Emits `__rt_mixed_cell_autovivify_array` for the active target.
pub fn emit_mixed_cell_autovivify_array(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_mixed_cell_autovivify_array_x86_64(emitter);
        return;
    }
    emit_mixed_cell_autovivify_array_aarch64(emitter);
}

/// Emits the AArch64 helper that installs a fresh empty indexed array into a Mixed cell.
fn emit_mixed_cell_autovivify_array_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_cell_autovivify_array ---");
    emitter.label_global("__rt_mixed_cell_autovivify_array");

    emitter.instruction("sub sp, sp, #32");                                     // reserve the receiver slot and saved frame registers
    emitter.instruction("stp x29, x30, [sp, #16]");                             // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the existing Mixed cell across array allocation
    emitter.instruction("mov x0, #0");                                          // request a zero-capacity indexed array (grown on demand)
    emitter.instruction("mov x1, #8");                                          // autovivified arrays store boxed Mixed pointers
    emitter.instruction("bl __rt_array_new");                                   // allocate the fresh empty indexed array
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the existing Mixed cell
    crate::emit_load_value_tag(emitter, "x10", crate::ValueTag::INDEXED_ARRAY); // identify the indexed-array payload
    emitter.instruction("str x10, [x9]");                                       // retag the receiver cell as an indexed array
    emitter.instruction("str x0, [x9, #8]");                                    // transfer the fresh array reference into the cell
    emitter.instruction("str xzr, [x9, #16]");                                  // clear the unused high payload word
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the installed array pointer in x0
}

/// Emits the x86_64 helper that installs a fresh empty indexed array into a Mixed cell.
fn emit_mixed_cell_autovivify_array_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_cell_autovivify_array ---");
    emitter.label_global("__rt_mixed_cell_autovivify_array");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame
    emitter.instruction("sub rsp, 16");                                         // reserve the receiver slot while keeping call alignment
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the existing Mixed cell across array allocation
    emitter.instruction("xor edi, edi");                                        // request a zero-capacity indexed array (grown on demand)
    emitter.instruction("mov rsi, 8");                                          // autovivified arrays store boxed Mixed pointers
    emitter.instruction("call __rt_array_new");                                 // allocate the fresh empty indexed array
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the existing Mixed cell
    crate::emit_store_value_tag(emitter, "r10", 0, crate::ValueTag::INDEXED_ARRAY); // retag the receiver cell as an indexed array
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // transfer the fresh array reference into the cell
    emitter.instruction("mov QWORD PTR [r10 + 16], 0");                         // clear the unused high payload word
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the installed array pointer in rax
}

/// Emits `__rt_mixed_new_empty_array_cell` for ARM64.
///
/// Output: `x0` = fresh boxed Mixed cell (tag 4) owning a fresh empty indexed
/// array. The cell starts with refcount 1; the array's initial reference is
/// transferred to the cell (no extra retain, unlike `__rt_mixed_from_value`).
fn emit_mixed_new_empty_array_cell_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_new_empty_array_cell ---");
    emitter.label_global("__rt_mixed_new_empty_array_cell");

    emitter.instruction("sub sp, sp, #32");                                     // reserve frame for the fresh array pointer and saved fp/lr
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("mov x0, #0");                                          // request a zero-capacity indexed array (grown on demand)
    emitter.instruction("mov x1, #8");                                          // autovivified arrays use 8-byte slots (boxed cells fit)
    emitter.instruction("bl __rt_array_new");                                   // allocate the empty indexed array (refcount 1)
    emitter.instruction("str x0, [sp, #0]");                                    // save the fresh array across the cell allocation
    emitter.instruction("mov x0, #24");                                         // mixed cells store tag plus two payload words
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::MIXED_KIND); // allocate and classify the mixed cell storage
    crate::emit_load_value_tag(emitter, "x9", crate::ValueTag::INDEXED_ARRAY); // identify the indexed-array payload
    emitter.instruction("str x9, [x0]");                                        // store the indexed-array tag at mixed[0]
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the fresh empty array
    emitter.instruction("str x9, [x0, #8]");                                    // transfer the array's initial reference into the cell payload
    emitter.instruction("str xzr, [x0, #16]");                                  // clear the unused high payload word
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the fresh boxed array cell in x0
}

/// Emits `__rt_mixed_cell_promote_to_hash` for ARM64.
///
/// Input:  `x0` = boxed Mixed cell with an indexed (tag 4) or hash (tag 5) payload.
/// Output: `x0` = the installed/borrowed hash payload, or zero for an invalid receiver.
///
/// Tag 4 builds a fresh hash from the indexed entries (`__rt_array_to_hash`
/// retains payloads, `__rt_hash_to_mixed` boxes raw scalar entries), installs
/// it, and releases the replaced indexed payload once. Tag 5 ensures its hash
/// is unique, normalizes raw typed entries to Mixed cells, and republishes that
/// result in the cell before returning its borrow.
fn emit_mixed_cell_promote_to_hash_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_cell_promote_to_hash ---");
    emitter.label_global("__rt_mixed_cell_promote_to_hash");

    emitter.instruction("sub sp, sp, #48");                                     // reserve frame for cell, source array, hash, and saved fp/lr
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("cbz x0, __rt_mixed_cell_promote_to_hash_invalid");     // reject a missing boxed cell before reading its tag
    emitter.instruction("str x0, [sp, #0]");                                    // save the boxed Mixed cell being promoted
    emitter.instruction("ldr x9, [x0]");                                        // load the runtime payload tag before selecting its ownership path
    crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::ASSOC_ARRAY); // is the cell already an associative array?
    emitter.instruction("b.eq __rt_mixed_cell_promote_to_hash_hash");           // ensure and republish an installed hash before returning its borrow
    crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::INDEXED_ARRAY); // is the cell an indexed array eligible for promotion?
    emitter.instruction("b.ne __rt_mixed_cell_promote_to_hash_invalid");        // scalars and null cells are invalid key-sort receivers
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the indexed-array payload from the tag-4 cell
    emit_branch_if_null_container(
        emitter,
        "x0",
        "x9",
        "__rt_mixed_cell_promote_to_hash_invalid",
    );
    emitter.instruction("str x0, [sp, #8]");                                    // save the source array for the release after the copy
    emitter.instruction("bl __rt_array_to_hash");                               // build an owned hash from the indexed entries (payloads retained)
    emitter.instruction("bl __rt_hash_to_mixed");                               // box any raw scalar entries so the hash holds uniform Mixed cells
    emitter.instruction("str x0, [sp, #16]");                                   // save the promoted hash across the source release
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the boxed Mixed cell
    crate::emit_load_value_tag(emitter, "x10", crate::ValueTag::ASSOC_ARRAY); // identify the associative-array payload
    emitter.instruction("str x10, [x9]");                                       // retag the cell as an associative payload
    emitter.instruction("str x0, [x9, #8]");                                    // install the promoted hash into the cell payload
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the replaced indexed payload
    emitter.instruction("bl __rt_decref_array");                                // release the cell's reference to the replaced indexed array
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the promoted hash pointer
    emitter.instruction("b __rt_mixed_cell_promote_to_hash_done");              // skip the idempotent and invalid return paths after promotion

    emitter.label("__rt_mixed_cell_promote_to_hash_hash");
    emitter.instruction("ldr x0, [x0, #8]");                                    // borrow the already-installed hash payload from the tag-5 cell
    emit_branch_if_null_container(
        emitter,
        "x0",
        "x9",
        "__rt_mixed_cell_promote_to_hash_invalid",
    );
    emitter.instruction("bl __rt_hash_to_mixed");                               // COW-split and normalize entries while consuming the cell's old owner
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the Mixed cell clobbered by the COW helper call
    emitter.instruction("str x0, [x9, #8]");                                    // republish the unique normalized hash into the child cell
    emitter.instruction("b __rt_mixed_cell_promote_to_hash_done");              // return the borrow from the cell's current hash owner

    emitter.label("__rt_mixed_cell_promote_to_hash_invalid");
    emitter.instruction("mov x0, xzr");                                         // signal an invalid/missing Mixed array receiver to the EIR guard

    emitter.label("__rt_mixed_cell_promote_to_hash_done");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the installed hash in x0
}

/// Emits `__rt_mixed_new_empty_array_cell` for x86_64 (same contract as ARM64).
fn emit_mixed_new_empty_array_cell_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_new_empty_array_cell ---");
    emitter.label_global("__rt_mixed_new_empty_array_cell");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 16");                                         // reserve one slot for the fresh array pointer
    emitter.instruction("mov rdi, 0");                                          // request a zero-capacity indexed array (grown on demand)
    emitter.instruction("mov rsi, 8");                                          // autovivified arrays use 8-byte slots (boxed cells fit)
    emitter.instruction("call __rt_array_new");                                 // allocate the empty indexed array (refcount 1)
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the fresh array across the cell allocation
    emitter.instruction("mov rax, 24");                                         // mixed cells store tag plus two payload words
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::MIXED_KIND); // allocate and classify the mixed cell storage
    crate::emit_load_value_tag(emitter, "r10", crate::ValueTag::INDEXED_ARRAY);
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store the indexed-array tag at mixed[0]
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the fresh empty array
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // transfer the array's initial reference into the cell payload
    emitter.instruction("mov QWORD PTR [rax + 16], 0");                         // clear the unused high payload word
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the fresh boxed array cell in rax
}

/// Emits `__rt_mixed_cell_promote_to_hash` for x86_64.
///
/// Input: `rdi` = boxed Mixed cell with an indexed (tag 4) or hash (tag 5) payload.
/// Output: `rax` = the installed/borrowed hash payload, or zero for an invalid receiver.
fn emit_mixed_cell_promote_to_hash_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_cell_promote_to_hash ---");
    emitter.label_global("__rt_mixed_cell_promote_to_hash");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 32");                                         // reserve slots for cell, source array, and promoted hash
    emitter.instruction("test rdi, rdi");                                       // reject a missing boxed cell before reading its tag
    emitter.instruction("jz __rt_mixed_cell_promote_to_hash_invalid");          // route null cells to the controlled EIR type-error guard
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the boxed Mixed cell being promoted
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the runtime payload tag before selecting its ownership path
    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::ASSOC_ARRAY); // is the cell already an associative array?
    emitter.instruction("je __rt_mixed_cell_promote_to_hash_hash");             // ensure and republish an installed hash before returning its borrow
    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::INDEXED_ARRAY); // is the cell an indexed array eligible for promotion?
    emitter.instruction("jne __rt_mixed_cell_promote_to_hash_invalid");         // scalars and null cells are invalid key-sort receivers
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // load the indexed-array payload from the tag-4 cell
    emit_branch_if_null_container(
        emitter,
        "rdi",
        "r10",
        "__rt_mixed_cell_promote_to_hash_invalid",
    );
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // save the source array for the release after the copy
    emitter.instruction("call __rt_array_to_hash");                             // build an owned hash from the indexed entries (payloads retained)
    emitter.instruction("mov rdi, rax");                                        // pass the fresh hash to the Mixed-entry conversion helper
    emitter.instruction("call __rt_hash_to_mixed");                             // box any raw scalar entries so the hash holds uniform Mixed cells
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the promoted hash across the source release
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the boxed Mixed cell
    crate::emit_store_value_tag(emitter, "r10", 0, crate::ValueTag::ASSOC_ARRAY); // retag the cell as an associative payload
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // install the promoted hash into the cell payload
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the replaced indexed payload
    emitter.instruction("call __rt_decref_array");                              // release the cell's reference to the replaced indexed array
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the promoted hash pointer
    emitter.instruction("jmp __rt_mixed_cell_promote_to_hash_done");            // skip the idempotent and invalid return paths after promotion

    emitter.label("__rt_mixed_cell_promote_to_hash_hash");
    emitter.instruction("mov rax, QWORD PTR [rdi + 8]");                        // borrow the already-installed hash payload from the tag-5 cell
    emit_branch_if_null_container(
        emitter,
        "rax",
        "r10",
        "__rt_mixed_cell_promote_to_hash_invalid",
    );
    emitter.instruction("mov rdi, rax");                                        // pass the installed child hash to the Mixed-entry conversion helper
    emitter.instruction("call __rt_hash_to_mixed");                             // COW-split and normalize entries while consuming the cell's old owner
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the Mixed cell clobbered by the COW helper call
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // republish the unique normalized hash into the child cell
    emitter.instruction("jmp __rt_mixed_cell_promote_to_hash_done");            // return the borrow from the cell's current hash owner

    emitter.label("__rt_mixed_cell_promote_to_hash_invalid");
    emitter.instruction("xor rax, rax");                                        // signal an invalid/missing Mixed array receiver to the EIR guard

    emitter.label("__rt_mixed_cell_promote_to_hash_done");
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the installed hash in rax
}

/// Emits the AArch64 inline normalization prologue shared by all three helpers and by
/// `__rt_array_edge_value` (`array_first` / `array_last`).
///
/// Unwraps boxed Mixed cells until a bare container remains, then leaves the container
/// pointer in `x0`, its live element count in `x11`, and its heap kind in `x12`, or
/// branches to `invalid` when the input is not a live array or hash. Only `x9`-`x12` are
/// touched, so the caller's `x1`/`x2` argument registers survive.
pub fn emit_normalize_array_aarch64(emitter: &mut impl Emitter, prefix: &str, invalid: &str) {
    emitter.label(&format!("{}_norm", prefix));
    emitter.instruction(&format!("cbz x0, {}", invalid));                       // a null container is never positionable
    crate::abi::emit_load_int_immediate(
        emitter,
        "x9",
        crate::layout::NULL_SENTINEL,
    );
    emitter.instruction("cmp x0, x9");                                          // does the container carry the in-band null sentinel?
    emitter.instruction(&format!("b.eq {}", invalid));                          // sentinel-null containers are never positionable
    crate::heap_kind::emit_load_metadata(emitter, "x9", "x0");
    emitter.instruction("and x9, x9, #0xff");                                   // isolate the low-byte heap kind
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::MIXED_KIND); // is the container a boxed mixed cell?
    emitter.instruction(&format!("b.eq {}_unbox", prefix));                     // mixed cells are unwrapped before anything else
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::ARRAY_KIND); // is the container an indexed array?
    emitter.instruction(&format!("b.eq {}_live", prefix));                      // indexed arrays keep their count at header word 0
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::HASH_KIND); // is the container an associative hash?
    emitter.instruction(&format!("b.eq {}_live", prefix));                      // hashes also keep their count at header word 0
    emitter.instruction(&format!("b {}", invalid));                             // any other kind is not iterable here
    emitter.label(&format!("{}_unbox", prefix));
    emitter.instruction("ldr x10, [x0]");                                       // load the boxed mixed value tag
    crate::emit_compare_value_tag(emitter, "x10", crate::ValueTag::INDEXED_ARRAY); // does the cell box an indexed array?
    emitter.instruction(&format!("b.eq {}_unwrap", prefix));                    // unwrap indexed array payloads
    crate::emit_compare_value_tag(emitter, "x10", crate::ValueTag::ASSOC_ARRAY); // does the cell box an associative array?
    emitter.instruction(&format!("b.ne {}", invalid));                          // non-array mixed payloads are never positionable
    emitter.label(&format!("{}_unwrap", prefix));
    emitter.instruction("ldr x0, [x0, #8]");                                    // unbox the container pointer from mixed[8]
    emitter.instruction(&format!("b {}_norm", prefix));                         // re-normalize in case the payload nests another cell
    emitter.label(&format!("{}_live", prefix));
    emitter.instruction("mov x12, x9");                                         // x12 = heap kind (2 = indexed, 3 = hash)
    emitter.instruction("ldr x11, [x0, #0]");                                   // x11 = live element count from header word 0
}

/// Emits the x86_64 inline normalization prologue shared by all three helpers and by
/// `__rt_array_edge_value` (`array_first` / `array_last`).
///
/// Unwraps boxed Mixed cells until a bare container remains, then leaves the container
/// pointer in `rdi` and its live element count in `r11`, or branches to `invalid`. Only
/// `rax`, `r10` and `r11` are touched, so the caller's `rsi`/`rdx` argument registers
/// survive; callers that need the heap kind reload the header byte after the check.
pub fn emit_normalize_array_x86_64(emitter: &mut impl Emitter, prefix: &str, invalid: &str) {
    emitter.label(&format!("{}_norm", prefix));
    emitter.instruction("test rdi, rdi");                                       // is the container pointer null?
    emitter.instruction(&format!("je {}", invalid));                            // a null container is never positionable
    crate::abi::emit_load_int_immediate(
        emitter,
        "r10",
        crate::layout::NULL_SENTINEL,
    );
    emitter.instruction("cmp rdi, r10");                                        // does the container carry the in-band null sentinel?
    emitter.instruction(&format!("je {}", invalid));                            // sentinel-null containers are never positionable
    crate::heap_kind::emit_load_kind_byte(emitter, "eax", "rdi");
    crate::heap_kind::emit_compare_kind(emitter, "eax", crate::layout::MIXED_KIND); // is the container a boxed mixed cell?
    emitter.instruction(&format!("je {}_unbox", prefix));                       // mixed cells are unwrapped before anything else
    crate::heap_kind::emit_compare_kind(emitter, "eax", crate::layout::ARRAY_KIND); // is the container an indexed array?
    emitter.instruction(&format!("je {}_live", prefix));                        // indexed arrays keep their count at header word 0
    crate::heap_kind::emit_compare_kind(emitter, "eax", crate::layout::HASH_KIND); // is the container an associative hash?
    emitter.instruction(&format!("je {}_live", prefix));                        // hashes also keep their count at header word 0
    emitter.instruction(&format!("jmp {}", invalid));                           // any other kind is not iterable here
    emitter.label(&format!("{}_unbox", prefix));
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the boxed mixed value tag
    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::INDEXED_ARRAY); // does the cell box an indexed array?
    emitter.instruction(&format!("je {}_unwrap", prefix));                      // unwrap indexed array payloads
    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::ASSOC_ARRAY); // does the cell box an associative array?
    emitter.instruction(&format!("jne {}", invalid));                           // non-array mixed payloads are never positionable
    emitter.label(&format!("{}_unwrap", prefix));
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // unbox the container pointer from mixed[8]
    emitter.instruction(&format!("jmp {}_norm", prefix));                       // re-normalize in case the payload nests another cell
    emitter.label(&format!("{}_live", prefix));
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // r11 = live element count from header word 0
}

/// Acquires the native result before its container can unlink or replace the source entry.
/// The dereferenced tag and payload arrive in the ordinary Mixed unbox registers.
pub fn emit_acquire_entry_result(emitter: &mut impl Emitter, box_value: &str, owned: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::MIXED); // a nested Mixed already has its own cell
            emitter.instruction(&format!("b.ne {box_value}"));                  // box a concrete payload
            emitter.instruction("mov x0, x1");                                  // acquire an independent owner of the existing cell
        }
        Arch::X86_64 => {
            crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::MIXED); // a nested Mixed already has its own cell
            emitter.instruction(&format!("jne {box_value}"));                   // box a concrete payload
            emitter.instruction("mov rax, rdi");                                // acquire an independent owner of the existing cell
        }
    }
    emitter.emit_call_label("__rt_incref");
    emitter.emit_jump(owned);
    emitter.label(box_value);
    emitter.emit_call_label("__rt_mixed_from_value");
    emitter.label(owned);
}

/// Acquires an entry owner before unlinking and publishes it in a frame slot.
pub fn emit_take_entry_to_frame(
    emitter: &mut impl Emitter,
    box_value: &str,
    owned: &str,
    destination: usize,
) {
    emit_acquire_entry_result(emitter, box_value, owned);
    let result = emitter.int_result_reg();
    emitter.store_at_offset(result, destination);
}

/// Acquires an entry owner before unlinking and publishes it through an addressed out-slot.
pub fn emit_take_entry_to_out_slot(
    emitter: &mut impl Emitter,
    box_value: &str,
    owned: &str,
    out_slot_pointer: usize,
) {
    emit_acquire_entry_result(emitter, box_value, owned);
    let result = emitter.int_result_reg();
    let destination = emitter.int_arg_reg_name(1);
    emitter.load_at_offset(destination, out_slot_pointer);
    emitter.emit_store_to_address(result, destination, 0);
}

/// Transfers a newly filled hash into its Mixed cell before retiring the displaced hash.
pub fn emit_publish_hash_replacement(emitter: &mut impl Emitter, cell_slot: usize, old_slot: usize) {
    let cell = if emitter.arch() == Arch::AArch64 { "x9" } else { "r10" };
    let result = emitter.int_result_reg();
    emitter.load_at_offset(cell, cell_slot);
    emitter.emit_store_to_address(result, cell, 8);
    emitter.load_at_offset(result, old_slot);
    emitter.emit_call_label("__rt_decref_hash");
}
