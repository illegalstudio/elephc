//! Purpose:
//! Emits x86_64 object-property hydration, hash conversion, and serialized-key parsing.
//!
//! Called from:
//! - `super::emit_unserialize()` after the recursive decoder and per-call context helpers.
//!
//! Key details:
//! - Manually boxed values preserve heap markers while parsed ownership moves into final storage.
//! - Every store writes the slot's high word (the string length, or zero), which clears the
//!   uninitialized marker a typed property without a default starts with.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::runtime::data::UNSER_PROPERTY_ASSIGN_PREFIX;
use crate::codegen_support::sentinels::{
    NULL_ONLY_PROPERTY_TAG, SERPROP_REFERENCE_PROPERTY_FLAG, SERPROP_FALSE_ONLY_BIT, TAGGED_SCALAR_PROPERTY_TAG, TAGGED_SCALAR_TAG_INT,
    TAGGED_SCALAR_TAG_NULL, UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
};

/// Emits x86_64 object-property storage and parsed-hash conversion helpers.
pub(super) fn emit_object_storage(emitter: &mut Emitter) {
    // -- __rt_obj_store_prop(rdi=obj, rsi=key_ptr, rdx=key_len, rcx=valbox): inject a property --
    //
    // TWO PASSES, because a serialized key is not always mangled. `serialize()` writes a
    // private property as "\0Class\0name" and a protected one as "\0*\0name", but a class with
    // a `__serialize()` chooses its own keys, and the natural spelling there is the DECLARED
    // name: Symfony's `FileResource::__serialize()` returns `['resource' => …]` for a
    // `private string $resource`. PHP resolves such a key against the class's declared
    // properties, so it lands in the private slot; matching only the mangled row left the
    // typed property uninitialized and every later read raised "must not be accessed before
    // initialization". Exact keys are matched FIRST across all rows so an explicit mangled key
    // still wins over an unmangled alias when a class has both spellings.
    emitter.label_global("__rt_obj_store_prop");
    // stdClass has no declared slots: its dynamic properties live in the hash at obj+8, so a
    // serialized property is inserted there (rdi..rcx already match `__rt_stdclass_set`).
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "r10", "_stdclass_class_id", 0);
    emitter.instruction("cmp QWORD PTR [rdi], r10");                            // is the receiver a stdClass instance?
    emitter.instruction("jne __rt_obj_store_prop_declared");                    // declared-layout classes keep the slot matcher
    emitter.instruction("jmp __rt_stdclass_set");                               // tail-call the hash-backed property store
    emitter.label("__rt_obj_store_prop_declared");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the store frame
    emitter.instruction("sub rsp, 96");                                         // reserve frame slots (class id spill included)
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the object pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the key pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the key length
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save the value box
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // class id from the object header
    crate::codegen_support::abi::emit_symbol_address(emitter, "r10", "_class_serprop_ptrs");
    emitter.instruction("shl rax, 3");                                          // class_id * 8 (pointer stride)
    emitter.instruction("add r10, rax");                                        // slot = base + class_id*8
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // property-info table for this class
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save the property-info table
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // property count
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the property count
    emitter.instruction("mov QWORD PTR [rbp - 72], 0");                         // pass 0 = key as stored, pass 1 = unmangled tail
    emitter.label("__rt_obj_store_prop_pass");
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // row index = 0
    emitter.label("__rt_obj_store_prop_loop");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the row index
    emitter.instruction("cmp rax, QWORD PTR [rbp - 48]");                       // scanned every row?
    emitter.instruction("jge __rt_obj_store_prop_pass_end");                    // this pass found nothing
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // property-info table
    emitter.instruction("shl rax, 5");                                          // index * 32 (row stride)
    emitter.instruction("add rax, r10");                                        // table + index*32
    emitter.instruction("add rax, 8");                                          // skip the count word to the row
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // save the row pointer
    emitter.instruction("mov r9, QWORD PTR [rax]");                             // row mangled key pointer
    emitter.instruction("mov rdx, QWORD PTR [rax + 8]");                        // row mangled key length
    emitter.instruction("cmp QWORD PTR [rbp - 72], 0");                         // which pass is this?
    emitter.instruction("je __rt_obj_store_prop_have_key");                     // pass 0 compares the row key verbatim
    // Narrow the row key to whatever follows its LAST NUL, which is the declared property
    // name. A row with no NUL is a public property whose key is already the declared name and
    // was compared verbatim in pass 0, so it is skipped rather than compared twice.
    emitter.instruction("xor r8, r8");                                          // scan cursor
    emitter.instruction("mov r11, -1");                                         // index of the last NUL seen
    emitter.label("__rt_obj_store_prop_tail_scan");
    emitter.instruction("cmp r8, rdx");                                         // scanned the whole row key?
    emitter.instruction("jge __rt_obj_store_prop_tail_done");                   // stop at the end of the key
    emitter.instruction("mov al, BYTE PTR [r9 + r8]");                          // row key byte
    emitter.instruction("test al, al");                                         // only NUL separators matter
    emitter.instruction("jne __rt_obj_store_prop_tail_next");                   // keep scanning past ordinary bytes
    emitter.instruction("mov r11, r8");                                         // remember this separator
    emitter.label("__rt_obj_store_prop_tail_next");
    emitter.instruction("add r8, 1");                                           // next byte
    emitter.instruction("jmp __rt_obj_store_prop_tail_scan");                   // continue scanning
    emitter.label("__rt_obj_store_prop_tail_done");
    emitter.instruction("cmp r11, -1");                                         // was any separator found?
    emitter.instruction("je __rt_obj_store_prop_next");                         // an unmangled row has no alias to try
    emitter.instruction("add r11, 1");                                          // the name starts after the separator
    emitter.instruction("add r9, r11");                                         // declared-name pointer
    emitter.instruction("sub rdx, r11");                                        // declared-name length
    emitter.label("__rt_obj_store_prop_have_key");
    emitter.instruction("cmp rdx, QWORD PTR [rbp - 24]");                       // same length as the parsed key?
    emitter.instruction("jne __rt_obj_store_prop_next");                        // lengths differ, skip
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // parsed key pointer
    emitter.instruction("xor r8, r8");                                          // byte compare cursor
    emitter.label("__rt_obj_store_prop_cmp");
    emitter.instruction("cmp r8, rdx");                                         // compared all bytes?
    emitter.instruction("jge __rt_obj_store_prop_match");                       // full match
    emitter.instruction("mov al, BYTE PTR [r9 + r8]");                          // row key byte
    emitter.instruction("mov cl, BYTE PTR [rsi + r8]");                         // parsed key byte
    emitter.instruction("cmp al, cl");                                          // bytes equal?
    emitter.instruction("jne __rt_obj_store_prop_next");                        // mismatch, skip this row
    emitter.instruction("add r8, 1");                                           // next byte
    emitter.instruction("jmp __rt_obj_store_prop_cmp");                         // continue comparing
    emitter.label("__rt_obj_store_prop_match");
    // -- a null-only untyped slot has no storage for a value: drop it, but never as a dynamic property --
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // reload the row pointer
    emitter.instruction("mov rax, QWORD PTR [rax + 24]");                       // row value tag and storage flags
    emitter.instruction("and rax, 255");                                        // storage flags never participate in value dispatch
    emitter.instruction(&format!("cmp rax, {}", NULL_ONLY_PROPERTY_TAG));       // is this the null-only property row?
    emitter.instruction("jne __rt_obj_store_prop_not_null_only");               // every other row goes through the declared-type check
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // boxed value
    emitter.instruction("cmp QWORD PTR [rax], 8");                              // is the parsed value a null?
    emitter.instruction("je __rt_obj_store_prop_ignore");                       // the slot keeps its null sentinel; the declared name must not reach the dynamic-property hash
    emitter.label("__rt_obj_store_prop_not_null_only");                         // any other value meets the row's mask, which accepts only null: PHP-style TypeError
    // -- reject a hydrated value whose boxed tag the declared property type does not accept --
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // row index
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // class id from the object header
    emitter.instruction("lea r10, [rip + _class_serpdiag_ptrs]");               // diagnostic pointer table
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // diagnostic rows for this class
    emitter.instruction("imul rax, rax, 32");                                   // diagnostic row stride
    emitter.instruction("add r10, rax");                                        // diagnostic row = base + index*32
    emitter.instruction("mov r11, QWORD PTR [r10 + 16]");                       // accepted boxed value tags
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // boxed value
    emitter.instruction("mov rax, QWORD PTR [r9]");                             // boxed value tag
    emitter.instruction("mov rcx, rax");                                        // variable shift count = boxed tag
    emitter.instruction("mov r8, 1");                                           // probe bit for the boxed tag
    emitter.instruction("shl r8, cl");                                          // tag bit
    emitter.instruction("test r11, r8");                                        // is the tag accepted for this property?
    emitter.instruction("jnz __rt_obj_store_prop_accepted");                    // a directly accepted tag needs no payload check
    emitter.instruction(&format!("test r11, {}", SERPROP_FALSE_ONLY_BIT));      // does the declared type admit a `false` member?
    emitter.instruction("jz __rt_obj_store_prop_type_error");                   // no false member: raise PHP's hydration TypeError
    emitter.instruction("cmp rax, 3");                                          // is the boxed value a bool?
    emitter.instruction("jne __rt_obj_store_prop_type_error");                  // only a bool can satisfy a declared `false`
    emitter.instruction("cmp QWORD PTR [r9 + 8], 0");                           // boxed payload (0 = false, 1 = true)
    emitter.instruction("jne __rt_obj_store_prop_type_error");                  // `true` is not a `false`
    emitter.label("__rt_obj_store_prop_accepted");
    // -- PHP widens an accepted int into a `float`/`?float` slot; retag the owned box --
    emitter.instruction("cmp QWORD PTR [r10 + 24], 0");                         // widen-int-to-float flag
    emitter.instruction("je __rt_obj_store_prop_no_widen");                     // most slots keep the parsed type
    emitter.instruction("test rax, rax");                                       // is the boxed value an int?
    emitter.instruction("jnz __rt_obj_store_prop_no_widen");                    // only an int widens
    emitter.instruction("mov r8, QWORD PTR [r9 + 8]");                          // integer payload
    emitter.instruction("cvtsi2sd xmm0, r8");                                   // convert to the PHP float value
    emitter.instruction("movq r8, xmm0");                                       // move the double bits into a GPR
    emitter.instruction("mov QWORD PTR [r9 + 8], r8");                          // store the widened payload
    emitter.instruction("mov QWORD PTR [r9], 2");                               // retag the owned box as a float
    emitter.label("__rt_obj_store_prop_no_widen");
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // reload the row pointer
    emitter.instruction("mov r8, QWORD PTR [rax + 16]");                        // property byte offset
    emitter.instruction("mov r9, QWORD PTR [rax + 24]");                        // property value tag
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // object pointer
    emitter.instruction("add r10, r8");                                         // address of the property slot
    emitter.instruction(&format!("test r9, {SERPROP_REFERENCE_PROPERTY_FLAG}")); // select inline storage or the object's native cell
    emitter.instruction("jz __rt_obj_store_prop_inline_slot");                  // inline properties already point at their payload
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // preserve the object slot and hydrate its native cell
    emitter.instruction("and r9, 255");                                         // storage flags never participate in value dispatch
    emitter.instruction("cmp r9, 7");                                           // only Mixed cells may contain a persistent PHP wrapper
    emitter.instruction("jne __rt_obj_store_prop_inline_slot");                 // raw typed cells already point at their payload
    crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
        emitter, "r10", "rdi", "r11", "__rt_obj_store_prop_inline_slot",
    );
    emitter.instruction("mov rax, r9");                                         // copy the property tag
    emitter.instruction("and rax, 255");                                        // storage flags never participate in value dispatch
    emitter.instruction("cmp rax, 6");                                          // is this a typed object property?
    emitter.instruction("je __rt_obj_store_prop_object");                       // publish the replacement before releasing the old owner
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // value box
    emitter.instruction("test r9, 0x100");                                      // is this a reference-bound slot?
    emitter.instruction("jz __rt_obj_store_prop_slot_ready");                   // a plain slot is stored into directly
    // A reference-bound slot holds a pointer to the managed cell, which keeps the value in the
    // slot's own two-word shape: hydrate THROUGH the cell so every alias of the reference sees it.
    emitter.instruction("and r9, 0xff");                                        // fold the reference flag out of the descriptor tag
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // the slot's low word is the reference-cell pointer
    emitter.instruction("test r10, r10");                                       // is there a cell to write through?
    emitter.instruction("jz __rt_obj_store_prop_reference");                    // no cell: retire the parsed box
    emitter.label("__rt_obj_store_prop_slot_ready");
    emitter.instruction("mov QWORD PTR [rbp - 72], r9");                        // preserve the property tag across the previous-value release
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // preserve the slot address across the previous-value release
    emitter.instruction("sub rsp, 16");                                         // reserve an aligned spill for the property offset
    emitter.instruction("mov QWORD PTR [rsp], r8");                             // preserve the property byte offset across the release
    emitter.instruction("mov rdi, r10");                                        // pass the property slot to the previous-value release
    emitter.instruction("mov rsi, r9");                                         // pass the compile-time property tag
    emitter.instruction("call __rt_unser_release_prev_prop");                   // release the default value this hydration overwrites
    emitter.instruction("mov r8, QWORD PTR [rsp]");                             // recover the property byte offset after the release
    emitter.instruction("add rsp, 16");                                         // release the offset spill
    emitter.instruction("mov r9, QWORD PTR [rbp - 72]");                        // recover the property tag
    emitter.instruction("mov r10, QWORD PTR [rbp - 80]");                       // recover the slot address
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // recover the parsed value box
    emitter.instruction("cmp r9, 7");                                           // is this a Mixed/untyped slot?
    emitter.instruction("je __rt_obj_store_prop_mixed");                        // store the boxed cell directly
    emitter.instruction("cmp r9, 1");                                           // is this a string slot?
    emitter.instruction("je __rt_obj_store_prop_str");                          // store pointer and length
    emitter.instruction("cmp r9, 4");                                           // is this an indexed-array slot?
    emitter.instruction("je __rt_obj_store_prop_arr");                          // convert the parsed hash to an indexed array
    emitter.instruction(&format!("cmp r9, {}", TAGGED_SCALAR_PROPERTY_TAG));    // is this an inline tagged-scalar (`?int`) slot?
    emitter.instruction("je __rt_obj_store_prop_tagged");                       // store the payload and its runtime tag inline
    emitter.instruction("mov rax, QWORD PTR [rcx + 8]");                        // typed scalar/object/hash: unbox the low word
    emitter.instruction("mov QWORD PTR [r10], rax");                            // store it inline in the slot
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // the high word marks the typed property initialized
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // hand the parsed box to the post-store finisher
    emitter.instruction("call __rt_unser_finish_stored_prop");                  // release or retain the box after the slot took its value
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    emitter.label("__rt_obj_store_prop_object");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // reload the parsed value box
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // previous object payload
    emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                        // previous slot metadata word
    emitter.instruction("mov r11, QWORD PTR [rcx + 8]");                        // replacement object payload
    emitter.instruction("mov QWORD PTR [r10], r11");                            // publish the replacement first
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // mark the typed property initialized
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "r11", UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    emitter.instruction("cmp rdx, r11");                                        // was the typed slot uninitialized?
    emitter.instruction("je __rt_obj_store_prop_object_done");                  // no old owner to release
    emitter.instruction("cmp rax, r11");                                        // is the payload the uninitialized marker?
    emitter.instruction("je __rt_obj_store_prop_object_done");                  // nothing to release
    emitter.instruction("test rax, rax");                                       // a null payload owns no object
    emitter.instruction("jz __rt_obj_store_prop_object_done");                  // skip the release
    emitter.instruction("sub rsp, 16");                                         // preserve the parsed box across a throwing destructor
    emitter.instruction("mov QWORD PTR [rsp], rcx");                            // save the parsed value box
    emitter.instruction("call __rt_decref_any");                                // release the old owner after the slot points at the replacement
    emitter.instruction("mov rcx, QWORD PTR [rsp]");                            // recover the parsed value box
    emitter.instruction("add rsp, 16");                                         // release the preservation slot
    emitter.label("__rt_obj_store_prop_object_done");
    emitter.instruction("mov rax, rcx");                                        // hand the parsed box to the post-store finisher
    emitter.instruction("call __rt_unser_finish_stored_prop");                  // retain/defer the replacement container
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    emitter.label("__rt_obj_store_prop_tagged");
    // Only an int or null reaches this arm; the declared-type check above already raised the
    // TypeError for a mismatch. See the AArch64 variant.
    emitter.instruction(&format!("cmp QWORD PTR [rcx], {}", TAGGED_SCALAR_TAG_INT)); // is the boxed value an int?
    emitter.instruction("jne __rt_obj_store_prop_tagged_null");                 // null or a mismatched type: store the canonical tagged null pair
    emitter.instruction("mov rax, QWORD PTR [rcx + 8]");                        // unbox the integer payload
    emitter.instruction("mov QWORD PTR [r10], rax");                            // payload word of the tagged slot
    emitter.instruction(&format!("mov QWORD PTR [r10 + 8], {}", TAGGED_SCALAR_TAG_INT)); // tag word: a non-null tagged int
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // hand the parsed box to the post-store finisher
    emitter.instruction("call __rt_unser_finish_stored_prop");                  // release the scalar box after the slot took its value
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    emitter.label("__rt_obj_store_prop_tagged_null");
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "rax", crate::codegen_support::NULL_SENTINEL);
    emitter.instruction("mov QWORD PTR [r10], rax");                            // canonical tagged-null payload word
    emitter.instruction(&format!("mov QWORD PTR [r10 + 8], {}", TAGGED_SCALAR_TAG_NULL)); // tag word: PHP null
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // hand the parsed box to the post-store finisher
    emitter.instruction("call __rt_unser_finish_stored_prop");                  // release the scalar box after the slot took its value
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    // See the AArch64 sibling: only a real list may be flattened into an indexed array, or every
    // string key is renumbered away.
    emitter.label("__rt_obj_store_prop_arr");
    // See the AArch64 sibling: an interpreter-built list is already an indexed array (tag 4);
    // only the decoder's parsed hash (tag 5) needs list classification and conversion.
    emitter.instruction("mov QWORD PTR [rbp - 64], r8");                        // save the property byte offset across the calls
    emitter.instruction("mov r9, QWORD PTR [rcx]");                             // boxed value tag
    emitter.instruction("cmp r9, 5");                                           // is this the decoder's parsed hash?
    emitter.instruction("jne __rt_obj_store_prop_arr_direct");                  // an indexed array is already final
    emitter.instruction("mov rdi, QWORD PTR [rcx + 8]");                        // parsed hash pointer (box low word)
    emitter.instruction("mov QWORD PTR [rbp - 80], rdi");                       // keep the parsed hash across the classification
    emitter.instruction("call __rt_array_is_list");                             // are its keys exactly 0..n-1 in order?
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");                       // restore the parsed hash pointer
    emitter.instruction("test rax, rax");                                       // a keyed array stays hash-backed
    emitter.instruction("jz __rt_obj_store_prop_arr_keep_hash");                // store the parsed hash exactly as decoded
    emitter.instruction("call __rt_hash_to_indexed_array");                     // a list is flattened for indexed property access
    emitter.instruction("jmp __rt_obj_store_prop_arr_store");                   // store whichever container was chosen
    emitter.label("__rt_obj_store_prop_arr_keep_hash");
    emitter.instruction("mov rax, rdi");                                        // the parsed hash is the stored container
    emitter.instruction("jmp __rt_obj_store_prop_arr_shared");                  // the slot needs its own owner of the unconverted container
    emitter.label("__rt_obj_store_prop_arr_direct");
    emitter.instruction("mov rax, QWORD PTR [rcx + 8]");                        // already-built array payload
    emitter.label("__rt_obj_store_prop_arr_shared");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // object pointer
    emitter.instruction("add r10, QWORD PTR [rbp - 64]");                       // slot = object + byte offset
    emitter.instruction("mov QWORD PTR [r10], rax");                            // store the container pointer
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // the high word marks the typed property initialized
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // hand the parsed box to the post-store finisher
    emitter.instruction("call __rt_unser_finish_stored_prop");                  // the finisher gives the slot its own owner of the payload
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    emitter.label("__rt_obj_store_prop_arr_store");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // object pointer
    emitter.instruction("add r10, QWORD PTR [rbp - 64]");                       // slot = object + byte offset
    emitter.instruction("mov QWORD PTR [r10], rax");                            // store the freshly built indexed-array pointer
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // the high word marks the typed property initialized
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // hand the parsed box to the parse-owner release
    emitter.instruction("call __rt_decref_mixed");                              // retire the source hash box now the slot owns the new array
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    emitter.label("__rt_obj_store_prop_str");
    emitter.instruction("mov rax, QWORD PTR [rcx + 8]");                        // string pointer from the box
    emitter.instruction("mov QWORD PTR [r10], rax");                            // store the string pointer
    emitter.instruction("mov rax, QWORD PTR [rcx + 16]");                       // string length from the box
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // store the string length
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // hand the parsed box to the post-store finisher
    emitter.instruction("call __rt_unser_finish_stored_prop");                  // transfer the string owner and free the box shell
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    // A parsed null keeps its boxed tag-8 cell like every other value: the in-band
    // NULL_SENTINEL is not a Mixed cell pointer, and every reader of the slot
    // (`=== null`, var_dump, json_encode) dereferenced it.
    emitter.label("__rt_obj_store_prop_reference");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // the slot keeps its reference cell, so the parsed box is not stored anywhere
    emitter.instruction("call __rt_unserialize_defer_data");                    // leave the cell alone (overwriting its pointer would corrupt the reference) and retire the box with its parse context
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property left untouched
    emitter.label("__rt_obj_store_prop_mixed");
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                        // current property metadata word
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "r9", crate::codegen_support::sentinels::UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    emitter.instruction("cmp r11, r9");                                         // is this Mixed property still uninitialized?
    emitter.instruction("je __rt_obj_store_prop_mixed_new");                    // a fresh slot takes the parsed box directly
    emitter.instruction("mov rdi, QWORD PTR [r10]");                            // existing Mixed value or in-band null sentinel
    emitter.instruction("cmp rdi, r9");                                         // a native cell carries the uninitialized marker in its low word
    emitter.instruction("je __rt_obj_store_prop_mixed_new");                    // a fresh native cell takes the parsed box directly
    emitter.instruction("test rdi, rdi");                                       // does the slot already own a value?
    emitter.instruction("jz __rt_obj_store_prop_mixed_new");                    // a zero slot takes the parsed box directly
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "r9", crate::codegen_support::sentinels::NULL_SENTINEL);
    emitter.instruction("cmp rdi, r9");                                         // is the slot holding the canonical null sentinel?
    emitter.instruction("je __rt_obj_store_prop_mixed_new");                    // sentinels have no box to reuse
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // parsed replacement box for the in-place reuse
    emitter.instruction("call __rt_unser_reuse_box");                           // keep the earlier reference slot tied to the new value
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored in the reused box
    emitter.label("__rt_obj_store_prop_mixed_new");
    emitter.instruction("mov QWORD PTR [r10], rcx");                            // store the boxed Mixed cell pointer
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // recover the original property row
    emitter.instruction(&format!("test QWORD PTR [r11 + 24], {SERPROP_REFERENCE_PROPERTY_FLAG}")); // a PHP wrapper's marker is outside its child slot
    emitter.instruction("jnz __rt_obj_store_prop_ret");                         // reference writes preserve adjacent storage metadata
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // the high word marks the typed property initialized
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored
    // -- declared-type mismatch: compose and throw PHP's hydration TypeError --
    emitter.label("__rt_obj_store_prop_type_error");
    // Preserve diagnostic provenance while the decoder cleanup record owns the object.
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // object pointer
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // class id from the object header
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // keep the class id until message construction
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // rejected value box
    emitter.instruction("mov rdi, QWORD PTR [r9 + 8]");                         // rejected value payload (object class resolution)
    emitter.instruction("mov rax, QWORD PTR [r9]");                             // rejected value runtime tag
    emitter.instruction("mov r10, QWORD PTR [rbp - 80]");                       // class id, from the still-owned object
    emitter.instruction("mov r9, QWORD PTR [rbp - 56]");                        // row index
    emitter.instruction("lea r11, [rip + _class_serpdiag_ptrs]");               // diagnostic pointer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // diagnostic rows for this class
    emitter.instruction("imul r9, r9, 32");                                     // diagnostic row stride
    emitter.instruction("add r11, r9");                                         // diagnostic row for this property
    emitter.instruction("mov r8, QWORD PTR [r11]");                             // message suffix pointer
    emitter.instruction("mov r9, QWORD PTR [r11 + 8]");                         // message suffix byte length
    emitter.instruction("lea rsi, [rip + _unser_property_assign_prefix]");      // "Cannot assign " prefix
    emitter.instruction(&format!("mov rdx, {}", UNSER_PROPERTY_ASSIGN_PREFIX.len())); // prefix byte length
    emitter.instruction("mov r10, 1");                                          // spell a bool value as true/false
    emitter.instruction("mov r11, QWORD PTR [rbp - 32]");                       // hand the rejected value box to the helper for release
    emitter.instruction("add rsp, 96");                                         // drop the store frame so the error helper sees a normal entry
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_unser_throw_property_type_error");            // let the decoder boundary close its context
    emitter.label("__rt_obj_store_prop_next");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the row index
    emitter.instruction("add rax, 1");                                          // advance to the next row
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // persist the row index
    emitter.instruction("jmp __rt_obj_store_prop_loop");                        // continue scanning
    emitter.label("__rt_obj_store_prop_pass_end");
    emitter.instruction("cmp QWORD PTR [rbp - 72], 0");                         // was that the verbatim pass?
    emitter.instruction("jne __rt_obj_store_prop_done");                        // both passes are spent
    emitter.instruction("mov QWORD PTR [rbp - 72], 1");                         // retry against declared names
    emitter.instruction("jmp __rt_obj_store_prop_pass");                        // rescan the rows unmangled
    emitter.label("__rt_obj_store_prop_done");
    // -- an undeclared name: a class with a dynamic-property tail keeps it, as PHP creates it --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // object pointer
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class id from the object header
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_class_object_dynamic_prop_flags");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // does this class reserve a dynamic-property tail?
    emitter.instruction("test r11, r11");                                       // classes without storage keep ignoring the name
    emitter.instruction("jz __rt_obj_store_prop_ignore");                       // drop the value as before
    crate::codegen_support::abi::emit_symbol_address(emitter, "r11", "_class_object_payload_sizes");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // class-declared payload size
    emitter.instruction("lea r11, [rax + r11 - 8]");                            // the dynamic-property pointer is the final payload word
    emitter.instruction("mov QWORD PTR [rbp - 72], r11");                       // keep the tail slot address across the hash helpers
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // current dynamic-property hash
    emitter.instruction("test rdi, rdi");                                       // an allocated hash needs no lazy creation
    emitter.instruction("jnz __rt_obj_store_prop_have_dyn_hash");               // keep the existing hash
    emitter.instruction("mov edi, 4");                                          // initial capacity of the dynamic-property hash
    emitter.instruction("mov esi, 7");                                          // value_type = 7 (boxed Mixed)
    emitter.instruction("call __rt_hash_new");                                  // allocate the missing hash
    emitter.instruction("mov rdi, rax");                                        // pass the new hash to the entry store
    emitter.label("__rt_obj_store_prop_have_dyn_hash");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // parsed key pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // parsed key length (-1 for an integer key)
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");                       // value box
    // -- an integer wire key names the property by its decimal text, as PHP does --
    emitter.instruction("cmp rdx, -1");                                         // is the key length the -1 integer-key marker?
    emitter.instruction("jne __rt_obj_store_prop_dyn_name_ready");              // string keys already carry their bytes
    emitter.instruction("sub rsp, 32");                                         // scratch buffer for the decimal digits (keeps 16-byte alignment)
    emitter.instruction("mov r8, rsi");                                         // magnitude accumulator starts as the key value
    emitter.instruction("xor r9d, r9d");                                        // negative-sign flag
    emitter.instruction("test r8, r8");                                         // is the integer key negative?
    emitter.instruction("jns __rt_obj_store_prop_dyn_digits");                  // non-negative keys convert directly
    emitter.instruction("mov r9d, 1");                                          // remember the sign
    emitter.instruction("neg r8");                                              // magnitude (PHP_INT_MIN stays valid as an unsigned value)
    emitter.label("__rt_obj_store_prop_dyn_digits");
    emitter.instruction("lea r10, [rsp + 32]");                                 // one past the end of the digit buffer
    emitter.instruction("mov r11, 10");                                         // decimal base
    emitter.label("__rt_obj_store_prop_dyn_digit_loop");
    emitter.instruction("mov rax, r8");                                         // dividend
    emitter.instruction("xor edx, edx");                                        // clear the high dividend half
    emitter.instruction("div r11");                                             // rax = quotient, rdx = remainder digit
    emitter.instruction("mov r8, rax");                                         // continue with the quotient
    emitter.instruction("add dl, 48");                                          // ASCII digit
    emitter.instruction("sub r10, 1");                                          // step back one byte
    emitter.instruction("mov BYTE PTR [r10], dl");                              // store the digit
    emitter.instruction("test r8, r8");                                         // any digits left?
    emitter.instruction("jnz __rt_obj_store_prop_dyn_digit_loop");              // until every digit is written
    emitter.instruction("test r9d, r9d");                                       // was the key negative?
    emitter.instruction("jz __rt_obj_store_prop_dyn_digits_done");              // positive keys need no sign
    emitter.instruction("sub r10, 1");                                          // room for the sign
    emitter.instruction("mov BYTE PTR [r10], 45");                              // ASCII minus
    emitter.label("__rt_obj_store_prop_dyn_digits_done");
    emitter.instruction("mov rsi, r10");                                        // name pointer (the hash persists it)
    emitter.instruction("lea rdx, [rsp + 32]");                                 // end of the digit text
    emitter.instruction("sub rdx, r10");                                        // byte length of the decimal name
    emitter.instruction("call __rt_unser_store_entry");                         // insert the property, reusing a duplicate key's box
    emitter.instruction("add rsp, 32");                                         // release the digit buffer
    emitter.instruction("jmp __rt_obj_store_prop_dyn_stored");                  // publish the possibly grown hash
    emitter.label("__rt_obj_store_prop_dyn_name_ready");
    emitter.instruction("call __rt_unser_store_entry");                         // insert the property, reusing a duplicate key's box
    emitter.label("__rt_obj_store_prop_dyn_stored");
    emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                       // reload the tail slot address
    emitter.instruction("mov QWORD PTR [r10], rax");                            // publish the possibly grown hash
    emitter.instruction("jmp __rt_obj_store_prop_ret");                         // property stored in the dynamic-property hash
    emitter.label("__rt_obj_store_prop_ignore");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // hand the ignored value box to the context owner
    emitter.instruction("call __rt_unserialize_defer_data");                    // keep the unclaimed value alive until the decode completes
    emitter.label("__rt_obj_store_prop_ret");
    emitter.instruction("add rsp, 96");                                         // deallocate the store frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller

    // -- __rt_hash_to_indexed_array(rdi=hash) -> rax=indexed array: rebuild a parsed
    // hash (boxed-Mixed values) as a native value_type-7 indexed array. --
    emitter.label_global("__rt_hash_to_indexed_array");
    emitter.instruction("push rbp");                                            // open the conversion frame
    emitter.instruction("mov rbp, rsp");                                        // set the frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve callee-saved spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rbx");                        // save rbx
    emitter.instruction("mov QWORD PTR [rbp - 16], r12");                       // save r12
    emitter.instruction("mov QWORD PTR [rbp - 24], r13");                       // save r13
    emitter.instruction("mov rbx, rdi");                                        // hash pointer
    emitter.instruction("mov rdi, 0");                                          // initial capacity 0
    emitter.instruction("mov rsi, 8");                                          // 8-byte element slots
    emitter.instruction("call __rt_array_new");                                 // allocate an empty indexed array
    emitter.instruction("mov r12, rax");                                        // destination array pointer
    emitter.instruction("xor r13, r13");                                        // hash iteration cursor
    emitter.label("__rt_hash_to_indexed_array_loop");
    emitter.instruction("mov rdi, rbx");                                        // hash pointer
    emitter.instruction("mov rsi, r13");                                        // resume cursor
    emitter.instruction("call __rt_hash_iter_next_value");                      // rcx=value low, rax=next cursor
    emitter.instruction("cmp rax, -1");                                         // iteration done?
    emitter.instruction("je __rt_hash_to_indexed_array_done");                  // stop when exhausted
    emitter.instruction("mov r13, rax");                                        // save the resume cursor
    emitter.instruction("mov rdi, r12");                                        // destination array
    emitter.instruction("mov rsi, rcx");                                        // boxed-Mixed value pointer (parsed-hash value)
    emitter.instruction("call __rt_array_push_refcounted");                     // append, transferring ownership
    emitter.instruction("mov r12, rax");                                        // array may move on COW growth
    emitter.instruction("jmp __rt_hash_to_indexed_array_loop");                 // continue iterating
    emitter.label("__rt_hash_to_indexed_array_done");
    emitter.instruction("mov rax, r12");                                        // return the indexed array
    emitter.instruction("mov rbx, QWORD PTR [rbp - 8]");                        // restore rbx
    emitter.instruction("mov r12, QWORD PTR [rbp - 16]");                       // restore r12
    emitter.instruction("mov r13, QWORD PTR [rbp - 24]");                       // restore r13
    emitter.instruction("add rsp, 32");                                         // close the conversion frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the converted array
}

