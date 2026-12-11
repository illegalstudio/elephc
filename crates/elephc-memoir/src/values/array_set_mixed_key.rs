//! Purpose:
//! Emits the `__rt_array_set_mixed_key` runtime helper for writes into a
//! statically `Array(Mixed)` indexed local whose key is a boxed `Mixed` cell
//! (notably PHP `foreach` loop keys, which are always `Mixed` in EIR).
//!
//! Called from:
//! - The compiler runtime adapter for boxed-key array writes.
//!
//! Key details:
//! - The key tag is only known at runtime, so the helper tag-dispatches: an
//!   integer/bool/float key keeps the destination on indexed storage (preserving
//!   indexed-only consumers like `implode`), while a string key promotes the
//!   destination to associative hash storage. An already-hash destination
//!   (kind 3, e.g. after an earlier string key in the same rebuild) always goes
//!   through the hash path regardless of key tag, matching PHP array semantics.
//! - The string-key promote path copies the existing indexed entries into a new
//!   Mixed-typed hash via `__rt_array_hash_union`, then runs `__rt_hash_to_mixed`
//!   so any scalar (non-Mixed) slots copied from the indexed source are boxed as
//!   Mixed cells before the new entry is inserted. Without that step a prior
//!   integer push (e.g. `$dst[] = 9`) would read back empty through the Mixed
//!   foreach value loader, since the union leaves scalar slots raw.
//! - The value is a boxed `Mixed` pointer consumed by the write (stored directly
//!   into the slot for the indexed path, or stored as a `Mixed`-tagged hash
//!   payload for the hash path), mirroring `__rt_array_set_mixed` ownership.
//! - OWNERSHIP: the caller passes one OWNED reference to the incoming array,
//!   mirroring `Op::ArrayToHash`. A consuming raw-local store transfers its existing
//!   slot owner; a ref-cell, static, or global store acquires a separate helper owner
//!   because its later storeback retires the owner currently in storage.
//!   The in-place paths hand that `+1` back inside the returned pointer; the promote
//!   paths abandon the source for a freshly built hash and RELEASE it, because
//!   `__rt_array_hash_union` only borrows its operands. The helper therefore always
//!   returns a `+1` the destination owns. Acquiring a second reference for a raw
//!   local would leak the abandoned array, while omitting it for a retiring storeback
//!   would release the same source owner twice.
//! - The alternate entry point skips a float-key diagnostic after the read half
//!   of a compound update has already reported it.
//! - Nullable-integer invoker markers validate and write through before any promotion.
//!   Other markers promote to hash storage for the shared ownership-safe setter.
//! - Owned-refusal entries retire the separate destination owner of a ref-cell/static/global
//!   storeback on shape-12 errors. Mode bit zero still controls only float-key diagnostics.

use crate::{Arch, Emitter, conditional_owner::SETTER_LAYOUT};
use crate::owner_records::StackOperandOwner;
use crate::reference_cells::{invoker_marker, packed_marker_writeback};

const OWNED_DESTINATION_MASK: usize = 1 << SETTER_LAYOUT.owner_bit;

/// Emits the boxed-Mixed-key indexed/hash array set helper for the current target.
pub fn emit_array_set_mixed_key<E: Emitter>(emitter: &mut E, refuse: fn(&mut E)) {
    match emitter.arch() {
        Arch::AArch64 => emit_array_set_mixed_key_aarch64(emitter, refuse),
        Arch::X86_64 => emit_array_set_mixed_key_linux_x86_64(emitter, refuse),
    }
    emit_guarded_float_key(emitter);
}

