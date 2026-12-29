//! Purpose:
//! Emits the `__rt_hash_set`, `__rt_hash_ensure_unique` runtime helper assembly for hash set.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - The compiler runtime adapter for native hash assignment.
//!
//! Key details:
//! - Hash helpers must normalize PHP keys and preserve bucket layout, ownership, and iteration conventions.
//! - An ordinary overwrite stores the replacement BEFORE releasing the old value and never
//!   touches the table afterwards: the release can run a destructor that reads, grows or
//!   replaces the table, as PHP's own assignment order allows.
//! - The probe never stops at a tombstone: only an empty slot (or having probed every slot)
//!   proves the key absent, and the new entry then takes the FIRST non-live slot of the chain
//!   so tombstones are reused instead of accumulating.
//! - When that walk reached min(256, max(8, capacity / 4)) slots and the chosen slot is a
//!   tombstone, the entries are rebuilt without tombstones (`__rt_hash_compact`) and the write
//!   restarts from the hash. A compacted table has no tombstone, so the restart cannot compact
//!   again. The ceiling keeps the walk short on large tables; a rebuild costs O(capacity) and
//!   needs about a fifth of the slots to have turned into tombstones first, so it amortizes.
//! - `__rt_hash_set` is the PHP element-assignment entry point. Overwriting an entry that
//!   carries runtime value tag 11 writes through its managed reference cell: the previous cell
//!   payload is released and the replacement is published to every alias in the set, so a live
//!   `&$v` is never detached by `$a[$k] = x`.
//! - A Mixed-valued variadic argument hash can instead contain a boxed invoker marker. Its outer
//!   entry tag is 7 and its inner tag is 11. Updates write through the marker's caller-storage
//!   pointer while leaving the argument container intact.
//! - `__rt_hash_set_value` is the bucket-replacing sibling for array-building helpers whose
//!   destination was cloned from a user array. It detaches a reference entry first, matching
//!   `zend_hash_update`, so building a new array never mutates the array it was copied from.
//! - `__rt_hash_set_shared` is restricted to a pending append selected before a diagnostic
//!   callback. It preserves the exact payload retained by a surviving child copy.
//! - `__rt_hash_set_owned_refusal` keeps ordinary COW and retires only the separate helper
//!   owner when a mixed-key storeback refuses a nullable-reference assignment.

use super::{hash_bucket, hash_set_reference_layout, hash_write_guard};
use crate::hash_layout::{self, EntryField};
use crate::reference_cells::{
    invoker_marker::{self, INVOKER_ARG_REF_CELL_TAG, INVOKER_ARG_TAGGED_SCALAR_SOURCE},
    mixed_payload,
};
use crate::{Arch, Emitter};

mod persistent_references;

