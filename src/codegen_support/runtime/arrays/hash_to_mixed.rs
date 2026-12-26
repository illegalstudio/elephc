//! Purpose:
//! Emits the `__rt_hash_to_mixed` runtime helper for associative arrays that
//! widen entry payloads to boxed Mixed cells.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Conversion performs COW first, then transfers each existing entry payload
//!   into a Mixed box so by-reference foreach can alias a stable pointer slot.
//! - Entries that already carry runtime value tag 11 own a managed reference cell. They are
//!   skipped whole, so a repeated by-reference foreach cannot restamp a live reference set.
//! - The owned-box entry point is shared so `__rt_hash_set` can reuse it when writing a
//!   non-boxed replacement through an existing reference cell.
//! - A tag-13 entry (a raw `?ptr<T>` word) boxes as PHP null for 0 and an integer otherwise. The
//!   owned-box helper is unchanged, so an integer 0 written through `__rt_hash_set` stays one.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::{emit_branch_if_null_container, POINTER_ARRAY_VALUE_TYPE};


/// Emits the `__rt_hash_to_mixed` runtime helper.
/// Converts all entry payloads of an associative array to boxed Mixed cells.
/// COW is enforced first via `__rt_hash_ensure_unique` so entries can be safely rewritten.
/// Guarded payload borrows acquire new owners; existing borrowed Mixed cells are cloned.
/// Each entry is stamped with value_type tag 7. The hash header is also stamped with 7.
/// The input owner is consumed by the COW boundary and the returned hash is its replacement owner.
/// Dispatches to `emit_hash_to_mixed_linux_x86_64` on x86_64; uses ARM64 otherwise.
pub fn emit_hash_to_mixed(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_hash_to_mixed_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: hash_to_mixed ---");
    emitter.label_global("__rt_hash_to_mixed");
    emitter.instruction("mov x9, #0");                                          // ordinary conversions cross the copy-on-write boundary
    emitter.instruction("b __rt_hash_to_mixed_entry");                          // share the conversion
    emitter.label_global("__rt_hash_to_mixed_in_place");
    emitter.instruction("mov x9, #1");                                          // the caller holds the only owner and writes nothing PHP sees
    emitter.label_shared("__rt_hash_to_mixed_entry");

    emitter.instruction("sub sp, sp, #96");                                     // reserve conversion frame slots and saved return state
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish a stable conversion frame
    emitter.instruction("cbnz x9, __rt_hash_to_mixed_ready");                   // an in-place conversion keeps the internal pointer links
    emitter.instruction("bl __rt_hash_ensure_unique");                          // split shared hashes before rewriting entry payloads
    emitter.label("__rt_hash_to_mixed_ready");
    emitter.instruction("str x0, [sp, #0]");                                    // save the unique hash pointer
    emit_branch_if_null_container(
        emitter,
        "x0",
        "x9",
        "__rt_hash_to_mixed_null",
    );
    emitter.instruction("str xzr, [sp, #8]");                                   // initialize the insertion-order cursor

    emitter.label("__rt_hash_to_mixed_loop");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the unique hash pointer for iteration
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the insertion-order cursor
    emitter.instruction("bl __rt_hash_iter_next");                              // fetch the next hash entry and its mutable value address
    emitter.instruction("cmn x0, #1");                                          // did iteration reach the end sentinel?
    emitter.instruction("b.eq __rt_hash_to_mixed_stamp");                       // stamp the hash header once every entry is converted
    emitter.instruction("str x0, [sp, #8]");                                    // save the next insertion-order cursor
    emitter.instruction("str x3, [sp, #16]");                                   // save the entry value low payload word
    emitter.instruction("str x4, [sp, #24]");                                   // save the entry value high payload word
    emitter.instruction("str x5, [sp, #32]");                                   // save the entry runtime value tag
    emitter.instruction("str x6, [sp, #40]");                                   // save the mutable entry value address
    emitter.instruction("cmp x5, #11");                                         // is this entry already a member of a PHP reference set?
    emitter.instruction("b.eq __rt_hash_to_mixed_loop");                        // reference entries own a managed cell and must never be restamped
    emitter.instruction("cmp x5, #7");                                          // does this entry already hold a boxed Mixed cell?
    emitter.instruction("b.eq __rt_hash_to_mixed_borrowed_box");                // a releasing owner may expose an already-boxed borrowed value
    emitter.instruction("ldr x0, [sp, #0]");                                    // identify the selected hash before replacing this entry
    emitter.instruction("bl __rt_hash_write_guard_claim");                      // notify an active protected release that conversion publishes a new owner
    emitter.instruction("cbnz x0, __rt_hash_to_mixed_owned_value");             // ordinary entries transfer their existing owner
    emitter.instruction("ldr x9, [sp, #32]");                                   // inspect the borrowed payload tag
    emitter.instruction("cmp x9, #6");                                          // object storage can survive a destructor callback
    emitter.instruction("b.ne __rt_hash_to_mixed_owned_value");                 // only a borrowed object needs a new owner here
    emitter.instruction("ldr x0, [sp, #16]");                                   // recover the object exposed by the releasing entry
    emitter.instruction("bl __rt_incref");                                      // own the object independently of the active release
    emitter.label("__rt_hash_to_mixed_owned_value");
    emitter.instruction("ldr x3, [sp, #16]");                                   // restore the payload after key comparison
    emitter.instruction("ldr x4, [sp, #24]");                                   // restore the high payload word
    emitter.instruction("ldr x5, [sp, #32]");                                   // restore the runtime tag
    // -- a ?ptr<T> entry boxes 0 as PHP null and any other address as an integer --
    emitter.instruction(&format!("cmp x5, #{}", POINTER_ARRAY_VALUE_TYPE));     // is this entry a raw ?ptr<T> word?
    emitter.instruction("b.ne __rt_hash_to_mixed_box_value");                   // every other entry keeps its stored tag
    emitter.instruction("mov x9, #8");                                          // runtime tag 8 = PHP null for the null pointer word
    emitter.instruction("cmp x3, #0");                                          // is this entry the null pointer word?
    emitter.instruction("csel x5, x9, xzr, eq");                                // box 0 as PHP null and any address as an integer
    emitter.label("__rt_hash_to_mixed_box_value");
    emitter.instruction("mov x0, x5");                                          // pass the source runtime value tag to the owned-box helper
    emitter.instruction("mov x1, x3");                                          // pass the entry low payload word to the owned-box helper
    emitter.instruction("mov x2, x4");                                          // pass the entry high payload word to the owned-box helper
    emitter.instruction("bl __rt_hash_to_mixed_box_owned");                     // allocate a Mixed cell that takes over the entry payload
    emitter.instruction("ldr x6, [sp, #40]");                                   // reload the mutable entry value address
    emitter.instruction("str x0, [x6]");                                        // store the boxed Mixed pointer in value_lo
    emitter.instruction("str xzr, [x6, #8]");                                   // new boxed entries start outside every PHP reference set

    emitter.instruction("b __rt_hash_to_mixed_entry_ready");                    // stamp the new box without rechecking its borrowed predecessor
    emitter.label("__rt_hash_to_mixed_borrowed_box");
    emitter.instruction("ldr x0, [sp, #0]");                                    // inspect ownership of this hash entry
    emitter.instruction("bl __rt_hash_write_guard_owns");                       // an ordinary Mixed cell already owns its payload
    emitter.instruction("cbnz x0, __rt_hash_to_mixed_entry_ready");             // preserve ordinary reference identity
    emitter.instruction("ldr x0, [sp, #0]");                                    // recover the selected hash for the owner claim
    emitter.instruction("ldr x6, [sp, #40]");                                   // recover the entry address after the inspection
    emitter.instruction("ldr x1, [x6, #-16]");                                  // pass the exact entry key
    emitter.instruction("ldr x2, [x6, #-8]");                                   // pass its normalized key length
    emitter.instruction("bl __rt_hash_write_guard_claim");                      // tell the releasing writer that this entry now owns a replacement
    emitter.instruction("ldr x6, [sp, #40]");                                   // recover the still-borrowed old box
    emitter.instruction("ldr x0, [x6]");                                        // pass the old box to the recursive unbox helper
    emitter.instruction("bl __rt_mixed_unbox");                                 // peel nested boxes before any of them are freed
    emitter.instruction("bl __rt_mixed_from_value");                            // create a fresh owner for the concrete value
    emitter.instruction("ldr x6, [sp, #40]");                                   // return to the current entry after allocation
    emitter.instruction("str x0, [x6]");                                        // replace the borrowed box with the owned one
    emitter.instruction("str xzr, [x6, #8]");                                   // the replacement is not a PHP reference set

    emitter.label("__rt_hash_to_mixed_entry_ready");
    emitter.instruction("ldr x6, [sp, #40]");                                   // reload the mutable entry value address
    emitter.instruction("mov x9, #7");                                          // runtime value tag 7 = boxed Mixed
    emitter.instruction("str x9, [x6, #16]");                                   // stamp the entry payload as boxed Mixed
    emitter.instruction("b __rt_hash_to_mixed_loop");                           // continue converting insertion-order entries

    emitter.label("__rt_hash_to_mixed_stamp");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the unique hash pointer for return
    emitter.instruction("mov x9, #7");                                          // runtime value_type 7 = boxed Mixed
    emitter.instruction("str x9, [x0, #16]");                                   // stamp the hash header value_type as Mixed
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the conversion frame
    emitter.instruction("ret");                                                 // return the converted hash pointer

    emitter.label("__rt_hash_to_mixed_null");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the frame around an absent container
    emitter.instruction("add sp, sp, #96");                                     // release conversion slots without touching the sentinel
    emitter.instruction("ret");                                                 // return the null-like source unchanged

    emitter.label_shared("__rt_hash_to_mixed_box_owned");
    emitter.instruction("cmp x0, #4");                                          // only container-shaped tags can carry the null sentinel
    emitter.instruction("b.lt __rt_hash_to_mixed_box_owned_frame");             // preserve scalar payloads verbatim
    emitter.instruction("cmp x0, #6");                                          // indexed arrays, hashes, and objects occupy tags 4 through 6
    emitter.instruction("b.gt __rt_hash_to_mixed_box_owned_frame");             // nested Mixed and other tags use their ordinary payload
    emit_branch_if_null_container(
        emitter,
        "x1",
        "x9",
        "__rt_hash_to_mixed_box_owned_null",
    );
    emitter.instruction("b __rt_hash_to_mixed_box_owned_frame");                // box the valid transferred container payload
    emitter.label("__rt_hash_to_mixed_box_owned_null");
    emitter.instruction("mov x0, #8");                                          // normalize the transferred entry to canonical PHP null
    emitter.instruction("mov x1, #0");                                          // canonical null has no low payload word
    emitter.instruction("mov x2, #0");                                          // canonical null has no high payload word
    emitter.label("__rt_hash_to_mixed_box_owned_frame");
    emitter.instruction("sub sp, sp, #48");                                     // reserve a helper frame for tag and payload words
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save helper frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the runtime value tag
    emitter.instruction("stp x1, x2, [sp, #8]");                                // save the payload words that transfer into the Mixed box
    emitter.instruction("mov x0, #24");                                         // Mixed cells store tag plus two payload words
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the boxed Mixed cell
    emitter.instruction("mov x9, #5");                                          // low byte 5 = boxed Mixed heap kind
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp the heap allocation as a Mixed cell
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the saved runtime value tag
    emitter.instruction("str x10, [x0]");                                       // store the runtime value tag in the Mixed cell
    emitter.instruction("ldp x11, x12, [sp, #8]");                              // reload the payload words
    emitter.instruction("stp x11, x12, [x0, #8]");                              // store the payload words in the Mixed cell
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore helper frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the Mixed cell pointer
}