/// Emits the AArch64 packed/hash write and transfers the destination owner on success.
fn emit_array_set_mixed_key_aarch64<E: Emitter>(emitter: &mut E, refuse: fn(&mut E)) {
    emitter.blank();
    emitter.comment("--- runtime: array_set_mixed_key ---");
    emitter.label_global("__rt_array_set_mixed_key");
    emitter.emit_load_int_immediate("x3", 0);
    emitter.instruction("b __rt_array_set_mixed_key_entry");                    // enter with float-key diagnostics enabled
    emitter.label_global("__rt_array_set_mixed_key_already_diagnosed");
    emitter.emit_load_int_immediate("x3", 1);
    emitter.instruction("b __rt_array_set_mixed_key_entry");                    // retain the original raw-local owner when a nullable write refuses
    emitter.label_global("__rt_array_set_mixed_key_owned_refusal");
    emitter.emit_load_int_immediate("x3", 2);
    emitter.instruction("b __rt_array_set_mixed_key_entry");                    // identify the separate destination owner acquired for a retiring storeback
    emitter.label_global("__rt_array_set_mixed_key_owned_refusal_already_diagnosed");
    emitter.emit_load_int_immediate("x3", 3);
    emitter.label_shared("__rt_array_set_mixed_key_entry");

    emitter.instruction("sub sp, sp, #96");                                     // reserve frame for array, key, value, promoted key, temp/merged hash
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish a helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the incoming indexed-array pointer
    emitter.instruction("str x1, [sp, #8]");                                    // save the boxed Mixed key cell
    emitter.instruction("str x2, [sp, #16]");                                   // save the consumed boxed Mixed value
    emitter.instruction("str x3, [sp, #56]");                                   // remember whether this source operation already diagnosed its float key

    // -- materialize an empty indexed array for null/uninitialized destinations --
    emitter.instruction("cbz x0, __rt_array_set_mixed_key_alloc_empty");        // a null destination (e.g. `$dst = []`) needs a real array before writes
    emitter.instruction("b __rt_array_set_mixed_key_kind_dispatch");            // skip allocation for already-allocated destinations
    emitter.label("__rt_array_set_mixed_key_alloc_empty");
    emitter.instruction("mov x0, #0");                                          // request zero initial capacity for the empty indexed array
    crate::values::packed_slots::emit_array_new_word_slot_width(emitter);
    emitter.instruction("bl __rt_array_new");                                   // allocate an empty indexed array to write into
    emitter.instruction("str x0, [sp, #0]");                                    // replace the null destination with the new array
    emitter.instruction("ldr x9, [sp, #56]");                                   // read the mode of the formerly null destination
    emitter.instruction(&format!("orr x9, x9, #{OWNED_DESTINATION_MASK}"));     // the newly allocated array belongs exclusively to this helper
    emitter.instruction("str x9, [sp, #56]");                                   // make the new destination available to exceptional cleanup
    emitter.label("__rt_array_set_mixed_key_kind_dispatch");

    // -- dispatch on the destination runtime kind --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the (possibly just-allocated) destination pointer
    emitter.instruction("bl __rt_heap_kind");                                   // load the destination heap kind byte into x0
    crate::heap_kind::emit_compare_kind(emitter, "x0", crate::layout::HASH_KIND);                                          // kind 3 marks already-promoted associative hash storage
    emitter.instruction("b.eq __rt_array_set_mixed_key_hash_path");             // route already-hash destinations through the hash writer

    // -- indexed destination: dispatch on the key tag --
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the boxed Mixed key cell
    emitter.instruction("bl __rt_mixed_unbox");                                 // peel the key cell to tag in x0 and payload in x1/x2
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::STRING);
    emitter.instruction("b.eq __rt_array_set_mixed_key_string_promote");        // promote the indexed array to a hash for string keys
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::NULL);
    emitter.instruction("b.eq __rt_array_set_mixed_key_null_promote");          // promote the indexed array to a hash with an empty-string key
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::FLOAT);
    emitter.instruction("b.ne __rt_array_set_mixed_key_int_ready");             // integer/bool keys are already valid indexed indexes
    emitter.instruction("fmov d0, x1");                                         // load the float key payload into the FP register
    emitter.instruction("ldr x9, [sp, #56]");                                   // check whether the read half already diagnosed this key
    emitter.instruction("and x9, x9, #1");                                      // ownership mode must not suppress a required float-key warning
    emitter.instruction("cbnz x9, __rt_array_set_mixed_key_int_float_silent");  // use the silent PHP cast for a diagnosed compound key
    emitter.instruction("ldr x0, [sp, #16]");                                   // pass the replacement owner for diagnostic unwinding
    emitter.instruction("ldr x1, [sp, #0]");                                    // pass the destination for conditional cleanup
    emitter.instruction("ldr x2, [sp, #56]");                                   // pass the destination's ownership mode
    emitter.emit_call_label("__rt_array_set_mixed_key_guarded_float");
    emitter.instruction("b __rt_array_set_mixed_key_int_float_done");           // keep the diagnosed integer result
    emitter.label("__rt_array_set_mixed_key_int_float_silent");
    emitter.emit_call_label("__rt_php_float_to_int");
    emitter.instruction("mov x0, x9");                                          // recover the silent PHP integer conversion result
    emitter.label("__rt_array_set_mixed_key_int_float_done");
    emitter.instruction("mov x1, x0");                                          // use the diagnosed PHP integer as the index
    emitter.label("__rt_array_set_mixed_key_int_ready");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the indexed-array pointer
    emitter.instruction("cmp x1, #0");                                          // negative int keys cannot live in packed indexed storage
    emitter.instruction("b.lt __rt_array_set_mixed_key_int_promote");           // promote to a hash so a negative key survives like PHP
    crate::values::packed_slots::emit_load_length(emitter, "x9", "x0");
    emitter.instruction("cmp x1, x9");                                          // a key past the end would create a sparse gap
    emitter.instruction("b.hi __rt_array_set_mixed_key_int_promote");           // promote to a hash so a sparse key survives like PHP
    emitter.instruction("b.eq __rt_array_set_mixed_key_int_plain");             // a contiguous append has no existing reference slot
    crate::heap_kind::emit_load_metadata(emitter, "x10", "x0");
    crate::values::array_header::emit_extract_value_tag_aarch64(emitter, "x10", "x10");
    crate::emit_compare_value_tag(emitter, "x10", crate::ValueTag::MIXED);
    emitter.instruction("b.ne __rt_array_set_mixed_key_int_plain");             // typed slots use ordinary widening and replacement
    crate::values::packed_slots::emit_load_indexed_word(
        emitter, "x0", "x1", "x10", "x11",
    );
    emitter.instruction("cbz x10, __rt_array_set_mixed_key_int_plain");         // absent slots have no write-through identity
    crate::layout::emit_load_mixed_tag(emitter, "x11", "x10");
    crate::emit_compare_value_tag(emitter, "x11", crate::ValueTag::REFERENCE_CELL);
    emitter.instruction("b.ne __rt_array_set_mixed_key_int_plain");             // ordinary values keep the indexed replacement path
    packed_marker_writeback::emit_tagged_mixed_key_write(
        emitter, invoker_marker::emit_tagged_scalar_ref_assignment_guard, refuse,
    );
    emitter.label("__rt_array_set_mixed_key_int_plain");

    // -- widen typed slots to boxed Mixed BEFORE dropping a Mixed cell into one --
    // `__rt_array_set_mixed` re-stamps the destination's value_type to boxed Mixed but never
    // converts the slots that are already there. Writing into a still-typed array (`[1, 2, 3]`)
    // therefore left slots 1 and 2 holding raw integers while the header claimed they were Mixed
    // cell pointers — reading either one dereferenced the integer and segfaulted. Only element 0,
    // the one just written, survived. Widen first, exactly as the Mixed-append lowering does.
    emitter.instruction("str x1, [sp, #24]");                                   // save the target index across the widening call
    crate::heap_kind::emit_load_metadata(emitter, "x1", "x0");
    crate::values::array_header::emit_extract_value_tag_aarch64(emitter, "x1", "x1");
    crate::emit_compare_value_tag(emitter, "x1", crate::ValueTag::MIXED);
    emitter.instruction("b.eq __rt_array_set_mixed_key_int_boxed");             // nothing to widen for an already-Mixed destination
    emitter.instruction("bl __rt_array_to_mixed");                              // box every existing typed slot and stamp the array Mixed
    emitter.instruction("str x0, [sp, #0]");                                    // republish the possibly copy-on-write-split array pointer
    emitter.label("__rt_array_set_mixed_key_int_boxed");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the widened indexed-array pointer
    emitter.instruction("ldr x1, [sp, #24]");                                   // reload the target index
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the consumed boxed Mixed value
    emitter.instruction("bl __rt_array_set_mixed");                             // store the value into packed indexed storage and return the array
    emitter.instruction("b __rt_array_set_mixed_key_done");                     // finish after an indexed write

    // -- indexed destination + out-of-range int key: promote to hash then set --
    emitter.label("__rt_array_set_mixed_key_int_promote");
    emitter.instruction("mov x2, #-1");                                         // key_hi sentinel marks a scalar integer hash key
    emitter.instruction("str x1, [sp, #24]");                                   // save the integer key low word across helper calls
    emitter.instruction("str x2, [sp, #32]");                                   // save the integer key high-word sentinel
    emitter.instruction("b __rt_array_set_mixed_key_promote_alloc");            // share the indexed-to-hash promotion path

    // -- indexed destination + null key: promote to hash with the empty-string key like PHP --
    emitter.label("__rt_array_set_mixed_key_null_promote");
    emitter.emit_symbol_address("x1", "_empty_str");                     // null normalizes to the empty string "" key pointer
    emitter.instruction("mov x2, #0");                                          // the empty-string key has zero length (string-key marker)
    emitter.instruction("str x1, [sp, #24]");                                   // save the empty-string key low word across helper calls
    emitter.instruction("str x2, [sp, #32]");                                   // save the string-key high word (0 = string key)
    emitter.instruction("b __rt_array_set_mixed_key_promote_alloc");            // share the indexed-to-hash promotion path

    // -- indexed destination + string key: promote to hash then set --
    emitter.label("__rt_array_set_mixed_key_string_promote");
    emitter.instruction("bl __rt_hash_normalize_key");                          // normalize the string key payload (x1/x2) into a hash key pair
    emitter.instruction("cmn x2, #1");                                          // a numeric string names the same existing indexed slot as its integer key
    emitter.instruction("b.eq __rt_array_set_mixed_key_int_ready");             // validate nullable markers before promotion can consume the indexed owner
    emitter.instruction("str x1, [sp, #24]");                                   // save the normalized key low word across helper calls
    emitter.instruction("str x2, [sp, #32]");                                   // save the normalized key high word across helper calls
    emitter.label("__rt_array_set_mixed_key_promote_alloc");
    emitter.instruction("mov x0, #16");                                         // initial hash capacity for the promoted Mixed-typed hash
    crate::emit_load_value_tag(emitter, "x1", crate::ValueTag::MIXED);
    emitter.instruction("bl __rt_hash_new");                                    // allocate an empty temporary hash
    emitter.instruction("str x0, [sp, #40]");                                   // save the temporary hash pointer
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the indexed-array pointer as the union left operand
    emitter.instruction("ldr x1, [sp, #40]");                                   // pass the temporary hash as the union right operand
    emitter.instruction("bl __rt_array_hash_union");                            // copy the indexed entries into a new Mixed-typed hash
    emitter.instruction("str x0, [sp, #48]");                                   // save the promoted merged hash pointer
    emitter.instruction("ldr x0, [sp, #40]");                                   // reload the temporary hash for release
    emitter.instruction("bl __rt_decref_hash");                                 // release the empty temporary hash after the union copy
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the source indexed array this promotion abandons
    emitter.instruction("bl __rt_decref_array");                                // release the reference the lowering acquired: hash_union only BORROWED it
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the promoted merged hash for Mixed-box conversion
    emitter.instruction("bl __rt_hash_to_mixed");                               // box union-copied scalar slots as Mixed cells so foreach readback is correct
    emitter.instruction("str x0, [sp, #48]");                                   // save the Mixed-boxed promoted hash pointer (ensure_unique may reallocate)
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the promoted merged hash as the set target
    emitter.instruction("ldr x1, [sp, #24]");                                   // reload the normalized key low word
    emitter.instruction("ldr x2, [sp, #32]");                                   // reload the normalized key high word
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload the consumed boxed Mixed value
    emitter.instruction("mov x4, #0");                                          // boxed Mixed hash payloads leave the high value word empty
    crate::emit_load_value_tag(emitter, "x5", crate::ValueTag::MIXED);
    crate::conditional_owner::emit_hash_set(emitter, SETTER_LAYOUT, true);
    emitter.instruction("b __rt_array_set_mixed_key_done");                     // finish after a promoted hash write

    // -- already-hash destination: materialize the key and set directly --
    emitter.label("__rt_array_set_mixed_key_hash_path");
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the boxed Mixed key cell
    emitter.instruction("bl __rt_mixed_unbox");                                 // peel the key cell to tag in x0 and payload in x1/x2
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::STRING);
    emitter.instruction("b.eq __rt_array_set_mixed_key_hash_string");           // route string keys through the hash-key normalizer
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::NULL);
    emitter.instruction("b.eq __rt_array_set_mixed_key_hash_null");             // route null keys to the empty-string hash key path
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::FLOAT);
    emitter.instruction("b.ne __rt_array_set_mixed_key_hash_int");              // integer/bool keys become scalar integer hash keys
    emitter.instruction("fmov d0, x1");                                         // load the float key payload into the FP register
    emitter.instruction("ldr x9, [sp, #56]");                                   // check whether the read half already diagnosed this key
    emitter.instruction("and x9, x9, #1");                                      // inspect only the already-diagnosed flag
    emitter.instruction("cbnz x9, __rt_array_set_mixed_key_hash_float_silent"); // use the silent PHP cast for a diagnosed compound key
    emitter.instruction("ldr x0, [sp, #16]");                                   // pass the replacement owner for diagnostic unwinding
    emitter.instruction("ldr x1, [sp, #0]");                                    // pass the destination for conditional cleanup
    emitter.instruction("ldr x2, [sp, #56]");                                   // pass the destination's ownership mode
    emitter.emit_call_label("__rt_array_set_mixed_key_guarded_float");
    emitter.instruction("b __rt_array_set_mixed_key_hash_float_done");          // keep the diagnosed integer result
    emitter.label("__rt_array_set_mixed_key_hash_float_silent");
    emitter.emit_call_label("__rt_php_float_to_int");
    emitter.instruction("mov x0, x9");                                          // recover the silent PHP integer conversion result
    emitter.label("__rt_array_set_mixed_key_hash_float_done");
    emitter.instruction("mov x1, x0");                                          // use the diagnosed PHP integer as the hash key
    emitter.label("__rt_array_set_mixed_key_hash_int");
    emitter.instruction("mov x2, #-1");                                         // key_hi sentinel marks scalar integer hash keys
    emitter.instruction("b __rt_array_set_mixed_key_hash_set");                 // proceed to the hash insert with an integer key
    emitter.label("__rt_array_set_mixed_key_hash_null");
    emitter.emit_symbol_address("x1", "_empty_str");                     // null normalizes to the empty string "" key pointer
    emitter.instruction("mov x2, #0");                                          // the empty-string key has zero length (string-key marker)
    emitter.instruction("b __rt_array_set_mixed_key_hash_set");                 // proceed to the hash insert with the empty-string key
    emitter.label("__rt_array_set_mixed_key_hash_string");
    emitter.instruction("bl __rt_hash_normalize_key");                          // normalize the string key payload (x1/x2) into a hash key pair
    emitter.label("__rt_array_set_mixed_key_hash_set");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the hash pointer as the set target
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload the consumed boxed Mixed value
    emitter.instruction("mov x4, #0");                                          // boxed Mixed hash payloads leave the high value word empty
    crate::emit_load_value_tag(emitter, "x5", crate::ValueTag::MIXED);
    crate::conditional_owner::emit_hash_set(emitter, SETTER_LAYOUT, false);

    emitter.label("__rt_array_set_mixed_key_done");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the final array/hash pointer in x0
}