/// hash_set: insert or update a normalized int/string key-value pair in the hash table.
/// Grows the table automatically if load factor exceeds 75%, persists newly
/// inserted string keys, and releases overwritten heap-backed values on update.
/// Input:  x0=hash_table_ptr, x1=key_lo, x2=key_hi (-1 means integer key), x3=value_lo, x4=value_hi, x5=value_tag
/// Output: x0=hash_table_ptr (may differ if table was reallocated)
pub fn emit_hash_set<E: Emitter>(emitter: &mut E, emit_refusal: fn(&mut E)) {
    if emitter.arch() == Arch::X86_64 {
        emit_hash_set_linux_x86_64(emitter, emit_refusal);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: hash_set ---");
    emitter.label_global("__rt_hash_set");
    emitter.instruction("mov x9, #0");                                          // ordinary writes retain the hash COW boundary
    emitter.instruction("b __rt_hash_set_entry");                               // share insertion and update machinery
    emitter.label_global("__rt_hash_set_shared");
    emitter.instruction("mov x9, #1");                                          // pending append mutates its pre-callback selected payload
    emitter.instruction("b __rt_hash_set_entry");                               // keep selected-payload mode distinct from exceptional owner retirement
    emitter.label_global("__rt_hash_set_owned_refusal");
    emitter.instruction("mov x9, #2");                                          // a mixed-key caller supplied a separate owner to retire on refusal
    emitter.label_shared("__rt_hash_set_entry");

    // -- set up stack frame, save all inputs --
    // Stack layout:
    //   [sp, #0]  = hash_table_ptr (x0)
    //   [sp, #8]  = key_ptr (x1)
    //   [sp, #16] = key_len (x2)
    //   [sp, #24] = value_lo (x3)
    //   [sp, #32] = value_hi (x4)
    //   [sp, #40] = value_tag (x5)
    //   [sp, #48] = probe index (saved across calls)
    //   [sp, #56] = selected shared-payload mode
    //   [sp, #64] = saved x29
    //   [sp, #72] = saved x30
    emitter.instruction("sub sp, sp, #80");                                     // allocate 80 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // set up new frame pointer
    emitter.instruction("str x1, [sp, #8]");                                    // save key_ptr
    emitter.instruction("str x2, [sp, #16]");                                   // save key_len
    emitter.instruction("str x3, [sp, #24]");                                   // save value_lo
    emitter.instruction("str x4, [sp, #32]");                                   // save value_hi
    emitter.instruction("str x5, [sp, #40]");                                   // save value_tag
    emitter.instruction("str x9, [sp, #56]");                                   // preserve the pending-append selection mode
    emitter.instruction("str x0, [sp, #0]");                                    // save the candidate hash table before null normalization
    hash_set_reference_layout::emit_shared_tagged_reference_selection(emitter);
    emitter.instruction("cbnz x0, __rt_hash_set_have_table");                   // a live table skips the null-hash allocation
    emitter.instruction("mov x0, #4");                                          // allocate a four-entry hash for a null dynamic-property slot
    emitter.instruction("ldr x1, [sp, #40]");                                   // preserve the caller's value tag as the hash value type
    emitter.instruction("bl __rt_hash_new");                                    // create the missing hash table
    emitter.instruction("str x0, [sp, #0]");                                    // publish the freshly allocated table
    emitter.label("__rt_hash_set_have_table");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the candidate table
    emitter.instruction("tbnz x9, #0, __rt_hash_set_ready");                    // only selected-payload mode bypasses the ordinary COW boundary
    emitter.instruction("bl __rt_hash_ensure_unique");                          // split ordinary shared hash tables before mutation
    emitter.label("__rt_hash_set_ready");
    emitter.instruction("str x0, [sp, #0]");                                    // save the unique hash_table_ptr

    crate::values::hash_bucket_write::emit_aarch64(emitter);
    emitter.instruction("b __rt_hash_set_done");                                // done inserting

    // -- update existing entry's value --
    emitter.label("__rt_hash_set_update");
    hash_write_guard::emit_claim_hash_set_update(emitter);
    hash_layout::emit_load_entry_field(emitter, "x13", "x12", EntryField::ValueTag);
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::MIXED); // can this Mixed entry contain an invoker reference marker?
    emitter.instruction("b.ne __rt_hash_set_check_reference");                  // concrete entries cannot contain the boxed marker shape
    hash_layout::emit_load_entry_field(emitter, "x14", "x12", EntryField::ValueLow);
    emitter.instruction("cbz x14, __rt_hash_set_check_reference");              // a null Mixed handle is an ordinary overwrite
    crate::layout::emit_load_mixed_tag(emitter, "x15", "x14");
    emitter.instruction(&format!("cmp x15, #{}", INVOKER_ARG_REF_CELL_TAG));    // does this box alias caller storage for a ref argument?
    emitter.instruction("b.eq __rt_hash_set_invoker_reference_write");          // preserve the marker and write through to its caller local
    persistent_references::emit_probe(emitter);
    emitter.label("__rt_hash_set_check_reference");
    emitter.instruction(&format!("cmp x13, #{}", INVOKER_ARG_REF_CELL_TAG));    // does the existing entry belong to a PHP reference set?
    emitter.instruction("b.eq __rt_hash_set_reference_write");                  // reference entries are written through, never detached
    hash_bucket::emit_replace_owned_payload(emitter);

    // -- write through a boxed descriptor-invoker marker stored in a Mixed hash entry --
    persistent_references::emit_write(emitter);
    emitter.label("__rt_hash_set_invoker_reference_write");
    crate::layout::emit_load_mixed_high(emitter, "x15", "x14");
    crate::emit_compare_value_tag(emitter, "x15", crate::ValueTag::MIXED);                                         // does the caller local hold a boxed Mixed handle?
    emitter.instruction("b.ne __rt_hash_set_invoker_reference_raw");            // concrete caller slots receive their native payload words
    emitter.instruction("ldr x13, [sp, #40]");                                  // load the replacement runtime value tag
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::MIXED);                                         // is the replacement already an owned boxed Mixed cell?
    emitter.instruction("b.eq __rt_hash_set_invoker_reference_mixed_ready");    // owned Mixed values can transfer directly to caller storage
    emitter.instruction("mov x0, x13");                                         // pass the replacement runtime tag to the owned-box helper
    emitter.instruction("ldr x1, [sp, #24]");                                   // pass the replacement low payload word
    emitter.instruction("ldr x2, [sp, #32]");                                   // pass the replacement high payload word
    emitter.instruction("bl __rt_hash_to_mixed_box_owned");                     // consume the replacement into one owned Mixed cell
    emitter.instruction("str x0, [sp, #24]");                                   // save the boxed replacement across entry reconstruction
    emitter.label("__rt_hash_set_invoker_reference_mixed_ready");
    emitter.instruction("ldr x5, [sp, #0]");                                    // reload the hash table after optional boxing
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the current probe index
    hash_layout::emit_entry_address(emitter, "x12", "x5", "x9");
    hash_layout::emit_load_entry_field(emitter, "x14", "x12", EntryField::ValueLow);
    crate::layout::emit_load_mixed_low(emitter, "x14", "x14");
    mixed_payload::follow_mixed_reference_slot(
        emitter, "x14", "x13", "x15", "__rt_hash_set_invoker_phpref_payload",
    );
    mixed_payload::emit_publish_staged_payload(
        emitter, "x14", "x13", "[sp, #24]", None,
    );
    emitter.instruction("bl __rt_decref_mixed");                                // retire the previous caller-local Mixed owner
    emitter.instruction("b __rt_hash_set_done");                                // the argument hash still owns the unchanged marker wrapper

    emitter.label("__rt_hash_set_invoker_reference_raw");
    emitter.instruction(&format!("cmp x15, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // source shape12 stores a nullable integer payload and tag
    emitter.instruction("b.eq __rt_hash_set_invoker_reference_tagged");         // decode boxed replacements before publishing both words
    crate::layout::emit_load_mixed_low(emitter, "x14", "x14");
    mixed_payload::emit_publish_staged_payload(
        emitter, "x14", "x13", "[sp, #24]", Some("[sp, #32]"),
    );
    mixed_payload::emit_retire_displaced_raw_payload(
        emitter, "x15", "__rt_hash_set_invoker_reference_release_any",
        "__rt_hash_set_invoker_reference_release_callable", "__rt_hash_set_done",
    );

    emitter.label("__rt_hash_set_invoker_reference_tagged");
    crate::layout::emit_load_mixed_low(emitter, "x14", "x14");
    emitter.instruction("ldr x0, [sp, #40]");                                   // inspect the replacement PHP representation
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::MIXED); // a Mixed replacement owns a box that must be decoded
    emitter.instruction("b.eq __rt_hash_set_invoker_reference_tagged_box");     // preserve the boxed value until both words are published
    invoker_marker::emit_tagged_scalar_ref_assignment_guard(
        emitter, "x0", "__rt_hash_set_invoker_reference_tagged_valid",
        "__rt_hash_set_invoker_reference_tagged_invalid",
    );
    emitter.label("__rt_hash_set_invoker_reference_tagged_invalid");
    emitter.instruction("ldr x1, [sp, #24]");                                   // consume the rejected direct payload with its original PHP tag
    emitter.instruction("ldr x2, [sp, #32]");                                   // preserve string lengths and other high words during cleanup
    emitter.emit_call_label("__rt_hash_to_mixed_box_owned");
    emit_refusal(emitter);
    emitter.label("__rt_hash_set_invoker_reference_tagged_valid");
    emitter.instruction("ldr x1, [sp, #24]");                                   // load the direct nullable-integer payload
    mixed_payload::emit_publish_payload_pair(emitter, "x14", "x1", "x0");
    emitter.instruction("b __rt_hash_set_done");                                // the marker remains owned by the argument hash
    emitter.label("__rt_hash_set_invoker_reference_tagged_box");
    emitter.instruction("ldr x0, [sp, #24]");                                   // load the replacement box owned by this write
    emitter.emit_push_reg_pair("x0", "x14");
    emitter.emit_call_label("__rt_mixed_unbox");
    invoker_marker::emit_tagged_scalar_ref_assignment_guard(
        emitter, "x0", "__rt_hash_set_invoker_reference_tagged_box_valid",
        "__rt_hash_set_invoker_reference_tagged_box_invalid",
    );
    emitter.label("__rt_hash_set_invoker_reference_tagged_box_invalid");
    emitter.emit_pop_reg_pair("x0", "x14");
    emit_refusal(emitter);
    emitter.label("__rt_hash_set_invoker_reference_tagged_box_valid");
    emitter.emit_load_temporary_stack_slot("x14", 8);
    mixed_payload::emit_publish_payload_pair(emitter, "x14", "x1", "x0");
    emitter.emit_pop_reg_pair("x0", "x14");
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.instruction("b __rt_hash_set_done");                                // retire the consumed box without changing marker identity

    // -- write through an existing PHP reference set instead of replacing the entry --
    emitter.label("__rt_hash_set_reference_write");
    emitter.instruction("ldr x13, [sp, #40]");                                  // load the replacement runtime value tag
    crate::emit_compare_value_tag(emitter, "x13", crate::ValueTag::MIXED);                                         // is the replacement already an owned boxed Mixed cell?
    emitter.instruction("b.eq __rt_hash_set_reference_release");                // an owned box transfers straight into the reference cell
    emitter.instruction("mov x0, x13");                                         // pass the replacement runtime value tag to the owned-box helper
    emitter.instruction("ldr x1, [sp, #24]");                                   // pass the replacement low payload word to the owned-box helper
    emitter.instruction("ldr x2, [sp, #32]");                                   // pass the replacement high payload word to the owned-box helper
    emitter.instruction("bl __rt_hash_to_mixed_box_owned");                     // box the replacement without adding a retain
    emitter.instruction("str x0, [sp, #24]");                                   // save the boxed replacement as the new reference payload

    emitter.label("__rt_hash_set_reference_release");
    emitter.instruction("ldr x5, [sp, #0]");                                    // reload hash table pointer after the boxing helper
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload probe index after the boxing helper
    hash_layout::emit_entry_address(emitter, "x12", "x5", "x9");
    hash_layout::emit_load_entry_field(emitter, "x9", "x12", EntryField::ValueLow);
    emitter.instruction("ldr x13, [sp, #24]");                                  // load the boxed replacement payload
    // A reference shared with a global points through a persistent wrapper.
    crate::reference_cells::mixed_payload::follow_mixed_reference_slot(
        emitter, "x9", "x10", "x11", "__rt_hash_set_reference_payload",
    );
    crate::reference_cells::emit_replace_boxed_child(emitter, "x9", "x13", "x10");
    emitter.instruction("b __rt_hash_set_done");                                // value_lo, value_hi and value_tag keep describing the cell

    emitter.label("__rt_hash_set_write_value");
    hash_bucket::emit_publish_payload(emitter);

    // -- tear down stack frame and return --
    emitter.label("__rt_hash_set_done");
    emitter.instruction("ldr x0, [sp, #0]");                                    // return table pointer (may be new after grow)
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller

    emit_hash_set_value_aarch64(emitter);
}

