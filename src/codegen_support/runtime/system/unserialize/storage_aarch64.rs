//! Purpose:
//! Emits AArch64 object-property hydration, hash conversion, and serialized-key parsing.
//!
//! Called from:
//! - `super::emit_unserialize()` after the recursive decoder and per-call context helpers.
//!
//! Key details:
//! - Parsed Mixed ownership is transferred into object slots or rebuilt indexed arrays without extra retains.
//! - Every store writes the slot's high word (the string length, or zero), which clears the
//!   uninitialized marker a typed property without a default starts with.

use crate::codegen_support::runtime::reference_cells::REFERENCE_WIDEN_PREFIX;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::runtime::data::UNSER_PROPERTY_ASSIGN_PREFIX;
use crate::codegen_support::sentinels::{
    NULL_ONLY_PROPERTY_TAG, SERPROP_REFERENCE_PROPERTY_FLAG, SERPROP_FALSE_ONLY_BIT, TAGGED_SCALAR_PROPERTY_TAG, TAGGED_SCALAR_TAG_INT,
    TAGGED_SCALAR_TAG_NULL, UNINITIALIZED_TYPED_PROPERTY_SENTINEL,
};

/// Emits AArch64 object-property storage and parsed-hash conversion helpers.
pub(super) fn emit_object_storage(emitter: &mut Emitter) {
    // -- __rt_obj_store_prop(x0=obj, x1=key_ptr, x2=key_len, x3=valbox): inject a property --
    // Matches the (mangled) key against the class's serialize property-info table and
    // stores the parsed value into the matching object slot per the property's tag.
    emitter.label_global("__rt_obj_store_prop");
    emitter.instruction("ldr x9, [x0]");                                        // class id from the object header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_class_serprop_ptrs");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // property-info table for this class
    emitter.instruction("ldr x11, [x10]");                                      // property count
    emitter.instruction("add x12, x10, #8");                                    // rows start (skip the count word)
    emitter.instruction("mov x13, #0");                                         // row index
    emitter.label("__rt_obj_store_prop_loop");
    emitter.instruction("cmp x13, x11");                                        // scanned every row?
    emitter.instruction("b.ge __rt_obj_store_prop_done");                       // unknown key is ignored
    emitter.instruction("add x14, x12, x13, lsl #5");                           // row = rows + index*32
    emitter.instruction("ldr x4, [x14]");                                       // row mangled key pointer
    emitter.instruction("ldr x5, [x14, #8]");                                   // row mangled key length
    emitter.instruction("cmp x5, x2");                                          // same length as the parsed key?
    emitter.instruction("b.ne __rt_obj_store_prop_next");                       // lengths differ, skip
    emitter.instruction("mov x6, #0");                                          // byte compare cursor
    emitter.label("__rt_obj_store_prop_cmp");
    emitter.instruction("cmp x6, x2");                                          // compared all bytes?
    emitter.instruction("b.ge __rt_obj_store_prop_match");                      // full match
    emitter.instruction("ldrb w7, [x4, x6]");                                   // row key byte
    emitter.instruction("ldrb w8, [x1, x6]");                                   // parsed key byte
    emitter.instruction("cmp w7, w8");                                          // bytes equal?
    emitter.instruction("b.ne __rt_obj_store_prop_next");                       // mismatch, skip this row
    emitter.instruction("add x6, x6, #1");                                      // next byte
    emitter.instruction("b __rt_obj_store_prop_cmp");                           // continue comparing
    emitter.label("__rt_obj_store_prop_match");
    // -- a shared cell's value must satisfy the property it is about to bind, as PHP checks --
    emitter.instruction("ldrb w10, [x3, #-8]");                                 // heap kind of the incoming value
    emitter.instruction("cmp w10, #8");                                         // is it a reference cell?
    emitter.instruction("b.eq __rt_obj_store_prop_ref_check");                  // check it against the declaration first
    emitter.label("__rt_obj_store_prop_bind");
    emitter.instruction("str x30, [sp, #-16]!");                                // keep the return address across the reference adapter
    emitter.instruction("bl __rt_unser_prop_cell");                             // bind a reference cell or copy its value
    emitter.instruction("ldr x30, [sp], #16");                                  // restore the return address
    emitter.instruction("cbnz x3, __rt_obj_store_prop_value");                  // a box remains to be stored
    emitter.instruction("ret");                                                 // the property now shares the cell
    emitter.label("__rt_obj_store_prop_value");
    // -- a null-only untyped slot has no storage for a value: drop it, but never as a dynamic property --
    emitter.instruction("ldr x7, [x14, #24]");                                  // row value tag and storage flags
    emitter.instruction("and x7, x7, #255");                                    // storage flags never participate in value dispatch
    emitter.instruction(&format!("cmp x7, #{}", NULL_ONLY_PROPERTY_TAG));       // is this the null-only property row?
    emitter.instruction("b.ne __rt_obj_store_prop_not_null_only");              // every other row goes through the declared-type check
    emitter.instruction("ldr x7, [x3]");                                        // boxed value tag
    emitter.instruction("cmp x7, #8");                                          // is the parsed value a null?
    emitter.instruction("b.eq __rt_obj_store_prop_ignore");                     // the slot keeps its null sentinel; the declared name must not reach the dynamic-property hash
    emitter.label("__rt_obj_store_prop_not_null_only");                         // any other value meets the row's mask, which accepts only null: PHP-style TypeError
    // -- reject a hydrated value whose boxed tag the declared property type does not
    //    accept, raising PHP's TypeError instead of writing a mismatched payload --
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_class_serpdiag_ptrs");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // diagnostic rows for this class
    emitter.instruction("mov x11, #32");                                        // diagnostic row stride
    emitter.instruction("madd x10, x13, x11, x10");                             // diagnostic row = base + index*32
    emitter.instruction("ldr x12, [x10, #16]");                                 // accepted boxed value tags
    emitter.instruction("ldr x11, [x3]");                                       // boxed value tag
    emitter.instruction("mov x15, #1");                                         // probe bit for the boxed tag
    emitter.instruction("lsl x15, x15, x11");                                   // tag bit
    emitter.instruction("tst x12, x15");                                        // is the tag accepted for this property?
    emitter.instruction("b.ne __rt_obj_store_prop_accepted");                   // a directly accepted tag needs no payload check
    emitter.instruction(&format!("tst x12, #{}", SERPROP_FALSE_ONLY_BIT));      // does the declared type admit a `false` member?
    emitter.instruction("b.eq __rt_obj_store_prop_type_error");                 // no false member: raise PHP's hydration TypeError
    emitter.instruction("cmp x11, #3");                                         // is the boxed value a bool?
    emitter.instruction("b.ne __rt_obj_store_prop_type_error");                 // only a bool can satisfy a declared `false`
    emitter.instruction("ldr x15, [x3, #8]");                                   // boxed payload (0 = false, 1 = true)
    emitter.instruction("cbnz x15, __rt_obj_store_prop_type_error");            // `true` is not a `false`
    emitter.label("__rt_obj_store_prop_accepted");
    // -- PHP widens an accepted int into a `float`/`?float` slot; retag the owned box --
    emitter.instruction("ldr x12, [x10, #24]");                                 // widen-int-to-float flag
    emitter.instruction("cbz x12, __rt_obj_store_prop_no_widen");               // most slots keep the parsed type
    emitter.instruction("mov x15, x3");                                         // value box to check
    emitter.instruction("str x30, [sp, #-16]!");                                // keep the return address across the check
    emitter.instruction("bl __rt_unser_check_class");                           // does an object satisfy the named class?
    emitter.instruction("ldr x30, [sp], #16");                                  // restore the return address
    emitter.instruction("cbz x4, __rt_obj_store_prop_type_error");              // another class: raise PHP's TypeError
    emitter.instruction("tbz x12, #0, __rt_obj_store_prop_no_widen");           // only a float declaration widens
    emitter.instruction("cmp x11, #0");                                         // is the boxed value an int?
    emitter.instruction("b.ne __rt_obj_store_prop_no_widen");                   // only an int widens
    emitter.instruction("ldr x9, [x3, #8]");                                    // integer payload
    emitter.instruction("scvtf d0, x9");                                        // convert to the PHP float value
    emitter.instruction("fmov x9, d0");                                         // move the double bits into a GPR
    emitter.instruction("str x9, [x3, #8]");                                    // store the widened payload
    emitter.instruction("mov x9, #2");                                          // runtime tag 2 = float
    emitter.instruction("str x9, [x3]");                                        // retag the owned box as a float
    emitter.label("__rt_obj_store_prop_no_widen");
    emitter.instruction("ldr x6, [x14, #16]");                                  // property byte offset
    emitter.instruction("ldr x7, [x14, #24]");                                  // property value tag
    emitter.instruction("add x8, x0, x6");                                      // address of the property slot
    emitter.instruction(&format!("tst x7, #{SERPROP_REFERENCE_PROPERTY_FLAG}")); // select inline storage or the object's native cell
    emitter.instruction("b.eq __rt_obj_store_prop_inline_slot");                // inline properties already point at their payload
    emitter.instruction("ldr x8, [x8]");                                        // preserve the object slot and hydrate its native cell
    emitter.instruction("and x7, x7, #255");                                    // storage flags never participate in value dispatch
    emitter.instruction("cmp x7, #7");                                          // only Mixed cells may contain a persistent PHP wrapper
    emitter.instruction("b.ne __rt_obj_store_prop_inline_slot");                // raw typed cells already point at their payload
    crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
        emitter, "x8", "x9", "x12", "__rt_obj_store_prop_inline_slot",
    );
    emitter.instruction("and x9, x7, #255");                                    // storage flags never participate in value dispatch
    emitter.instruction("cmp x9, #6");                                          // is this a typed object property?
    emitter.instruction("b.eq __rt_obj_store_prop_object");                     // publish the replacement before releasing the old owner
    emitter.instruction("stp x3, x7, [sp, #-32]!");                             // preserve box and tag across the previous-value release
    emitter.instruction("stp x8, x30, [sp, #16]");                              // preserve slot and return address across the release
    emitter.instruction("mov x0, x8");                                          // pass the property slot to the previous-value release
    emitter.instruction("mov x1, x7");                                          // pass the compile-time property tag
    emitter.instruction("bl __rt_unser_release_prev_prop");                     // release the default value this hydration overwrites
    emitter.instruction("ldp x3, x7, [sp]");                                    // recover the parsed box and property tag
    emitter.instruction("ldp x8, x30, [sp, #16]");                              // recover the slot address and return address
    emitter.instruction("add sp, sp, #32");                                     // release the previous-value spills
    emitter.instruction("cmp x7, #7");                                          // is this a Mixed/untyped slot?
    emitter.instruction("b.eq __rt_obj_store_prop_mixed");                      // store the boxed cell directly
    emitter.instruction("cmp x7, #1");                                          // is this a string slot?
    emitter.instruction("b.eq __rt_obj_store_prop_str");                        // store pointer and length
    emitter.instruction("cmp x7, #4");                                          // is this an indexed-array slot?
    emitter.instruction("b.eq __rt_obj_store_prop_arr");                        // convert the parsed hash to an indexed array
    emitter.instruction(&format!("cmp x7, #{}", TAGGED_SCALAR_PROPERTY_TAG));   // is this an inline tagged-scalar (`?int`) slot?
    emitter.instruction("b.eq __rt_obj_store_prop_tagged");                     // store the payload and its runtime tag inline
    emitter.instruction("ldr x9, [x3, #8]");                                    // typed scalar/object/hash: unbox the low word
    emitter.instruction("str x9, [x8]");                                        // store it inline in the slot
    emitter.instruction("str xzr, [x8, #8]");                                   // the high word marks the typed property initialized
    emitter.instruction("mov x0, x3");                                          // hand the parsed box to the post-store finisher
    emitter.instruction("b __rt_unser_finish_stored_prop");                     // tail-call the finisher so the decoder return address stays intact
    emitter.label("__rt_obj_store_prop_object");
    emitter.instruction("ldr x9, [x3, #8]");                                    // replacement object payload
    emitter.instruction("ldr x10, [x8]");                                       // previous object payload
    emitter.instruction("ldr x11, [x8, #8]");                                   // previous slot metadata word
    emitter.instruction("str x9, [x8]");                                        // publish the replacement first
    emitter.instruction("str xzr, [x8, #8]");                                   // mark the typed property initialized
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "x12", UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    emitter.instruction("cmp x11, x12");                                        // was the typed slot uninitialized?
    emitter.instruction("b.eq __rt_obj_store_prop_object_done");                // no old owner to release
    emitter.instruction("cmp x10, x12");                                        // is the payload the uninitialized marker?
    emitter.instruction("b.eq __rt_obj_store_prop_object_done");                // nothing to release
    emitter.instruction("cbz x10, __rt_obj_store_prop_object_done");            // a null payload owns no object
    emitter.instruction("stp x30, x3, [sp, #-16]!");                            // preserve the return address and parsed box across a throwing destructor
    emitter.instruction("mov x0, x10");                                         // pass the previous object to the release helper
    emitter.instruction("bl __rt_decref_any");                                  // release the old owner after the slot points at the replacement
    emitter.instruction("ldp x30, x3, [sp], #16");                              // recover the return address and parsed box
    emitter.label("__rt_obj_store_prop_object_done");
    emitter.instruction("mov x0, x3");                                          // hand the parsed box to the post-store finisher
    emitter.instruction("b __rt_unser_finish_stored_prop");                     // retain/defer the replacement container
    emitter.label("__rt_obj_store_prop_tagged");
    // Only an int or null reaches this arm: the declared-type check above already raised the
    // TypeError for a string, float, bool or array, so a non-int tag here is the canonical null.
    emitter.instruction("ldr x9, [x3]");                                        // boxed value tag
    emitter.instruction(&format!("cmp x9, #{}", TAGGED_SCALAR_TAG_INT));        // is the boxed value an int?
    emitter.instruction("b.ne __rt_obj_store_prop_tagged_null");                // null or a mismatched type: store the canonical tagged null pair
    emitter.instruction("ldr x9, [x3, #8]");                                    // unbox the integer payload
    emitter.instruction("str x9, [x8]");                                        // payload word of the tagged slot
    emitter.instruction(&format!("mov x9, #{}", TAGGED_SCALAR_TAG_INT));        // runtime tag of a non-null tagged int
    emitter.instruction("str x9, [x8, #8]");                                    // tag word of the tagged slot
    emitter.instruction("mov x0, x3");                                          // hand the parsed box to the post-store finisher
    emitter.instruction("b __rt_unser_finish_stored_prop");                     // tail-call the finisher so the decoder return address stays intact
    emitter.label("__rt_obj_store_prop_tagged_null");
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "x9", crate::codegen_support::NULL_SENTINEL);
    emitter.instruction("str x9, [x8]");                                        // canonical tagged-null payload word
    emitter.instruction(&format!("mov x9, #{}", TAGGED_SCALAR_TAG_NULL));       // runtime tag of PHP null
    emitter.instruction("str x9, [x8, #8]");                                    // tag word of the tagged slot
    emitter.instruction("mov x0, x3");                                          // hand the parsed box to the post-store finisher
    emitter.instruction("b __rt_unser_finish_stored_prop");                     // tail-call the finisher so the decoder return address stays intact
    emitter.label("__rt_obj_store_prop_arr");
    emitter.instruction("sub sp, sp, #32");                                     // reserve slot, box, and return-address spills
    emitter.instruction("stp x8, x30, [sp, #16]");                              // save the slot address and return address
    emitter.instruction("str x3, [sp, #8]");                                    // preserve the parsed box across the conversion
    emitter.instruction("ldr x0, [x3, #8]");                                    // parsed hash pointer (box low word)
    emitter.instruction("bl __rt_hash_to_indexed_array");                       // materialize a native indexed array
    emitter.instruction("ldr x3, [sp, #8]");                                    // recover the parsed box after the conversion
    emitter.instruction("ldp x8, x30, [sp, #16]");                              // restore the slot address and return address
    emitter.instruction("add sp, sp, #32");                                     // release the conversion spills
    emitter.instruction("str x0, [x8]");                                        // store the indexed-array pointer
    emitter.instruction("str xzr, [x8, #8]");                                   // the high word marks the typed property initialized
    emitter.instruction("mov x0, x3");                                          // hand the parsed box to the parse-owner release
    emitter.instruction("b __rt_decref_mixed");                                 // retire the source hash box now the slot owns the new array
    emitter.label("__rt_obj_store_prop_str");
    emitter.instruction("ldr x9, [x3, #8]");                                    // string pointer from the box
    emitter.instruction("str x9, [x8]");                                        // store the string pointer
    emitter.instruction("ldr x9, [x3, #16]");                                   // string length from the box
    emitter.instruction("str x9, [x8, #8]");                                    // store the string length
    emitter.instruction("mov x0, x3");                                          // hand the parsed box to the post-store finisher
    emitter.instruction("b __rt_unser_finish_stored_prop");                     // tail-call the finisher so the decoder return address stays intact
    // A parsed null keeps its boxed tag-8 cell like every other value: the in-band
    // NULL_SENTINEL is not a Mixed cell pointer, and every reader of the slot
    // (`=== null`, var_dump, json_encode) dereferenced it.
    emitter.label("__rt_obj_store_prop_mixed");
    emitter.instruction("ldr x9, [x8, #8]");                                    // current property metadata word
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "x10", crate::codegen_support::sentinels::UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    emitter.instruction("cmp x9, x10");                                         // is this Mixed property still uninitialized?
    emitter.instruction("b.eq __rt_obj_store_prop_mixed_new");                  // a fresh slot takes the parsed box directly
    emitter.instruction("ldr x0, [x8]");                                        // existing Mixed value or in-band null sentinel
    emitter.instruction("cmp x0, x10");                                         // a native cell carries the uninitialized marker in its low word
    emitter.instruction("b.eq __rt_obj_store_prop_mixed_new");                  // a fresh native cell takes the parsed box directly
    emitter.instruction("cbz x0, __rt_obj_store_prop_mixed_new");               // a zero slot takes the parsed box directly
    crate::codegen_support::abi::emit_load_int_immediate(emitter, "x10", crate::codegen_support::sentinels::NULL_SENTINEL);
    emitter.instruction("cmp x0, x10");                                         // is the slot holding the canonical null sentinel?
    emitter.instruction("b.eq __rt_obj_store_prop_mixed_new");                  // sentinels have no box to reuse
    emitter.instruction("sub sp, sp, #32");                                     // reserve slot and return-address spills
    emitter.instruction("stp x8, x30, [sp, #16]");                              // save the slot address and return address
    emitter.instruction("mov x1, x3");                                          // parsed replacement box for the in-place reuse
    emitter.instruction("bl __rt_unser_reuse_box");                             // keep the earlier reference slot tied to the new value
    emitter.instruction("ldp x8, x30, [sp, #16]");                              // restore the slot address and return address
    emitter.instruction("add sp, sp, #32");                                     // release the reuse spills
    emitter.instruction("ret");                                                 // property stored in the reused box
    emitter.label("__rt_obj_store_prop_mixed_new");
    emitter.instruction("str x3, [x8]");                                        // store the boxed Mixed cell pointer
    emitter.instruction("ldr x9, [x14, #24]");                                  // recover the original row's storage flags
    emitter.instruction(&format!("tst x9, #{SERPROP_REFERENCE_PROPERTY_FLAG}")); // a PHP wrapper's marker is outside its child slot
    emitter.instruction("b.ne __rt_obj_store_prop_mixed_stored");               // reference writes must preserve adjacent storage metadata
    emitter.instruction("str xzr, [x8, #8]");                                   // the high word marks the typed property initialized
    emitter.label("__rt_obj_store_prop_mixed_stored");
    emitter.instruction("ret");                                                 // property stored
    // -- declared-type mismatch: compose and throw PHP's hydration TypeError --
    emitter.label("__rt_obj_store_prop_type_error");
    // The decoder cleanup record owns the unfinished object until the throw unwinds it.
    crate::codegen_support::abi::emit_symbol_address(emitter, "x4", "_class_serpdiag_ptrs");
    emitter.instruction("ldr x4, [x4, x9, lsl #3]");                            // diagnostic rows for this class
    emitter.instruction("mov x5, #32");                                         // diagnostic row stride
    emitter.instruction("madd x4, x13, x5, x4");                                // diagnostic row for this property
    emitter.instruction("ldr x5, [x4, #8]");                                    // message suffix byte length
    emitter.instruction("ldr x4, [x4]");                                        // message suffix pointer
    emitter.instruction("ldr x1, [x3, #8]");                                    // rejected value payload (object class resolution)
    emitter.instruction("ldr x0, [x3]");                                        // rejected value runtime tag
    crate::codegen_support::abi::emit_symbol_address(emitter, "x2", "_unser_property_assign_prefix");
    emitter.instruction("mov x7, x3");                                          // hand the rejected value box to the helper for release
    emitter.instruction(&format!("mov x3, #{}", UNSER_PROPERTY_ASSIGN_PREFIX.len())); // "Cannot assign " byte length
    emitter.instruction("mov x6, #1");                                          // spell a bool value as true/false
    emitter.instruction("b __rt_unser_throw_property_type_error");              // let the decoder boundary close its context
    emitter.label("__rt_obj_store_prop_next");
    emitter.instruction("add x13, x13, #1");                                    // advance to the next row
    emitter.instruction("b __rt_obj_store_prop_loop");                          // continue scanning
    emitter.label("__rt_obj_store_prop_done");
    // -- an undeclared name: a class with a dynamic-property tail keeps it, as PHP creates it --
    emitter.instruction("ldr x9, [x0]");                                        // class id from the object header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_class_object_dynamic_prop_flags");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // does this class reserve a dynamic-property tail?
    emitter.instruction("cbz x10, __rt_obj_store_prop_ignore");                 // classes without storage keep ignoring the name
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_class_object_payload_sizes");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // class-declared payload size
    emitter.instruction("sub x10, x10, #8");                                    // the dynamic-property pointer is the final payload word
    emitter.instruction("add x4, x0, x10");                                     // address of the tail slot that owns the hash
    emitter.instruction("stp x29, x30, [sp, #-96]!");                           // open a frame for the hash helpers and the digit buffer
    emitter.instruction("mov x29, sp");                                         // establish the frame pointer
    emitter.instruction("stp x1, x2, [sp, #16]");                               // keep the parsed key across the hash helpers
    emitter.instruction("stp x3, x4, [sp, #32]");                               // keep the value box and the tail slot address
    emitter.instruction("ldr x0, [x4]");                                        // current dynamic-property hash
    emitter.instruction("cbnz x0, __rt_obj_store_prop_have_dyn_hash");          // an allocated hash needs no lazy creation
    emitter.instruction("mov x0, #4");                                          // initial capacity of the dynamic-property hash
    emitter.instruction("mov x1, #7");                                          // value_type = 7 (boxed Mixed)
    emitter.instruction("bl __rt_hash_new");                                    // allocate the missing hash
    emitter.instruction("ldp x1, x2, [sp, #16]");                               // reload the parsed key
    emitter.instruction("ldp x3, x4, [sp, #32]");                               // reload the value box and the tail slot address
    emitter.label("__rt_obj_store_prop_have_dyn_hash");
    // -- an integer wire key names the property by its decimal text, as PHP does --
    emitter.instruction("cmn x2, #1");                                          // is the key length the -1 integer-key marker?
    emitter.instruction("b.ne __rt_obj_store_prop_dyn_name_ready");             // string keys already carry their bytes
    emitter.instruction("mov x5, x1");                                          // magnitude accumulator starts as the key value
    emitter.instruction("mov x6, #0");                                          // negative-sign flag
    emitter.instruction("cmp x5, #0");                                          // is the integer key negative?
    emitter.instruction("b.ge __rt_obj_store_prop_dyn_digits");                 // non-negative keys convert directly
    emitter.instruction("mov x6, #1");                                          // remember the sign
    emitter.instruction("neg x5, x5");                                          // magnitude (PHP_INT_MIN stays valid as an unsigned value)
    emitter.label("__rt_obj_store_prop_dyn_digits");
    emitter.instruction("add x7, sp, #72");                                     // one past the end of the digit buffer
    emitter.instruction("mov x8, #10");                                         // decimal base
    emitter.label("__rt_obj_store_prop_dyn_digit_loop");
    emitter.instruction("udiv x9, x5, x8");                                     // quotient
    emitter.instruction("msub x10, x9, x8, x5");                                // remainder digit
    emitter.instruction("add x10, x10, #48");                                   // ASCII digit
    emitter.instruction("sub x7, x7, #1");                                      // step back one byte
    emitter.instruction("strb w10, [x7]");                                      // store the digit
    emitter.instruction("mov x5, x9");                                          // continue with the quotient
    emitter.instruction("cbnz x5, __rt_obj_store_prop_dyn_digit_loop");         // until every digit is written
    emitter.instruction("cbz x6, __rt_obj_store_prop_dyn_digits_done");         // positive keys need no sign
    emitter.instruction("sub x7, x7, #1");                                      // room for the sign
    emitter.instruction("mov w10, #45");                                        // ASCII minus
    emitter.instruction("strb w10, [x7]");                                      // store the sign
    emitter.label("__rt_obj_store_prop_dyn_digits_done");
    emitter.instruction("add x2, sp, #72");                                     // end of the digit text
    emitter.instruction("sub x2, x2, x7");                                      // byte length of the decimal name
    emitter.instruction("mov x1, x7");                                          // name pointer (the hash persists it)
    emitter.label("__rt_obj_store_prop_dyn_name_ready");
    emitter.instruction("bl __rt_unser_store_entry");                           // insert the property, reusing a duplicate key's box
    emitter.instruction("ldr x4, [sp, #40]");                                   // reload the tail slot address
    emitter.instruction("str x0, [x4]");                                        // publish the possibly grown hash
    emitter.instruction("ldp x29, x30, [sp], #96");                             // close the frame
    emitter.instruction("ret");                                                 // property stored in the dynamic-property hash
    emit_reference_check(emitter);
    emitter.label("__rt_obj_store_prop_ignore");
    emitter.instruction("mov x0, x3");                                          // hand the ignored value box to the context owner
    emitter.instruction("b __rt_unserialize_defer_data");                       // keep the unclaimed value alive until the decode completes

    // -- __rt_hash_to_indexed_array(x0=hash) -> x0=indexed array: rebuild a parsed
    // hash (with boxed-Mixed values) as a native value_type-7 indexed array so
    // indexed-array-typed property slots match what property access expects. --
    emitter.label_global("__rt_hash_to_indexed_array");
    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // open the conversion frame
    emitter.instruction("mov x29, sp");                                         // set the frame pointer
    emitter.instruction("stp x19, x20, [sp, #16]");                             // save callee-saved temporaries
    emitter.instruction("str x21, [sp, #32]");                                  // save callee-saved cursor
    emitter.instruction("mov x19, x0");                                         // hash pointer
    emitter.instruction("mov x0, #0");                                          // initial capacity 0
    emitter.instruction("mov x1, #8");                                          // 8-byte element slots
    emitter.instruction("bl __rt_array_new");                                   // allocate an empty indexed array
    emitter.instruction("mov x20, x0");                                         // destination array pointer
    emitter.instruction("mov x21, #0");                                         // hash iteration cursor
    emitter.label("__rt_hash_to_indexed_array_loop");
    emitter.instruction("mov x0, x19");                                         // hash pointer
    emitter.instruction("mov x1, x21");                                         // resume cursor
    emitter.instruction("bl __rt_hash_iter_next_value");                        // x3=value low, x5=value tag, x0=next cursor
    emitter.instruction("cmn x0, #1");                                          // cursor == -1 (iteration done)?
    emitter.instruction("b.eq __rt_hash_to_indexed_array_done");                // stop when exhausted
    emitter.instruction("mov x21, x0");                                         // save the resume cursor
    emitter.instruction("mov x0, x20");                                         // destination array
    emitter.instruction("mov x1, x3");                                          // boxed-Mixed value pointer (parsed-hash value)
    emitter.instruction("bl __rt_array_push_refcounted");                       // append, transferring ownership
    emitter.instruction("mov x20, x0");                                         // array may move on COW growth
    emitter.instruction("b __rt_hash_to_indexed_array_loop");                   // continue iterating
    emitter.label("__rt_hash_to_indexed_array_done");
    emitter.instruction("mov x0, x20");                                         // return the indexed array
    emitter.instruction("ldr x21, [sp, #32]");                                  // restore the cursor register
    emitter.instruction("ldp x19, x20, [sp, #16]");                             // restore the temporaries
    emitter.instruction("ldp x29, x30, [sp], #48");                             // close the conversion frame
    emitter.instruction("ret");                                                 // return the converted array
}