/// Emits the Linux x86_64 boxed-Mixed-key indexed/hash array set helper.
fn emit_array_set_mixed_key_linux_x86_64<E: Emitter>(emitter: &mut E, refuse: fn(&mut E)) {
    emitter.blank();
    emitter.comment("--- runtime: array_set_mixed_key ---");
    emitter.label_global("__rt_array_set_mixed_key");
    emitter.emit_load_int_immediate("rcx", 0);
    emitter.instruction("jmp __rt_array_set_mixed_key_entry");                  // enter with float-key diagnostics enabled
    emitter.label_global("__rt_array_set_mixed_key_already_diagnosed");
    emitter.emit_load_int_immediate("rcx", 1);
    emitter.instruction("jmp __rt_array_set_mixed_key_entry");                  // retain raw-local ownership on a refused write
    emitter.label_global("__rt_array_set_mixed_key_owned_refusal");
    emitter.emit_load_int_immediate("rcx", 2);
    emitter.instruction("jmp __rt_array_set_mixed_key_entry");                  // identify the distinct owner acquired for a retiring storeback
    emitter.label_global("__rt_array_set_mixed_key_owned_refusal_already_diagnosed");
    emitter.emit_load_int_immediate("rcx", 3);
    emitter.label("__rt_array_set_mixed_key_entry");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame
    emitter.instruction("sub rsp, 64");                                         // reserve 16-aligned slots for inputs, promoted key, and temp/merged hash
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the incoming indexed-array pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the boxed Mixed key cell
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the consumed boxed Mixed value
    emitter.instruction("mov QWORD PTR [rbp - 64], rcx");                       // remember whether this source operation already diagnosed its float key

    // -- materialize an empty indexed array for null/uninitialized destinations --
    emitter.instruction("test rdi, rdi");                                       // a null destination (e.g. `$dst = []`) needs a real array before writes
    emitter.instruction("je __rt_array_set_mixed_key_alloc_empty");             // allocate an empty indexed array for null destinations
    emitter.instruction("jmp __rt_array_set_mixed_key_kind_dispatch");          // skip allocation for already-allocated destinations
    emitter.label("__rt_array_set_mixed_key_alloc_empty");
    emitter.instruction("mov rdi, 0");                                          // request zero initial capacity for the empty indexed array
    crate::values::packed_slots::emit_array_new_word_slot_width(emitter);
    emitter.instruction("call __rt_array_new");                                 // allocate an empty indexed array to write into
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // replace the null destination with the new array
    emitter.instruction(&format!("or QWORD PTR [rbp - 64], {OWNED_DESTINATION_MASK}")); // mark the new array as owned by this helper
    emitter.label("__rt_array_set_mixed_key_kind_dispatch");

    // -- dispatch on the destination runtime kind --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the (possibly just-allocated) destination pointer
    emitter.instruction("call __rt_heap_kind");                                 // load the destination heap kind byte into rax
    crate::heap_kind::emit_compare_kind(emitter, "rax", crate::layout::HASH_KIND);                                          // kind 3 marks already-promoted associative hash storage
    emitter.instruction("je __rt_array_set_mixed_key_hash_path");               // route already-hash destinations through the hash writer

    // -- indexed destination: dispatch on the key tag --
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the boxed Mixed key cell
    emitter.instruction("call __rt_mixed_unbox");                               // peel the key cell to tag in rax and payload in rdi/rdx
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::STRING);
    emitter.instruction("je __rt_array_set_mixed_key_string_promote");          // promote the indexed array to a hash for string keys
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::NULL);
    emitter.instruction("je __rt_array_set_mixed_key_null_promote");            // promote the indexed array to a hash with an empty-string key
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::FLOAT);
    emitter.instruction("jne __rt_array_set_mixed_key_int_ready");              // integer/bool keys are already valid indexed indexes
    emitter.instruction("movq xmm0, rdi");                                      // load the float key payload into the FP register
    emitter.instruction("test QWORD PTR [rbp - 64], 1");                        // ownership mode does not suppress float-key diagnostics
    emitter.instruction("jne __rt_array_set_mixed_key_int_float_silent");       // use the silent PHP cast for a diagnosed compound key
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // pass the replacement owner for diagnostic unwinding
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // pass the destination for conditional cleanup
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // pass the destination's ownership mode
    emitter.emit_call_label("__rt_array_set_mixed_key_guarded_float");
    emitter.instruction("jmp __rt_array_set_mixed_key_int_float_done");         // keep the diagnosed integer result
    emitter.label("__rt_array_set_mixed_key_int_float_silent");
    emitter.emit_call_label("__rt_php_float_to_int");
    emitter.instruction("mov rax, r11");                                        // recover the silent PHP integer conversion result
    emitter.label("__rt_array_set_mixed_key_int_float_done");
    emitter.instruction("mov rdi, rax");                                        // use the diagnosed PHP integer as the index
    emitter.label("__rt_array_set_mixed_key_int_ready");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the indexed-array pointer
    emitter.instruction("cmp rdi, 0");                                          // negative int keys cannot live in packed indexed storage
    emitter.instruction("jl __rt_array_set_mixed_key_int_promote");             // promote to a hash so a negative key survives like PHP
    crate::values::packed_slots::emit_load_length(emitter, "rcx", "rax");
    emitter.instruction("cmp rdi, rcx");                                        // a key past the end would create a sparse gap
    emitter.instruction("ja __rt_array_set_mixed_key_int_promote");             // promote to a hash so a sparse key survives like PHP
    emitter.instruction("je __rt_array_set_mixed_key_int_plain");               // a contiguous append has no existing reference slot
    crate::heap_kind::emit_load_metadata(emitter, "r10", "rax");
    crate::values::array_header::emit_extract_value_tag_x86_64(emitter, "r10", "r10");
    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::MIXED);
    emitter.instruction("jne __rt_array_set_mixed_key_int_plain");              // typed slots use ordinary widening and replacement
    crate::values::packed_slots::emit_load_indexed_word(emitter, "rax", "rdi", "r10", "r11");
    emitter.instruction("test r10, r10");                                       // absent slots have no write-through identity
    emitter.instruction("jz __rt_array_set_mixed_key_int_plain");               // avoid inspecting an absent boxed slot
    crate::layout::emit_load_mixed_tag(emitter, "rcx", "r10");
    crate::emit_compare_value_tag(emitter, "rcx", crate::ValueTag::REFERENCE_CELL);
    emitter.instruction("jne __rt_array_set_mixed_key_int_plain");              // ordinary values keep the indexed replacement path
    packed_marker_writeback::emit_tagged_mixed_key_write(
        emitter, invoker_marker::emit_tagged_scalar_ref_assignment_guard, refuse,
    );
    emitter.label("__rt_array_set_mixed_key_int_plain");

    // -- widen typed slots to boxed Mixed BEFORE dropping a Mixed cell into one --
    // See the AArch64 twin: `__rt_array_set_mixed` re-stamps the destination Mixed but never
    // converts the slots already in it, so a write into `[1, 2, 3]` left the untouched slots
    // holding raw integers behind a header claiming they were cell pointers. Here `rdi` holds the
    // integer key and `rax` the array — the opposite of the AArch64 register split.
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // save the target index across the widening call
    crate::heap_kind::emit_load_metadata(emitter, "rsi", "rax");
    crate::values::array_header::emit_extract_value_tag_x86_64(emitter, "rsi", "rsi");
    crate::emit_compare_value_tag(emitter, "rsi", crate::ValueTag::MIXED);
    emitter.instruction("je __rt_array_set_mixed_key_int_boxed");               // nothing to widen for an already-Mixed destination
    emitter.instruction("mov rdi, rax");                                        // __rt_array_to_mixed takes the array in rdi and the tag in rsi
    emitter.instruction("call __rt_array_to_mixed");                            // box every existing typed slot and stamp the array Mixed
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // republish the possibly copy-on-write-split array pointer
    emitter.label("__rt_array_set_mixed_key_int_boxed");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the widened indexed-array pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // reload the target index as the indexed-set index argument
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the consumed boxed Mixed value
    emitter.instruction("call __rt_array_set_mixed");                           // store the value into packed indexed storage and return the array
    emitter.instruction("jmp __rt_array_set_mixed_key_done");                   // finish after an indexed write

    // -- indexed destination + out-of-range int key: promote to hash then set --
    emitter.label("__rt_array_set_mixed_key_int_promote");
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // save the integer key low word across helper calls
    emitter.instruction("mov QWORD PTR [rbp - 40], -1");                        // key_hi sentinel marks a scalar integer hash key
    emitter.instruction("jmp __rt_array_set_mixed_key_promote_alloc");          // share the indexed-to-hash promotion path

    // -- indexed destination + null key: promote to hash with the empty-string key like PHP --
    emitter.label("__rt_array_set_mixed_key_null_promote");
    emitter.instruction("lea rax, [rip + _empty_str]");                         // null normalizes to the empty string "" key pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the empty-string key low word across helper calls
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // the empty-string key has zero length (string-key marker)
    emitter.instruction("jmp __rt_array_set_mixed_key_promote_alloc");          // share the indexed-to-hash promotion path

    // -- indexed destination + string key: promote to hash then set --
    emitter.label("__rt_array_set_mixed_key_string_promote");
    emitter.instruction("mov rax, rdi");                                        // move the unboxed string pointer into the normalizer input
    emitter.instruction("call __rt_hash_normalize_key");                        // normalize the string key into a hash key pair in rax/rdx
    emitter.instruction("cmp rdx, -1");                                         // detect a numeric string normalized to an integer index
    emitter.instruction("jne __rt_array_set_mixed_key_string_ready");           // retain hash promotion for actual string keys
    emitter.instruction("mov rdi, rax");                                        // publish the normalized integer in the indexed dispatch register
    emitter.instruction("jmp __rt_array_set_mixed_key_int_ready");              // validate the existing marker before consuming any indexed owner
    emitter.label("__rt_array_set_mixed_key_string_ready");
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the normalized key low word across helper calls
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // save the normalized key high word across helper calls
    emitter.label("__rt_array_set_mixed_key_promote_alloc");
    emitter.instruction("mov rdi, 16");                                         // initial hash capacity for the promoted Mixed-typed hash
    crate::emit_load_value_tag(emitter, "rsi", crate::ValueTag::MIXED);
    emitter.instruction("call __rt_hash_new");                                  // allocate an empty temporary hash
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the temporary hash pointer
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the indexed-array pointer as the union left operand
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // pass the temporary hash as the union right operand
    emitter.instruction("call __rt_array_hash_union");                          // copy the indexed entries into a new Mixed-typed hash
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the promoted merged hash pointer
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // reload the temporary hash for release
    emitter.instruction("call __rt_decref_hash");                               // release the empty temporary hash after the union copy
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the source indexed array this promotion abandons
    emitter.instruction("call __rt_decref_array");                              // release the reference the lowering acquired: hash_union only BORROWED it
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // reload the promoted merged hash for Mixed-box conversion
    emitter.instruction("call __rt_hash_to_mixed");                             // box union-copied scalar slots as Mixed cells so foreach readback is correct
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the Mixed-boxed promoted hash pointer (ensure_unique may reallocate)
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // reload the promoted merged hash as the set target
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // reload the normalized key low word
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // reload the normalized key high word
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // reload the consumed boxed Mixed value
    emitter.instruction("xor r8, r8");                                          // boxed Mixed hash payloads leave the high value word empty
    crate::emit_load_value_tag(emitter, "r9", crate::ValueTag::MIXED);
    crate::conditional_owner::emit_hash_set(emitter, SETTER_LAYOUT, true);
    emitter.instruction("jmp __rt_array_set_mixed_key_done");                   // finish after a promoted hash write

    // -- already-hash destination: materialize the key and set directly --
    emitter.label("__rt_array_set_mixed_key_hash_path");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the boxed Mixed key cell
    emitter.instruction("call __rt_mixed_unbox");                               // peel the key cell to tag in rax and payload in rdi/rdx
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::STRING);
    emitter.instruction("je __rt_array_set_mixed_key_hash_string");             // route string keys through the hash-key normalizer
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::NULL);
    emitter.instruction("je __rt_array_set_mixed_key_hash_null");               // route null keys to the empty-string hash key path
    crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::FLOAT);
    emitter.instruction("jne __rt_array_set_mixed_key_hash_int");               // integer/bool keys become scalar integer hash keys
    emitter.instruction("movq xmm0, rdi");                                      // load the float key payload into the FP register
    emitter.instruction("test QWORD PTR [rbp - 64], 1");                        // inspect only the already-diagnosed flag
    emitter.instruction("jne __rt_array_set_mixed_key_hash_float_silent");      // use the silent PHP cast for a diagnosed compound key
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // pass the replacement owner for diagnostic unwinding
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // pass the destination for conditional cleanup
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // pass the destination's ownership mode
    emitter.emit_call_label("__rt_array_set_mixed_key_guarded_float");
    emitter.instruction("jmp __rt_array_set_mixed_key_hash_float_done");        // keep the diagnosed integer result
    emitter.label("__rt_array_set_mixed_key_hash_float_silent");
    emitter.emit_call_label("__rt_php_float_to_int");
    emitter.instruction("mov rax, r11");                                        // recover the silent PHP integer conversion result
    emitter.label("__rt_array_set_mixed_key_hash_float_done");
    emitter.instruction("mov rdi, rax");                                        // use the diagnosed PHP integer as the hash key
    emitter.label("__rt_array_set_mixed_key_hash_int");
    emitter.instruction("mov rsi, rdi");                                        // publish the integer key payload as the hash key low word
    emitter.instruction("mov rdx, -1");                                         // key_hi sentinel marks scalar integer hash keys
    emitter.instruction("jmp __rt_array_set_mixed_key_hash_set");               // proceed to the hash insert with an integer key
    emitter.label("__rt_array_set_mixed_key_hash_null");
    emitter.instruction("lea rax, [rip + _empty_str]");                         // null normalizes to the empty string "" key pointer
    emitter.instruction("mov rsi, rax");                                        // publish the empty-string pointer as the hash key low word
    emitter.instruction("xor edx, edx");                                        // the empty-string key has zero length (string-key marker)
    emitter.instruction("jmp __rt_array_set_mixed_key_hash_set");               // proceed to the hash insert with the empty-string key
    emitter.label("__rt_array_set_mixed_key_hash_string");
    emitter.instruction("mov rax, rdi");                                        // move the unboxed string pointer into the normalizer input
    emitter.instruction("call __rt_hash_normalize_key");                        // normalize the string key into a hash key pair in rax/rdx
    emitter.instruction("mov rsi, rax");                                        // publish the normalized key low word as the hash key low word
    emitter.label("__rt_array_set_mixed_key_hash_set");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the hash pointer as the set target
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // reload the consumed boxed Mixed value
    emitter.instruction("xor r8, r8");                                          // boxed Mixed hash payloads leave the high value word empty
    crate::emit_load_value_tag(emitter, "r9", crate::ValueTag::MIXED);
    crate::conditional_owner::emit_hash_set(emitter, SETTER_LAYOUT, false);

    emitter.label("__rt_array_set_mixed_key_done");
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the final array/hash pointer in rax
}