/// Emits the ARM64 `__rt_hash_set_value`, the bucket-replacing sibling of `__rt_hash_set`.
///
/// Same ABI as `__rt_hash_set`. The difference is the reference rule: this entry point DETACHES
/// an existing reference entry instead of writing through it, which is what an array-building
/// helper needs when it populates a destination that was cloned from a user array. The clone
/// shares its reference cells with the source, so writing through would mutate the source too.
///
/// Copy-on-write runs first so the detach can never touch a table another owner still shares,
/// and the unique table is what the tail call to `__rt_hash_set` then updates.
fn emit_hash_set_value_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_set_value ---");
    emitter.label_global("__rt_hash_set_value");
    emitter.instruction("sub sp, sp, #64");                                     // reserve slots for the forwarded arguments and the unique table
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the detach frame
    emitter.instruction("str x1, [sp, #0]");                                    // save key_lo across the split and probe
    emitter.instruction("str x2, [sp, #8]");                                    // save key_hi across the split and probe
    emitter.instruction("str x3, [sp, #16]");                                   // save value_lo across the split and probe
    emitter.instruction("str x4, [sp, #24]");                                   // save value_hi across the split and probe
    emitter.instruction("str x5, [sp, #32]");                                   // save value_tag across the split and probe
    emitter.instruction("bl __rt_hash_ensure_unique");                          // split a shared table before detaching anything in it
    emitter.instruction("str x0, [sp, #40]");                                   // save the unique table pointer
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload key_lo for the entry probe
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload key_hi for the entry probe
    emitter.instruction("bl __rt_hash_get");                                    // x0 = found, x4 = matching entry address
    emitter.instruction("cbz x0, __rt_hash_set_value_forward");                 // a missing key is an ordinary insert
    hash_layout::emit_load_entry_field(emitter, "x9", "x4", EntryField::ValueTag);
    persistent_references::emit_value_detach_probe(emitter);
    hash_bucket::emit_detach_reference_owner(emitter);
    emitter.label("__rt_hash_set_value_forward");
    emitter.instruction("ldr x0, [sp, #40]");                                   // forward the unique table pointer
    emitter.instruction("ldr x1, [sp, #0]");                                    // forward key_lo
    emitter.instruction("ldr x2, [sp, #8]");                                    // forward key_hi
    emitter.instruction("ldr x3, [sp, #16]");                                   // forward value_lo
    emitter.instruction("ldr x4, [sp, #24]");                                   // forward value_hi
    emitter.instruction("ldr x5, [sp, #32]");                                   // forward value_tag
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the detach frame
    emitter.instruction("b __rt_hash_set");                                     // the entry is now ordinary, so the shared path applies
}