/// Emits the out-of-line check a shared reference cell passes before a typed property binds it.
///
/// Branches back to `__rt_obj_store_prop_bind`, or releases the cell reference the property
/// took and raises the hydration `TypeError`.
fn emit_reference_check(emitter: &mut Emitter) {
    emitter.label("__rt_obj_store_prop_ref_check");
    emitter.instruction("ldr x10, [x14, #24]");                                 // row value tag and storage flags
    emitter.instruction("and x10, x10, #255");                                  // value tag of the slot
    emitter.instruction(&format!("cmp x10, #{NULL_ONLY_PROPERTY_TAG}"));        // does the slot store nothing?
    emitter.instruction("b.eq __rt_obj_store_prop_bind");                       // there is no declaration to check
    emitter.instruction("ldr x15, [x3]");                                       // value box the cell holds
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_class_serpdiag_ptrs");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // diagnostic rows for this class
    emitter.instruction("mov x11, #32");                                        // diagnostic row stride
    emitter.instruction("madd x10, x13, x11, x10");                             // row of this property
    emitter.instruction("ldr x12, [x10, #16]");                                 // accepted boxed value tags
    emitter.instruction("ldr x11, [x15]");                                      // shared value tag
    emitter.instruction("mov x4, #1");                                          // probe bit
    emitter.instruction("lsl x4, x4, x11");                                     // tag bit
    emitter.instruction("tst x12, x4");                                         // is the tag accepted?
    emitter.instruction("b.ne __rt_obj_store_prop_ref_accepted");               // yes
    emitter.instruction(&format!("tst x12, #{SERPROP_FALSE_ONLY_BIT}"));        // does the type admit only `false` of the booleans?
    emitter.instruction("b.eq __rt_obj_store_prop_ref_refused");                // no: refuse the value
    emitter.instruction("cmp x11, #3");                                         // is it a bool?
    emitter.instruction("b.ne __rt_obj_store_prop_ref_refused");                // only a bool can be `false`
    emitter.instruction("ldr x4, [x15, #8]");                                   // bool payload
    emitter.instruction("cbnz x4, __rt_obj_store_prop_ref_refused");            // `true` is not `false`
    emitter.label("__rt_obj_store_prop_ref_accepted");
    emitter.instruction("ldr x12, [x10, #24]");                                 // widen-int-to-float flag
    emitter.instruction("cbz x12, __rt_obj_store_prop_bind");                   // the value keeps its type
    emitter.instruction("str x30, [sp, #-16]!");                                // keep the return address across the check
    emitter.instruction("bl __rt_unser_check_class");                           // does an object satisfy the named class?
    emitter.instruction("ldr x30, [sp], #16");                                  // restore the return address
    emitter.instruction("cbz x4, __rt_obj_store_prop_ref_refused");             // another class: refuse the value
    emitter.instruction("tbz x12, #0, __rt_obj_store_prop_bind");               // only a float declaration widens
    emitter.instruction("cbnz x11, __rt_obj_store_prop_bind");                  // only an int widens
    emitter.instruction("ldr x4, [x3, #48]");                                   // first property already holding the cell
    emitter.instruction("cbnz x4, __rt_obj_store_prop_ref_converted");          // PHP refuses to convert its value
    emitter.instruction("ldr x4, [x15, #8]");                                   // integer payload
    emitter.instruction("scvtf d0, x4");                                        // convert to float
    emitter.instruction("str d0, [x15, #8]");                                   // widen the shared value in place
    emitter.instruction("mov x4, #2");                                          // runtime tag 2 = float
    emitter.instruction("str x4, [x15]");                                       // retag the shared value
    emitter.instruction("b __rt_obj_store_prop_bind");                          // bind the property
    emitter.label("__rt_obj_store_prop_ref_converted");
    emitter.instruction("sub sp, sp, #48");                                     // keep the box, the cell and the message text
    emitter.instruction("stp x15, x3, [sp]");                                   // value box and its cell
    emitter.instruction("mov x0, x4");                                          // the first source
    emitter.instruction("mov x1, x10");                                         // this property's diagnostic row
    emitter.instruction("bl __rt_reference_widen_suffix");                      // describe both properties
    emitter.instruction("stp x1, x2, [sp, #16]");                               // keep the message suffix
    emitter.instruction("ldr x0, [sp]");                                        // the error path releases one reference to the box
    emitter.instruction("bl __rt_incref");                                      // give it one; the cell keeps its own
    emitter.instruction("ldr x0, [sp, #8]");                                    // the cell reference this property took
    emitter.instruction("bl __rt_decref_any");                                  // the property never binds, so release it
    emitter.instruction("ldr x7, [sp]");                                        // box for the helper to release
    emitter.instruction("ldp x4, x5, [sp, #16]");                               // message suffix
    emitter.instruction("add sp, sp, #48");                                     // release the spills
    emitter.instruction("mov x0, #0");                                          // the refused value is an int
    emitter.instruction("ldr x1, [x7, #8]");                                    // its payload
    crate::codegen_support::abi::emit_symbol_address(emitter, "x2", "_reference_widen_prefix");
    emitter.instruction(&format!("mov x3, #{}", REFERENCE_WIDEN_PREFIX.len())); // prefix byte length
    emitter.instruction("mov x6, #0");                                          // no bool to spell
    emitter.instruction("b __rt_unser_throw_property_type_error");              // raise PHP's TypeError
    emitter.label("__rt_obj_store_prop_ref_refused");
    emitter.instruction("sub sp, sp, #32");                                     // keep the registers the error path reads
    emitter.instruction("stp x9, x13, [sp]");                                   // class id and row index
    emitter.instruction("stp x15, x3, [sp, #16]");                              // rejected value box and its cell
    emitter.instruction("mov x0, x15");                                         // the error path releases one reference to the box
    emitter.instruction("bl __rt_incref");                                      // give it one; the cell keeps its own
    emitter.instruction("ldr x0, [sp, #24]");                                   // the cell reference this property took
    emitter.instruction("bl __rt_decref_any");                                  // the property never binds, so release it
    emitter.instruction("ldp x9, x13, [sp]");                                   // restore the class id and row index
    emitter.instruction("ldr x3, [sp, #16]");                                   // restore the rejected box
    emitter.instruction("add sp, sp, #32");                                     // release the spills
    emitter.instruction("b __rt_obj_store_prop_type_error");                    // raise PHP's TypeError
}

