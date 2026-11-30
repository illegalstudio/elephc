//! Purpose:
//! Selects shared nullable-reference hash writes before copy-on-write consumes the caller's owner.
//!
//! Called from:
//! - The framed entry of both target variants of `__rt_hash_set`.
//!
//! Key details:
//! - Ordinary unique hashes avoid an extra lookup.
//! - Shape12 writes leave the marker and hash unchanged, so their existing writer can run before COW.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::callable_invoker_args::{INVOKER_ARG_REF_CELL_TAG, INVOKER_ARG_TAGGED_SCALAR_SOURCE};
use elephc_memoir::hash_layout::{self, EntryField};

/// Routes a shared hash's shape12 marker to its validating writer before cloning any storage.
pub(super) fn emit_shared_tagged_reference_selection(emitter: &mut Emitter) {
    let done = "__rt_hash_set_reference_layout_selected";
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {done}"));                    // a missing table cannot contain an existing reference marker
            elephc_memoir::values::scalar_storage::emit_load_null_sentinel(emitter, "x9");
            emitter.instruction("cmp x0, x9");                                  // a sentinel table has no heap header to inspect
            emitter.instruction(&format!("b.eq {done}"));                       // preserve the existing null-container normalization path
            elephc_memoir::values::hash_ensure_unique::emit_branch_if_at_most_one_logical_owner(emitter, done);
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction(&format!("cbz x4, {done}"));                    // an absent key cannot write through a marker
            hash_layout::emit_load_entry_field(emitter, "x9", "x4", EntryField::ValueTag);
            elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::MIXED);                                  // invoker markers inhabit boxed Mixed hash entries
            emitter.instruction(&format!("b.ne {done}"));                       // preserve ordinary value and managed-reference updates
            hash_layout::emit_load_entry_field(emitter, "x14", "x4", EntryField::ValueLow);
            emitter.instruction(&format!("cbz x14, {done}"));                   // empty Mixed slots do not expose caller storage
            elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x14");
            emitter.instruction(&format!("cmp x9, #{INVOKER_ARG_REF_CELL_TAG}")); // ordinary boxes do not alias a caller slot
            emitter.instruction(&format!("b.ne {done}"));                       // leave their ownership with the ordinary setter
            elephc_memoir::layout::emit_load_mixed_high(emitter, "x9", "x14");
            emitter.instruction(&format!("cmp x9, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // only inline nullable integers use the new refusal path
            emitter.instruction("b.eq __rt_hash_set_invoker_reference_tagged"); // validate and write the cell before any hash-owner transfer
            emitter.label(done);
            emitter.instruction("ldr x0, [sp]");                                // restore the original table for normal COW and null normalization
            emitter.instruction("ldr x9, [sp, #56]");                           // restore the selected-payload mode after lookup scratch use
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // a missing table cannot contain an existing reference marker
            emitter.instruction(&format!("jz {done}"));                         // preserve null-table allocation without probing metadata
            elephc_memoir::values::scalar_storage::emit_load_null_sentinel(emitter, "r11");
            emitter.instruction("cmp rdi, r11");                                // a sentinel table has no heap header to inspect
            emitter.instruction(&format!("je {done}"));                         // preserve the existing null-container normalization path
            elephc_memoir::values::hash_ensure_unique::emit_branch_if_at_most_one_logical_owner(emitter, done);
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction("test r8, r8");                                 // an absent key cannot write through a marker
            emitter.instruction(&format!("jz {done}"));                         // preserve ordinary insertion into the hash
            hash_layout::emit_load_entry_field(emitter, "r10", "r8", EntryField::ValueTag);
            elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::MIXED); // inspect the original entry rather than its dereferenced value
            emitter.instruction(&format!("jne {done}"));                        // preserve ordinary value and managed-reference updates
            hash_layout::emit_load_entry_field(emitter, "r14", "r8", EntryField::ValueLow);
            emitter.instruction("test r14, r14");                               // empty Mixed slots do not expose caller storage
            emitter.instruction(&format!("jz {done}"));                         // leave their ownership with the ordinary setter
            elephc_memoir::layout::emit_load_mixed_tag(emitter, "r10", "r14");
            emitter.instruction(&format!("cmp r10, {INVOKER_ARG_REF_CELL_TAG}")); // ordinary boxes do not alias a caller slot
            emitter.instruction(&format!("jne {done}"));                        // only a descriptor marker can select its caller storage
            elephc_memoir::layout::emit_load_mixed_high(emitter, "r10", "r14");
            emitter.instruction(&format!("cmp r10, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // recognize inline nullable-integer storage
            emitter.instruction("je __rt_hash_set_invoker_reference_tagged_x"); // validate and write the cell before any hash-owner transfer
            emitter.label(done);
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // restore the original table for normal COW and null normalization
            emitter.instruction("mov r10, QWORD PTR [rbp - 64]");               // restore the selected-payload mode after lookup scratch use
        }
    }
}