/// Emits the x86_64 leaf key parser `__rt_unser_key`.
///
/// Input: `rdi`=base, `rsi`=pos, `rdx`=end. Output: `rax`=key_lo, `rdx`=key_hi (-1 for
/// an integer key, else the string byte length), `rcx`=newpos. String key pointers are
/// borrowed into the source buffer; `__rt_hash_set` persists them.
pub(super) fn emit_key(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unser_key (serialize() array key parser, leaf) ---");
    emitter.label_global("__rt_unser_key");
    emitter.instruction("cmp rsi, rdx");                                        // require a key type byte before loading it
    emitter.instruction("jae __rt_unser_key_fail_x");                           // return a sentinel cursor for a truncated key
    emitter.instruction("movzx r9d, BYTE PTR [rdi + rsi]");                     // load the key type byte
    emitter.instruction("cmp r9d, 105");                                        // ASCII 'i' (integer key)?
    emitter.instruction("je __rt_unser_key_int");                               // parse an integer key
    // -- string key: "s:" + bytelen + ":\"" + raw + "\";" --
    emitter.instruction("mov r10, rdi");                                        // base copy for cursor math
    emitter.instruction("add r10, rsi");                                        // pointer to the type byte
    emitter.instruction("add r10, 2");                                          // skip "s:" to the length digits
    emitter.instruction("xor r11, r11");                                        // length accumulator
    emitter.label("__rt_unser_key_strlen");
    emitter.instruction("movzx r9d, BYTE PTR [r10]");                           // next length byte
    emitter.instruction("cmp r9d, 48");                                         // below '0'?
    emitter.instruction("jl __rt_unser_key_strlen_done");                       // ':' terminator reached
    emitter.instruction("cmp r9d, 57");                                         // above '9'?
    emitter.instruction("jg __rt_unser_key_strlen_done");                       // ':' terminator reached
    emitter.instruction("sub r9d, 48");                                         // digit value
    emitter.instruction("imul r11, r11, 10");                                   // shift accumulator
    emitter.instruction("add r11, r9");                                         // add digit
    emitter.instruction("add r10, 1");                                          // advance cursor
    emitter.instruction("jmp __rt_unser_key_strlen");                           // continue
    emitter.label("__rt_unser_key_strlen_done");
    emitter.instruction("add r10, 2");                                          // skip ':' and opening '\"' to the raw bytes
    emitter.instruction("mov r8, r10");                                         // raw end accumulator = raw start
    emitter.instruction("add r8, r11");                                         // raw end = raw + len
    emitter.instruction("add r8, 2");                                           // skip closing '\"' and ';'
    emitter.instruction("sub r8, rdi");                                         // newpos = (raw end + 2) - base
    emitter.instruction("mov rcx, r8");                                         // key newpos
    emitter.instruction("mov rdx, r11");                                        // key_hi = string byte length
    emitter.instruction("mov rax, r10");                                        // key_lo = borrowed raw string pointer
    emitter.instruction("ret");                                                 // return the string key
    // -- integer key: "i:" + optional '-' + digits + ";" --
    emitter.label("__rt_unser_key_int");
    emitter.instruction("mov r10, rdi");                                        // base copy for cursor math
    emitter.instruction("add r10, rsi");                                        // pointer to the type byte
    emitter.instruction("add r10, 2");                                          // skip "i:" to the first digit
    emitter.instruction("xor r11, r11");                                        // digit accumulator
    emitter.instruction("xor r8, r8");                                          // negative-sign flag
    emitter.instruction("movzx r9d, BYTE PTR [r10]");                           // first numeric byte
    emitter.instruction("cmp r9d, 45");                                         // leading '-'?
    emitter.instruction("jne __rt_unser_key_int_loop");                         // no sign
    emitter.instruction("mov r8, 1");                                           // record negative sign
    emitter.instruction("add r10, 1");                                          // skip '-'
    emitter.label("__rt_unser_key_int_loop");
    emitter.instruction("movzx r9d, BYTE PTR [r10]");                           // next numeric byte
    emitter.instruction("cmp r9d, 48");                                         // below '0'?
    emitter.instruction("jl __rt_unser_key_int_done");                          // ';' terminator reached
    emitter.instruction("cmp r9d, 57");                                         // above '9'?
    emitter.instruction("jg __rt_unser_key_int_done");                          // ';' terminator reached
    emitter.instruction("sub r9d, 48");                                         // digit value
    emitter.instruction("imul r11, r11, 10");                                   // shift accumulator
    emitter.instruction("add r11, r9");                                         // add digit
    emitter.instruction("add r10, 1");                                          // advance cursor
    emitter.instruction("jmp __rt_unser_key_int_loop");                         // continue
    emitter.label("__rt_unser_key_int_done");
    emitter.instruction("test r8, r8");                                         // signed?
    emitter.instruction("jz __rt_unser_key_int_pos");                           // not signed
    emitter.instruction("neg r11");                                             // apply sign
    emitter.label("__rt_unser_key_int_pos");
    emitter.instruction("mov rcx, r10");                                        // cursor copy
    emitter.instruction("sub rcx, rdi");                                        // newpos = cursor - base
    emitter.instruction("add rcx, 1");                                          // skip the ';'
    emitter.instruction("mov rax, r11");                                        // key_lo = integer key value
    emitter.instruction("mov rdx, -1");                                         // key_hi = -1 marks an integer key
    emitter.instruction("ret");                                                 // return the integer key
    emitter.label("__rt_unser_key_fail_x");
    emitter.instruction("lea rcx, [rdx + 1]");                                  // end+1 is an impossible valid cursor
    emitter.instruction("xor eax, eax");                                        // clear key payload on failure
    emitter.instruction("xor edx, edx");                                        // clear key metadata on failure
    emitter.instruction("ret");                                                 // caller/preflight rejects the sentinel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// x86_64 rejects a hydrated value whose boxed tag the declared property type does not
    /// accept, routing it through the catchable unserialize TypeError helper instead of
    /// writing the mismatched payload.
    #[test]
    fn store_prop_rejects_a_mismatched_typed_property_on_x86_64() {
        let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
        emit_object_storage(&mut emitter);
        let asm = emitter.output();
        assert!(asm.contains("_class_serpdiag_ptrs"), "{asm}");
        assert!(asm.contains("__rt_obj_store_prop_type_error"), "{asm}");
        assert!(asm.contains("__rt_unser_throw_property_type_error"), "{asm}");
        assert!(asm.contains("_unser_property_assign_prefix"), "{asm}");
        // Only a parsed null is dropped at a null-only row; any other value meets the row's
        // mask and raises the TypeError.
        let null_only = asm.split_once("__rt_obj_store_prop_match:").unwrap().1;
        let before_mask = null_only.split_once("_class_serpdiag_ptrs").unwrap().0;
        assert!(before_mask.contains("__rt_obj_store_prop_not_null_only:"), "{asm}");
        assert!(before_mask.contains("je __rt_obj_store_prop_ignore"), "{asm}");
        // The helper reads r8 as the suffix pointer and r9 as its length, so the store path
        // must not swap them (a swap is invisible on aarch64 but corrupts the message here).
        let suffix_ptr = asm
            .find("mov r8, QWORD PTR [r11]")
            .expect("the suffix pointer must load into r8");
        let suffix_len = asm
            .find("mov r9, QWORD PTR [r11 + 8]")
            .expect("the suffix length must load into r9");
        assert!(
            suffix_ptr < suffix_len,
            "the store path passes the suffix pointer/length in the helper's order:\n{asm}"
        );
        // An accepted int into a float slot is widened, not reinterpreted.
        assert!(asm.contains("cvtsi2sd xmm0, r8"), "{asm}");
        // The previous-value release can clobber r8, so the array-store path must
        // preserve the property byte offset across that call.
        assert!(asm.contains("mov QWORD PTR [rsp], r8"), "{asm}");
        assert!(asm.contains("mov r8, QWORD PTR [rsp]"), "{asm}");
    }

    /// An undeclared name is kept in the dynamic-property tail of classes that have one,
    /// with an integer wire key spelled as its decimal property name.
    #[test]
    fn store_prop_keeps_undeclared_names_in_the_dynamic_tail_on_x86_64() {
        let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
        emit_object_storage(&mut emitter);
        let asm = emitter.output();
        let done = asm.split_once("__rt_obj_store_prop_done:").unwrap().1;
        assert!(done.contains("_class_object_dynamic_prop_flags"), "{asm}");
        assert!(done.contains("_class_object_payload_sizes"), "{asm}");
        assert!(done.contains("call __rt_unser_store_entry"), "{asm}");
        assert!(done.contains("__rt_obj_store_prop_dyn_digit_loop:"), "{asm}");
        assert!(done.contains("__rt_obj_store_prop_ignore:"), "classes without a tail still drop the name");
    }
}