/// Generates the x86_64 Linux version of the `__rt_hash_to_mixed` runtime helper.
/// Converts each hash entry payload to a boxed Mixed cell via `__rt_hash_to_mixed_x86_box_owned`,
/// retaining guarded borrows or cloning their old boxes before publishing owned replacements.
/// Stamps the hash header with value_type 7 and returns the unique hash pointer.
/// Calling convention: rdi = hash pointer, rax = converted hash pointer.
fn emit_hash_to_mixed_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_to_mixed ---");
    emitter.label_global("__rt_hash_to_mixed");
    emitter.instruction("xor r10d, r10d");                                      // ordinary conversions cross the copy-on-write boundary
    emitter.instruction("jmp __rt_hash_to_mixed_x86_entry");                    // share the conversion
    emitter.label_global("__rt_hash_to_mixed_in_place");
    emitter.instruction("mov r10d, 1");                                         // the caller holds the only owner and writes nothing PHP sees
    emitter.label("__rt_hash_to_mixed_x86_entry");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before converting entries
    emitter.instruction("mov rbp, rsp");                                        // establish a stable conversion frame
    emitter.instruction("sub rsp, 64");                                         // reserve slots for hash pointer, cursor, payload, and entry address
    emitter.instruction("mov rax, rdi");                                        // an in-place conversion returns the same hash
    emitter.instruction("test r10, r10");                                       // does the caller hold the only owner?
    emitter.instruction("jnz __rt_hash_to_mixed_x86_ready");                    // yes, keep the internal pointer links
    emitter.instruction("call __rt_hash_ensure_unique");                        // split shared hashes before rewriting entry payloads
    emitter.label("__rt_hash_to_mixed_x86_ready");
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the unique hash pointer
    emit_branch_if_null_container(
        emitter,
        "rax",
        "r10",
        "__rt_hash_to_mixed_x86_null",
    );
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // initialize the insertion-order cursor

    emitter.label("__rt_hash_to_mixed_x86_loop");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the unique hash pointer for iteration
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the insertion-order cursor
    emitter.instruction("call __rt_hash_iter_next");                            // fetch the next hash entry and its mutable value address
    emitter.instruction("cmp rax, -1");                                         // did iteration reach the end sentinel?
    emitter.instruction("je __rt_hash_to_mixed_x86_stamp");                     // stamp the hash header once every entry is converted
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the next insertion-order cursor
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // save the entry value low payload word
    emitter.instruction("mov QWORD PTR [rbp - 32], r8");                        // save the entry value high payload word
    emitter.instruction("mov QWORD PTR [rbp - 40], r9");                        // save the entry runtime value tag
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save the mutable entry value address
    emitter.instruction("cmp r9, 11");                                          // is this entry already a member of a PHP reference set?
    emitter.instruction("je __rt_hash_to_mixed_x86_loop");                      // reference entries own a managed cell and must never be restamped
    emitter.instruction("cmp r9, 7");                                           // does this entry already hold a boxed Mixed cell?
    emitter.instruction("je __rt_hash_to_mixed_x86_borrowed_box");              // a releasing owner may expose an already-boxed borrowed value
    emitter.instruction("mov rsi, rdi");                                        // pass the entry key after the hash argument
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // identify the selected hash before replacing this entry
    emitter.instruction("call __rt_hash_write_guard_claim");                    // notify an active protected release that conversion publishes a new owner
    emitter.instruction("test rax, rax");                                       // inspect whether the previous owner belongs to a releasing writer
    emitter.instruction("jne __rt_hash_to_mixed_x86_owned_value");              // ordinary entries transfer their existing owner
    emitter.instruction("cmp QWORD PTR [rbp - 40], 6");                         // object storage can survive a destructor callback
    emitter.instruction("jne __rt_hash_to_mixed_x86_owned_value");              // only a borrowed object needs a new owner here
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // recover the object exposed by the releasing entry
    emitter.instruction("call __rt_incref");                                    // own it independently of the active release
    emitter.label("__rt_hash_to_mixed_x86_owned_value");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // restore the payload after key comparison
    emitter.instruction("mov r8, QWORD PTR [rbp - 32]");                        // restore the high payload word
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // restore the runtime tag
    // -- a ?ptr<T> entry boxes 0 as PHP null and any other address as an integer --
    emitter.instruction(&format!("cmp r9, {}", POINTER_ARRAY_VALUE_TYPE));      // is this entry a raw ?ptr<T> word?
    emitter.instruction("jne __rt_hash_to_mixed_x86_box_value");                // every other entry keeps its stored tag
    emitter.instruction("xor r9d, r9d");                                        // runtime tag 0 = integer for a live pointer address
    emitter.instruction("mov r10, 8");                                          // runtime tag 8 = PHP null for the null pointer word
    emitter.instruction("test rcx, rcx");                                       // is this entry the null pointer word?
    emitter.instruction("cmovz r9, r10");                                       // box 0 as PHP null
    emitter.label("__rt_hash_to_mixed_x86_box_value");
    emitter.instruction("mov rax, r9");                                         // pass the source runtime value tag to the owned-box helper
    emitter.instruction("mov rdi, rcx");                                        // pass the entry low payload word to the owned-box helper
    emitter.instruction("mov rsi, r8");                                         // pass the entry high payload word to the owned-box helper
    emitter.instruction("call __rt_hash_to_mixed_x86_box_owned");               // allocate a Mixed cell that takes over the entry payload
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the mutable entry value address
    emitter.instruction("mov QWORD PTR [r10], rax");                            // store the boxed Mixed pointer in value_lo
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // new boxed entries start outside every PHP reference set

    emitter.instruction("jmp __rt_hash_to_mixed_x86_entry_ready");              // stamp the new box without rechecking its borrowed predecessor
    emitter.label("__rt_hash_to_mixed_x86_borrowed_box");
    emitter.instruction("mov rsi, rdi");                                        // pass the key after the selected hash
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // inspect ownership of this hash entry
    emitter.instruction("call __rt_hash_write_guard_owns");                     // an ordinary Mixed cell already owns its payload
    emitter.instruction("test rax, rax");                                       // distinguish an active borrowed release
    emitter.instruction("jne __rt_hash_to_mixed_x86_entry_ready");              // preserve ordinary reference identity
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // recover the entry address after the inspection
    emitter.instruction("mov rsi, QWORD PTR [r10 - 16]");                       // pass its exact key
    emitter.instruction("mov rdx, QWORD PTR [r10 - 8]");                        // pass its normalized key length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // identify the selected hash for the owner claim
    emitter.instruction("call __rt_hash_write_guard_claim");                    // tell the releasing writer that this entry now owns a replacement
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // recover the still-borrowed old box
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // pass the old box to recursive unboxing
    emitter.instruction("call __rt_mixed_unbox");                               // peel nested boxes before any of them are freed
    emitter.instruction("mov rsi, rdx");                                        // adapt the unboxed high word to the boxing ABI
    emitter.instruction("call __rt_mixed_from_value");                          // create a fresh owner for the concrete value
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // return to the current entry after allocation
    emitter.instruction("mov QWORD PTR [r10], rax");                            // replace the borrowed box with the owned one
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // the replacement is not a PHP reference set

    emitter.label("__rt_hash_to_mixed_x86_entry_ready");
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the mutable entry value address
    emitter.instruction("mov QWORD PTR [r10 + 16], 7");                         // stamp the entry payload as boxed Mixed
    emitter.instruction("jmp __rt_hash_to_mixed_x86_loop");                     // continue converting insertion-order entries

    emitter.label("__rt_hash_to_mixed_x86_stamp");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the unique hash pointer for return
    emitter.instruction("mov QWORD PTR [rax + 16], 7");                         // stamp the hash header value_type as Mixed
    emitter.instruction("add rsp, 64");                                         // release the conversion frame slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the converted hash pointer

    emitter.label("__rt_hash_to_mixed_x86_null");
    emitter.instruction("add rsp, 64");                                         // release conversion slots without touching the sentinel
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer for the null-like return
    emitter.instruction("ret");                                                 // return the null-like source unchanged

    emitter.label_shared("__rt_hash_to_mixed_x86_box_owned");
    emitter.instruction("cmp rax, 4");                                          // only container-shaped tags can carry the null sentinel
    emitter.instruction("jl __rt_hash_to_mixed_x86_box_owned_frame");           // preserve scalar payloads verbatim
    emitter.instruction("cmp rax, 6");                                          // indexed arrays, hashes, and objects occupy tags 4 through 6
    emitter.instruction("jg __rt_hash_to_mixed_x86_box_owned_frame");           // nested Mixed and other tags use their ordinary payload
    emit_branch_if_null_container(
        emitter,
        "rdi",
        "r10",
        "__rt_hash_to_mixed_x86_box_owned_null",
    );
    emitter.instruction("jmp __rt_hash_to_mixed_x86_box_owned_frame");          // box the valid transferred container payload
    emitter.label("__rt_hash_to_mixed_x86_box_owned_null");
    emitter.instruction("mov rax, 8");                                          // normalize the transferred entry to canonical PHP null
    emitter.instruction("xor edi, edi");                                        // canonical null has no low payload word
    emitter.instruction("xor esi, esi");                                        // canonical null has no high payload word
    emitter.label("__rt_hash_to_mixed_x86_box_owned_frame");
    emitter.instruction("push rbp");                                            // preserve the conversion frame before allocating a Mixed box
    emitter.instruction("mov rbp, rsp");                                        // establish a helper frame for tag and payload words
    emitter.instruction("sub rsp, 32");                                         // reserve helper slots for tag, payload, and alignment
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the runtime value tag
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // save the low payload word
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // save the high payload word
    emitter.instruction("mov rax, 24");                                         // Mixed cells store tag plus two payload words
    emitter.instruction("call __rt_heap_alloc");                                // allocate the boxed Mixed cell
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(5))); // materialize the x86_64 Mixed heap kind word
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the heap allocation as a Mixed cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the saved runtime value tag
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store the runtime value tag in the Mixed cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the low payload word
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // store the low payload word in the Mixed cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the high payload word
    emitter.instruction("mov QWORD PTR [rax + 16], r10");                       // store the high payload word in the Mixed cell
    emitter.instruction("add rsp, 32");                                         // release the helper frame slots
    emitter.instruction("pop rbp");                                             // restore the conversion frame pointer
    emitter.instruction("ret");                                                 // return the Mixed cell pointer
}