/// Emits the AArch64 leaf key parser `__rt_unser_key`.
///
/// Input: `x0`=base, `x1`=pos, `x2`=end. Output: `x0`=key_lo (int value or string
/// pointer), `x1`=key_hi (-1 for an integer key, else the string byte length), `x2`=newpos.
/// String key pointers are borrowed into the source buffer; `__rt_hash_set` persists them.
pub(super) fn emit_key(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unser_key (serialize() array key parser, leaf) ---");
    emitter.label_global("__rt_unser_key");
    emitter.instruction("cmp x1, x2");                                          // require a key type byte before loading it
    emitter.instruction("b.hs __rt_unser_key_fail");                            // return a sentinel cursor for a truncated key
    emitter.instruction("ldrb w9, [x0, x1]");                                   // load the key type byte
    emitter.instruction("cmp w9, #105");                                        // ASCII 'i' (integer key)?
    emitter.instruction("b.eq __rt_unser_key_int");                             // parse an integer key
    // -- string key: "s:" + bytelen + ":\"" + raw + "\";" --
    emitter.instruction("add x10, x0, x1");                                     // pointer to the type byte
    emitter.instruction("add x10, x10, #2");                                    // skip "s:" to the length digits
    emitter.instruction("mov x11, #0");                                         // length accumulator
    emitter.label("__rt_unser_key_strlen");
    emitter.instruction("ldrb w9, [x10]");                                      // next length byte
    emitter.instruction("cmp w9, #48");                                         // below '0'?
    emitter.instruction("b.lt __rt_unser_key_strlen_done");                     // ':' terminator reached
    emitter.instruction("cmp w9, #57");                                         // above '9'?
    emitter.instruction("b.gt __rt_unser_key_strlen_done");                     // ':' terminator reached
    emitter.instruction("sub w9, w9, #48");                                     // digit value
    emitter.instruction("mov x12, #10");                                        // decimal base
    emitter.instruction("mul x11, x11, x12");                                   // shift accumulator
    emitter.instruction("add x11, x11, x9");                                    // add digit
    emitter.instruction("add x10, x10, #1");                                    // advance cursor
    emitter.instruction("b __rt_unser_key_strlen");                             // continue
    emitter.label("__rt_unser_key_strlen_done");
    emitter.instruction("add x10, x10, #2");                                    // skip ':' and opening '\"' to the raw bytes
    emitter.instruction("add x12, x10, x11");                                   // raw end = raw + len
    emitter.instruction("add x12, x12, #2");                                    // skip closing '\"' and ';'
    emitter.instruction("sub x2, x12, x0");                                     // newpos = (raw end + 2) - base
    emitter.instruction("mov x1, x11");                                         // key_hi = string byte length
    emitter.instruction("mov x0, x10");                                         // key_lo = borrowed raw string pointer
    emitter.instruction("ret");                                                 // return the string key
    // -- integer key: "i:" + optional '-' + digits + ";" --
    emitter.label("__rt_unser_key_int");
    emitter.instruction("add x10, x0, x1");                                     // pointer to the type byte
    emitter.instruction("add x10, x10, #2");                                    // skip "i:" to the first digit
    emitter.instruction("mov x11, #0");                                         // digit accumulator
    emitter.instruction("mov x13, #0");                                         // negative-sign flag
    emitter.instruction("ldrb w9, [x10]");                                      // first numeric byte
    emitter.instruction("cmp w9, #45");                                         // leading '-'?
    emitter.instruction("b.ne __rt_unser_key_int_loop");                        // no sign
    emitter.instruction("mov x13, #1");                                         // record negative sign
    emitter.instruction("add x10, x10, #1");                                    // skip '-'
    emitter.label("__rt_unser_key_int_loop");
    emitter.instruction("ldrb w9, [x10]");                                      // next numeric byte
    emitter.instruction("cmp w9, #48");                                         // below '0'?
    emitter.instruction("b.lt __rt_unser_key_int_done");                        // ';' terminator reached
    emitter.instruction("cmp w9, #57");                                         // above '9'?
    emitter.instruction("b.gt __rt_unser_key_int_done");                        // ';' terminator reached
    emitter.instruction("sub w9, w9, #48");                                     // digit value
    emitter.instruction("mov x12, #10");                                        // decimal base
    emitter.instruction("mul x11, x11, x12");                                   // shift accumulator
    emitter.instruction("add x11, x11, x9");                                    // add digit
    emitter.instruction("add x10, x10, #1");                                    // advance cursor
    emitter.instruction("b __rt_unser_key_int_loop");                           // continue
    emitter.label("__rt_unser_key_int_done");
    emitter.instruction("cbz x13, __rt_unser_key_int_pos");                     // not signed
    emitter.instruction("neg x11, x11");                                        // apply sign
    emitter.label("__rt_unser_key_int_pos");
    emitter.instruction("sub x2, x10, x0");                                     // newpos = cursor - base
    emitter.instruction("add x2, x2, #1");                                      // skip the ';'
    emitter.instruction("mov x0, x11");                                         // key_lo = integer key value
    emitter.instruction("mov x1, #-1");                                         // key_hi = -1 marks an integer key
    emitter.instruction("ret");                                                 // return the integer key
    emitter.label("__rt_unser_key_fail");
    emitter.instruction("mov x0, #0");                                          // clear key payload on failure
    emitter.instruction("mov x1, #0");                                          // clear key metadata on failure
    emitter.instruction("add x2, x2, #1");                                      // end+1 is an impossible valid cursor
    emitter.instruction("ret");                                                 // caller/preflight rejects the sentinel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every AArch64 target rejects a hydrated value whose boxed tag the declared property
    /// type does not accept, routing it through the catchable unserialize TypeError helper
    /// instead of writing the mismatched payload.
    #[test]
    fn store_prop_rejects_a_mismatched_typed_property_on_every_aarch64_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_object_storage(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("_class_serpdiag_ptrs"), "{name}: {asm}");
            assert!(asm.contains("__rt_obj_store_prop_type_error"), "{name}: {asm}");
            assert!(asm.contains("__rt_unser_throw_property_type_error"), "{name}: {asm}");
            assert!(asm.contains("_unser_property_assign_prefix"), "{name}: {asm}");
            // Only a parsed null is dropped at a null-only row; any other value meets the row's
            // mask and raises the TypeError.
            let null_only = asm.split_once("__rt_obj_store_prop_match:").unwrap().1;
            let before_mask = null_only.split_once("_class_serpdiag_ptrs").unwrap().0;
            assert!(before_mask.contains("__rt_obj_store_prop_not_null_only:"), "{name}: {asm}");
            assert!(before_mask.contains("b.eq __rt_obj_store_prop_ignore"), "{name}: {asm}");
            // An accepted int into a float slot is widened, not reinterpreted.
            assert!(asm.contains("scvtf d0, x9"), "{name}: {asm}");
        }
    }

    /// An undeclared name is kept in the dynamic-property tail of classes that have one,
    /// with an integer wire key spelled as its decimal property name.
    #[test]
    fn store_prop_keeps_undeclared_names_in_the_dynamic_tail_on_every_aarch64_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_object_storage(&mut emitter);
            let asm = emitter.output();
            let done = asm.split_once("__rt_obj_store_prop_done:").unwrap().1;
            assert!(done.contains("_class_object_dynamic_prop_flags"), "{name}");
            assert!(done.contains("_class_object_payload_sizes"), "{name}");
            assert!(done.contains("__rt_unser_store_entry"), "{name}");
            assert!(done.contains("__rt_obj_store_prop_dyn_digit_loop:"), "{name}");
            assert!(done.contains("__rt_obj_store_prop_ignore:"), "{name}: classes without a tail still drop the name");
        }
    }
}