/// Emits the x86_64 Linux implementation of `__rt_hash_set`.
///
/// Implements the same linear-probe insert-or-update algorithm as the ARM64
/// variant using the SystemV AMD64 ABI: rdi=hash_table_ptr, rsi=key_ptr,
/// rdx=key_len, rcx=value_lo, r8=value_hi, r9=value_tag. Returns the table
/// pointer (possibly new after grow) in rax. Preserves r12/r13/r14 as
/// callee-saved registers; all other caller-saved regs are clobbered.
fn emit_hash_set_linux_x86_64<E: Emitter>(emitter: &mut E, emit_refusal: fn(&mut E)) {
    emitter.blank();
    emitter.comment("--- runtime: hash_set ---");
    emitter.label_global("__rt_hash_set");
    emitter.instruction("xor r10d, r10d");                                      // ordinary writes retain the hash COW boundary
    emitter.instruction("jmp __rt_hash_set_x86_entry");                         // share insertion and update machinery
    emitter.label_global("__rt_hash_set_shared");
    emitter.instruction("mov r10d, 1");                                         // pending append mutates its pre-callback selected payload
    emitter.instruction("jmp __rt_hash_set_x86_entry");                         // keep selected-payload mode independent from refusal ownership
    emitter.label_global("__rt_hash_set_owned_refusal");
    emitter.instruction("mov r10d, 2");                                         // identify the caller's extra destination owner on nullable refusal
    emitter.label("__rt_hash_set_x86_entry");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving hash-insert spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the saved table/key/value tuple
    emitter.instruction("sub rsp, 96");                                         // reserve local storage plus callee-saved register spills while keeping nested calls 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 72], r12");                       // preserve r12 because SysV requires callees to restore it before returning
    emitter.instruction("mov QWORD PTR [rbp - 80], r13");                       // preserve r13 because the hash probe logic reuses it as a long-lived scratch register
    emitter.instruction("mov QWORD PTR [rbp - 88], r14");                       // preserve r14 because the insertion-order linker uses it as a callee-saved scratch register
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the hash-table pointer across helper calls and probe iterations
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the incoming key pointer across helper calls and probe iterations
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the incoming key length across helper calls and probe iterations
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save the low payload word across the probe and optional update paths
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save the high payload word across the probe and optional update paths
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // save the runtime value tag across the probe and optional update paths
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");                       // preserve the pending-append selection mode
    hash_set_reference_layout::emit_shared_tagged_reference_selection(emitter);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the candidate hash-table pointer before null normalization
    emitter.instruction("test rdi, rdi");                                       // is the dynamic-property hash slot still null?
    emitter.instruction("jnz __rt_hash_set_x86_have_table");                    // a live table skips the null-hash allocation
    emitter.instruction("mov rdi, 4");                                          // allocate a four-entry hash for a null dynamic-property slot
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // preserve the caller's value tag as the hash value type
    emitter.instruction("call __rt_hash_new");                                  // create the missing hash table
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // publish the freshly allocated table
    emitter.instruction("mov rdi, rax");                                        // keep the new table as the mutation target
    emitter.label("__rt_hash_set_x86_have_table");
    emitter.instruction("mov rax, rdi");                                        // selected mode returns the original table without a COW helper call
    emitter.instruction("test r10, 1");                                         // only pending-append selection bypasses COW
    emitter.instruction("jnz __rt_hash_set_x86_ready");                         // yes, preserve that exact payload identity
    emitter.instruction("call __rt_hash_ensure_unique");                        // split ordinary shared associative arrays before mutation
    emitter.label("__rt_hash_set_x86_ready");
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the unique hash-table pointer that subsequent probe logic must mutate

    crate::values::hash_bucket_write::emit_x86_64(emitter);
    emitter.instruction("mov rax, r10");                                        // return the original hash-table pointer after a successful insertion
    emitter.instruction("mov r14, QWORD PTR [rbp - 88]");                       // restore the caller's r14 before leaving the hash-set helper
    emitter.instruction("mov r13, QWORD PTR [rbp - 80]");                       // restore the caller's r13 before leaving the hash-set helper
    emitter.instruction("mov r12, QWORD PTR [rbp - 72]");                       // restore the caller's r12 before leaving the hash-set helper
    emitter.instruction("add rsp, 96");                                         // release the local spill area that held the saved table/key/value tuple
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning to the insertion caller
    emitter.instruction("ret");                                                 // return to the caller with the hash-table pointer in rax

    emitter.label("__rt_hash_set_update");
    hash_write_guard::emit_claim_hash_set_update(emitter);
    hash_layout::emit_load_entry_field(emitter, "r13", "r12", EntryField::ValueTag);
    crate::emit_compare_value_tag(emitter, "r13", crate::ValueTag::MIXED); // can this Mixed entry contain an invoker reference marker?
    emitter.instruction("jne __rt_hash_set_check_reference_x");                 // concrete entries cannot contain the boxed marker shape
    hash_layout::emit_load_entry_field(emitter, "r14", "r12", EntryField::ValueLow);
    emitter.instruction("test r14, r14");                                       // guard the boxed marker dereference
    emitter.instruction("jz __rt_hash_set_check_reference_x");                  // a null Mixed handle is an ordinary overwrite
    crate::layout::emit_load_mixed_tag(emitter, "r11", "r14");
    emitter.instruction(&format!("cmp r11, {}", INVOKER_ARG_REF_CELL_TAG));     // does this box alias caller storage for a ref argument?
    emitter.instruction("je __rt_hash_set_invoker_reference_write_x");          // preserve the marker and write through to its caller local
    persistent_references::emit_probe(emitter);
    emitter.label("__rt_hash_set_check_reference_x");
    emitter.instruction(&format!("cmp r13, {}", INVOKER_ARG_REF_CELL_TAG));     // does the existing entry belong to a PHP reference set?
    emitter.instruction("je __rt_hash_set_reference_write_x");                  // reference entries are written through, never detached
    hash_bucket::emit_replace_owned_payload(emitter);

    persistent_references::emit_write(emitter);
    emitter.label("__rt_hash_set_invoker_reference_write_x");
    crate::layout::emit_load_mixed_high(emitter, "r13", "r14");
    crate::emit_compare_value_tag(emitter, "r13", crate::ValueTag::MIXED);                                          // does the caller local hold a boxed Mixed handle?
    emitter.instruction("jne __rt_hash_set_invoker_reference_raw_x");           // concrete caller slots receive their native payload words
    crate::emit_compare_value_tag(emitter, "QWORD PTR [rbp - 48]", crate::ValueTag::MIXED);                         // is the replacement already an owned boxed Mixed cell?
    emitter.instruction("je __rt_hash_set_invoker_reference_mixed_ready_x");    // owned Mixed values can transfer directly to caller storage
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // pass the replacement runtime tag to the owned-box helper
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // pass the replacement low payload word
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // pass the replacement high payload word
    emitter.instruction("call __rt_hash_to_mixed_x86_box_owned");               // consume the replacement into one owned Mixed cell
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the boxed replacement across entry reconstruction
    emitter.label("__rt_hash_set_invoker_reference_mixed_ready_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the hash table after optional boxing
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the current probe index
    hash_layout::emit_entry_address(emitter, "r12", "r10", "r11");
    hash_layout::emit_load_entry_field(emitter, "r14", "r12", EntryField::ValueLow);
    crate::layout::emit_load_mixed_low(emitter, "r14", "r14");
    mixed_payload::follow_mixed_reference_slot(
        emitter, "r14", "r10", "r11", "__rt_hash_set_invoker_phpref_payload_x",
    );
    mixed_payload::emit_publish_staged_payload(
        emitter, "r14", "r13", "[rbp - 32]", None,
    );
    emitter.instruction("call __rt_decref_mixed");                              // retire the previous caller-local Mixed owner
    emitter.instruction("jmp __rt_hash_set_reference_done_x");                  // the argument hash still owns the unchanged marker wrapper

    emitter.label("__rt_hash_set_invoker_reference_raw_x");
    emitter.instruction(&format!("cmp r13, {INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // source shape12 stores a nullable integer payload and tag
    emitter.instruction("je __rt_hash_set_invoker_reference_tagged_x");         // decode boxed replacements before publishing both words
    crate::layout::emit_load_mixed_low(emitter, "r14", "r14");
    mixed_payload::emit_publish_staged_payload(
        emitter, "r14", "r11", "[rbp - 32]", Some("[rbp - 40]"),
    );
    mixed_payload::emit_retire_displaced_raw_payload(
        emitter, "r13", "__rt_hash_set_invoker_reference_release_any_x",
        "__rt_hash_set_invoker_reference_release_callable_x", "__rt_hash_set_reference_done_x",
    );

    emitter.label("__rt_hash_set_invoker_reference_tagged_x");
    crate::layout::emit_load_mixed_low(emitter, "r14", "r14");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // inspect the replacement PHP representation
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::MIXED); // a Mixed replacement owns a box that must be decoded
    emitter.instruction("je __rt_hash_set_invoker_reference_tagged_box_x");     // preserve the boxed value until both words are published
    invoker_marker::emit_tagged_scalar_ref_assignment_guard(
        emitter, "rax", "__rt_hash_set_invoker_reference_tagged_valid_x",
        "__rt_hash_set_invoker_reference_tagged_invalid_x",
    );
    emitter.label("__rt_hash_set_invoker_reference_tagged_invalid_x");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // consume the rejected direct payload with its original PHP tag
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // preserve string lengths and other high words during cleanup
    emitter.emit_call_label("__rt_hash_to_mixed_x86_box_owned");
    emit_refusal(emitter);
    emitter.label("__rt_hash_set_invoker_reference_tagged_valid_x");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // load the direct nullable-integer payload
    mixed_payload::emit_publish_payload_pair(emitter, "r14", "rdi", "rax");
    emitter.instruction("jmp __rt_hash_set_reference_done_x");                  // the marker remains owned by the argument hash
    emitter.label("__rt_hash_set_invoker_reference_tagged_box_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // load the replacement box owned by this write
    emitter.emit_push_reg_pair("rax", "r14");
    emitter.emit_call_label("__rt_mixed_unbox");
    invoker_marker::emit_tagged_scalar_ref_assignment_guard(
        emitter, "rax", "__rt_hash_set_invoker_reference_tagged_box_valid_x",
        "__rt_hash_set_invoker_reference_tagged_box_invalid_x",
    );
    emitter.label("__rt_hash_set_invoker_reference_tagged_box_invalid_x");
    emitter.emit_pop_reg_pair("rax", "r14");
    emit_refusal(emitter);
    emitter.label("__rt_hash_set_invoker_reference_tagged_box_valid_x");
    emitter.emit_load_temporary_stack_slot("r14", 8);
    mixed_payload::emit_publish_payload_pair(emitter, "r14", "rdi", "rax");
    emitter.emit_pop_reg_pair("rax", "r14");
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.instruction("jmp __rt_hash_set_reference_done_x");                  // retire the consumed box without changing marker identity

    emitter.label("__rt_hash_set_reference_write_x");
    emitter.instruction("mov r13, QWORD PTR [rbp - 48]");                       // reload the replacement runtime value tag
    crate::emit_compare_value_tag(emitter, "r13", crate::ValueTag::MIXED);                                          // is the replacement already an owned boxed Mixed cell?
    emitter.instruction("je __rt_hash_set_reference_release_x");                // an owned box transfers straight into the reference cell
    emitter.instruction("mov rax, r13");                                        // pass the replacement runtime value tag to the owned-box helper
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // pass the replacement low payload word to the owned-box helper
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // pass the replacement high payload word to the owned-box helper
    emitter.instruction("call __rt_hash_to_mixed_x86_box_owned");               // box the replacement without adding a retain
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the boxed replacement as the new reference payload

    emitter.label("__rt_hash_set_reference_release_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the hash-table pointer after the boxing helper
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the current probe index for entry-address reconstruction
    hash_layout::emit_entry_address(emitter, "r12", "r10", "r11");
    hash_layout::emit_load_entry_field(emitter, "r10", "r12", EntryField::ValueLow);
    emitter.instruction("mov r13, QWORD PTR [rbp - 32]");                       // load the boxed replacement payload
    // A reference shared with a global points through a persistent wrapper.
    crate::reference_cells::mixed_payload::follow_mixed_reference_slot(
        emitter, "r10", "r11", "r12", "__rt_hash_set_reference_payload_x",
    );
    crate::reference_cells::emit_replace_boxed_child(emitter, "r10", "r13", "r11");
    emitter.label("__rt_hash_set_reference_done_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // return the unchanged hash-table pointer after a write-through
    emitter.instruction("mov r14, QWORD PTR [rbp - 88]");                       // restore the caller's r14 before leaving the write-through path
    emitter.instruction("mov r13, QWORD PTR [rbp - 80]");                       // restore the caller's r13 before leaving the write-through path
    emitter.instruction("mov r12, QWORD PTR [rbp - 72]");                       // restore the caller's r12 before leaving the write-through path
    emitter.instruction("add rsp, 96");                                         // release the local spill area before leaving the write-through path
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning to the caller
    emitter.instruction("ret");                                                 // value_lo, value_hi and value_tag keep describing the cell

    emitter.label("__rt_hash_set_write_value_x");
    hash_bucket::emit_publish_payload(emitter);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // return the unchanged hash-table pointer after an in-place value update
    emitter.instruction("mov r14, QWORD PTR [rbp - 88]");                       // restore the caller's r14 before leaving the update path
    emitter.instruction("mov r13, QWORD PTR [rbp - 80]");                       // restore the caller's r13 before leaving the update path
    emitter.instruction("mov r12, QWORD PTR [rbp - 72]");                       // restore the caller's r12 before leaving the update path
    emitter.instruction("add rsp, 96");                                         // release the local spill area before leaving the update path
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning to the insertion caller
    emitter.instruction("ret");                                                 // return to the caller with the existing hash-table pointer in rax

    emit_hash_set_value_linux_x86_64(emitter);
}

/// Emits the x86_64 `__rt_hash_set_value`, mirroring [`emit_hash_set_value_aarch64`].
fn emit_hash_set_value_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_set_value ---");
    emitter.label_global("__rt_hash_set_value");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before the split and probe
    emitter.instruction("mov rbp, rsp");                                        // establish the detach frame
    emitter.instruction("sub rsp, 64");                                         // reserve slots for the forwarded arguments and the unique table
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // save key_lo across the split and probe
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save key_hi across the split and probe
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // save value_lo across the split and probe
    emitter.instruction("mov QWORD PTR [rbp - 32], r8");                        // save value_hi across the split and probe
    emitter.instruction("mov QWORD PTR [rbp - 40], r9");                        // save value_tag across the split and probe
    emitter.instruction("call __rt_hash_ensure_unique");                        // split a shared table before detaching anything in it
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the unique table pointer
    emitter.instruction("mov rdi, rax");                                        // probe the unique table for the destination key
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // reload key_lo for the entry probe
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload key_hi for the entry probe
    emitter.instruction("call __rt_hash_get");                                  // rax = found, r8 = matching entry address
    emitter.instruction("test rax, rax");                                       // did the destination already contain this key?
    emitter.instruction("jz __rt_hash_set_value_forward_x");                    // a missing key is an ordinary insert
    persistent_references::emit_value_detach_probe(emitter);
    hash_bucket::emit_detach_reference_owner(emitter);
    emitter.label("__rt_hash_set_value_forward_x");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // forward the unique table pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // forward key_lo
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // forward key_hi
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // forward value_lo
    emitter.instruction("mov r8, QWORD PTR [rbp - 32]");                        // forward value_hi
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // forward value_tag
    emitter.instruction("add rsp, 64");                                         // release the detach frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_hash_set");                                   // the entry is now ordinary, so the shared path applies
}