/// Diagnoses a float key without abandoning the unconsumed write owners if the handler throws.
/// The replacement, destination and ownership mode arrive in integer arguments 0, 1 and 2.
fn emit_guarded_float_key(emitter: &mut impl Emitter) {
    const DESTINATION: StackOperandOwner = StackOperandOwner::new(0);
    const VALUE_OFFSET: usize = StackOperandOwner::BYTES;
    const VALUE: StackOperandOwner = StackOperandOwner::new(VALUE_OFFSET);
    const FRAME: usize = StackOperandOwner::BYTES * 2 + 16;

    emitter.blank();
    emitter.label_shared("__rt_array_set_mixed_key_guarded_float");
    emitter.emit_frame_prologue(FRAME);
    emitter.emit_store_to_sp(emitter.int_arg_reg_name(0), VALUE_OFFSET);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("tst x2, #{OWNED_DESTINATION_MASK}")); // test whether the receiver belongs to this setter
            emitter.instruction("csel x1, x1, xzr, ne");                        // do not claim a receiver still owned by caller storage
        }
        Arch::X86_64 => {
            emitter.instruction("xor eax, eax");                                // provide a null placeholder for an unowned destination
            emitter.instruction(&format!("test rdx, {OWNED_DESTINATION_MASK}")); // test whether the receiver belongs to this setter
            emitter.instruction("cmovz rsi, rax");                              // do not claim a receiver still owned by caller storage
        }
    }
    emitter.emit_store_to_sp(emitter.int_arg_reg_name(1), 0);
    DESTINATION.emit_link(emitter);
    VALUE.emit_link(emitter);
    emitter.emit_call_label("__rt_float_key_to_int");
    VALUE.emit_unlink(emitter);
    DESTINATION.emit_unlink(emitter);
    emitter.emit_frame_restore(FRAME);
    emitter.emit_return();
}
