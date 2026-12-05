//! Purpose:
//! Emits AArch64 value predicates, raw handles, and cast wrappers.
//!
//! Called from:
//! - The eval bridge runtime facade and sibling bridge emitters.
//!
//! Key details:
//! - Mixed tag dispatch and raw heap ownership are preserved.

use super::*;

/// Emits AArch64 value predicates, raw handles, and cast wrappers.
pub(super) fn emit_aarch64_casts(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_is_array_like");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // preserve the C caller while resolving a persistent reference
    emitter.instruction("bl __rt_mixed_deref");                                 // inspect the current array or object behind any reference wrappers
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore linkage before the leaf predicate branches
    emitter.instruction("cbz x0, __elephc_eval_value_is_array_like_false");     // null handles cannot be indexed as arrays
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x0");
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // tag 4 = indexed array
    emitter.instruction("b.eq __elephc_eval_value_is_array_like_true");         // indexed arrays are valid eval array-write receivers
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::ASSOC_ARRAY);                                          // tag 5 = associative array
    emitter.instruction("b.eq __elephc_eval_value_is_array_like_true");         // associative arrays are valid eval array-write receivers
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::OBJECT);                                          // tag 6 = object
    emitter.instruction("b.eq __elephc_eval_value_is_array_like_true");         // ArrayAccess-capable objects are delegated to runtime set helpers
    emitter.label("__elephc_eval_value_is_array_like_false");
    emitter.instruction("mov x0, #0");                                          // report false for scalar and null values
    emitter.instruction("ret");                                                 // return the boolean result to Rust
    emitter.label("__elephc_eval_value_is_array_like_true");
    emitter.instruction("mov x0, #1");                                          // report true for array-like values
    emitter.instruction("ret");                                                 // return the boolean result to Rust

    label_c_global(emitter, "__elephc_eval_value_is_null");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while unboxing the Mixed cell
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across mixed_unbox
    emitter.instruction("mov x29, sp");                                         // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_unbox");                                 // unwrap nested Mixed cells to a concrete runtime tag
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::NULL);                                          // runtime tag 8 means PHP null
    emitter.instruction("cset x0, eq");                                         // return true when the unboxed tag is null
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the null-check wrapper frame
    emitter.instruction("ret");                                                 // return the boolean result to Rust

    label_c_global(emitter, "__elephc_eval_value_type_tag");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while unboxing the Mixed cell
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across mixed_unbox
    emitter.instruction("mov x29, sp");                                         // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_unbox");                                 // unwrap nested Mixed cells and return the concrete runtime tag
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the type-tag wrapper frame
    emitter.instruction("ret");                                                 // return the unboxed runtime tag to Rust

    label_c_global(emitter, "__elephc_eval_value_invoker_ref_cell");
    emitter.instruction("mov x1, x0");                                          // pass the staged Mixed slot address as marker payload
    emitter.instruction(&format!("mov x0, #{}", INVOKER_ARG_REF_CELL_TAG));     // runtime tag 11 marks descriptor-invoker by-reference args
    emitter.instruction(&format!("mov x2, #{}", EVAL_RUNTIME_TAG_MIXED));       // source tag 7 tells invoker fallback paths the slot stores Mixed
    emitter.instruction("b __rt_mixed_from_value");                             // box the marker cell and return it to Rust

    label_c_global(emitter, "__elephc_eval_value_invoker_raw_ref_cell");
    emitter.instruction("mov x2, x1");                                          // pass the staged raw slot source tag as marker metadata
    emitter.instruction("mov x1, x0");                                          // pass the staged raw slot address as marker payload
    emitter.instruction(&format!("mov x0, #{}", INVOKER_ARG_REF_CELL_TAG));     // runtime tag 11 marks descriptor-invoker by-reference args
    emitter.instruction("b __rt_mixed_from_value");                             // box the marker cell and return it to Rust

    elephc_memoir::values::eval_raw_values::emit(emitter);

    label_c_global(emitter, "__elephc_eval_value_object_identity");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while unboxing the object cell
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across mixed_unbox
    emitter.instruction("mov x29, sp");                                         // establish a stable object-identity wrapper frame
    emitter.instruction("bl __rt_mixed_unbox");                                 // unwrap nested Mixed cells to tag and object payload
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::OBJECT);                                          // runtime tag 6 means PHP object
    emitter.instruction("csel x0, x1, xzr, eq");                                // return the object payload pointer or zero on mismatch
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the object-identity wrapper frame
    emitter.instruction("ret");                                                 // return the object identity pointer to Rust

    // `__elephc_eval_value_object_handle` is the PHP OBJECT HANDLE, not the address:
    // the magician's `spl_object_id` / `spl_object_hash` must agree with the AOT
    // engine and with `var_dump`'s `#N`, and all three read the same pool. The
    // address-shaped `object_identity` above stays as it is because destructor
    // bookkeeping keys on the storage, not on the PHP-visible handle.
    label_c_global(emitter, "__elephc_eval_value_object_handle");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while unboxing the object cell
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across nested calls
    emitter.instruction("mov x29, sp");                                         // establish a stable object-handle wrapper frame
    emitter.instruction("bl __rt_mixed_unbox");                                 // unwrap nested Mixed cells to tag and object payload
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::OBJECT);                                          // runtime tag 6 means PHP object
    emitter.instruction("b.ne __elephc_eval_value_object_handle_zero");         // non-object values carry no PHP handle
    emitter.instruction("mov x0, x1");                                          // pass the unboxed object payload to the handle pool
    emitter.instruction("bl __rt_object_handle_of");                            // x0 = this object's PHP handle
    emitter.instruction("b __elephc_eval_value_object_handle_done");            // return the resolved handle
    emitter.label("__elephc_eval_value_object_handle_zero");
    emitter.instruction("mov x0, #0");                                          // report "no handle" for non-object values
    emitter.label("__elephc_eval_value_object_handle_done");
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the object-handle wrapper frame
    emitter.instruction("ret");                                                 // return the PHP object handle to Rust

    label_c_global(emitter, "__elephc_eval_value_cast_int");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while casting and boxing the value
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across helper calls
    emitter.instruction("mov x29, sp");                                         // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_cast_int");                              // cast the boxed eval value to a PHP integer payload
    emitter.instruction("mov x1, x0");                                          // move the integer cast result into mixed value_lo
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = integer
    emitter.instruction("mov x2, xzr");                                         // integer payloads do not use a high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the cast integer result for Rust
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the cast wrapper frame
    emitter.instruction("ret");                                                 // return the boxed integer cast result to Rust

    label_c_global(emitter, "__elephc_eval_value_cast_float");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while casting and boxing the value
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across helper calls
    emitter.instruction("mov x29, sp");                                         // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_cast_float");                            // cast the boxed eval value to a PHP double payload
    emitter.instruction("fmov x1, d0");                                         // move the double cast bits into mixed value_lo
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::FLOAT);                                          // runtime tag 2 = double
    emitter.instruction("mov x2, xzr");                                         // double payloads do not use a high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the cast double result for Rust
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the cast wrapper frame
    emitter.instruction("ret");                                                 // return the boxed double cast result to Rust

    label_c_global(emitter, "__elephc_eval_value_cast_string");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while unboxing and boxing the string result
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across helper calls
    emitter.instruction("mov x29, sp");                                         // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_unbox");                                 // expose the concrete payload tag and value words
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT); // is the eval value an integer?
    emitter.instruction("b.eq __elephc_eval_value_cast_string_int");            // integers cast through decimal formatting
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING); // is the eval value already a string?
    emitter.instruction("b.eq __elephc_eval_value_cast_string_box");            // strings can be boxed through the normal ownership path
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::FLOAT); // is the eval value a double?
    emitter.instruction("b.eq __elephc_eval_value_cast_string_float");          // doubles cast through decimal formatting
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::BOOL);                                          // is the eval value a boolean?
    emitter.instruction("b.eq __elephc_eval_value_cast_string_bool");           // booleans cast to "1" or the empty string
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::RESOURCE);                                          // is the eval value a resource?
    emitter.instruction("b.eq __elephc_eval_value_cast_string_resource");       // resources render as PHP's "Resource id #N"
    emitter.label("__elephc_eval_value_cast_string_empty");
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("mov x1, xzr");                                         // unsupported and falsey payloads use an empty string pointer
    emitter.instruction("mov x2, xzr");                                         // unsupported and falsey payloads use an empty string length
    emitter.instruction("bl __rt_mixed_from_value");                            // box the empty string result for Rust
    emitter.instruction("b __elephc_eval_value_cast_string_done");              // restore the wrapper frame and return
    emitter.label("__elephc_eval_value_cast_string_int");
    emitter.instruction("mov x0, x1");                                          // pass the integer payload to decimal formatting
    emitter.instruction("bl __rt_itoa");                                        // format the integer cast result as a string pair
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the formatted integer string
    emitter.instruction("b __elephc_eval_value_cast_string_done");              // restore the wrapper frame and return
    emitter.label("__elephc_eval_value_cast_string_box");
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the existing string payload once
    emitter.instruction("b __elephc_eval_value_cast_string_done");              // restore the wrapper frame and return
    emitter.label("__elephc_eval_value_cast_string_resource");
    emitter.instruction("mov x0, x1");                                          // pass the native resource payload to the display formatter
    emitter.instruction("bl __rt_resource_to_string");                          // format "Resource id #N" into the shared concat scratch (x1/x2)
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the borrowed resource display string
    emitter.instruction("b __elephc_eval_value_cast_string_done");              // restore the wrapper frame and return
    emitter.label("__elephc_eval_value_cast_string_float");
    emitter.instruction("fmov d0, x1");                                         // move the double payload bits into the FP argument register
    crate::codegen_support::runtime::emit_nan_string_coercion_probe(emitter, "__elephc_eval_value_cast_string_float_no_nan");
    emitter.instruction("bl __rt_ftoa");                                        // format the double cast result as a string pair
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the formatted double string
    emitter.instruction("b __elephc_eval_value_cast_string_done");              // restore the wrapper frame and return
    emitter.label("__elephc_eval_value_cast_string_bool");
    emitter.instruction("cbz x1, __elephc_eval_value_cast_string_empty");       // false casts to the empty string
    emitter.instruction("mov x0, x1");                                          // pass the true payload to decimal formatting
    emitter.instruction("bl __rt_itoa");                                        // format true as the string "1"
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the true string result
    emitter.label("__elephc_eval_value_cast_string_done");
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the string-cast wrapper frame
    emitter.instruction("ret");                                                 // return the boxed string cast result to Rust

    label_c_global(emitter, "__elephc_eval_value_cast_bool");
    emitter.instruction("sub sp, sp, #16");                                     // allocate a wrapper frame while casting and boxing the value
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address across helper calls
    emitter.instruction("mov x29, sp");                                         // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_cast_bool");                             // cast the boxed eval value to PHP truthiness
    emitter.instruction("mov x1, x0");                                          // move the boolean cast result into mixed value_lo
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::BOOL);                                          // runtime tag 3 = boolean
    emitter.instruction("mov x2, xzr");                                         // boolean payloads do not use a high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the cast boolean result for Rust
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the cast wrapper frame
    emitter.instruction("ret");                                                 // return the boxed boolean cast result to Rust

    label_c_global(emitter, "__elephc_eval_value_int");
    emitter.instruction("mov x1, x0");                                          // move the C integer argument into the mixed payload slot
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = integer
    emitter.instruction("mov x2, xzr");                                         // integer payloads do not use a high word
    emitter.instruction("b __rt_mixed_from_value");                             // box the integer payload and return to Rust

    label_c_global(emitter, "__elephc_eval_value_resource");
    emitter.instruction("mov x1, x0");                                          // move the C resource id into the mixed payload slot
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::RESOURCE);                                          // runtime tag 9 = resource
    emitter.instruction("mov x2, xzr");                                         // resource payloads do not use a high word
    emitter.instruction("b __rt_mixed_from_value");                             // box the resource payload and return to Rust

    label_c_global(emitter, "__elephc_eval_value_hash_context");
    emitter.instruction("mov x1, x0");                                          // move the eval hash-context table key into the mixed payload slot
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::RESOURCE);                                          // runtime tag 9 = resource, the shape eval's hash builtins read back
    elephc_memoir::emit_load_resource_kind(emitter, "x2", elephc_memoir::ResourceKind::EVAL_INERT); // eval-owned inert handle has no PHP id or destructor
    emitter.instruction("b __rt_mixed_from_value");                             // box the inert hash-context payload and return to Rust

    label_c_global(emitter, "__elephc_eval_value_float");
    emitter.instruction("fmov x1, d0");                                         // move the C double bits into the mixed payload slot
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::FLOAT);                                          // runtime tag 2 = double
    emitter.instruction("mov x2, xzr");                                         // double payloads do not use a high word
    emitter.instruction("b __rt_mixed_from_value");                             // box the double payload and return to Rust

    label_c_global(emitter, "__elephc_eval_value_string");
    emitter.instruction("mov x2, x1");                                          // move the C string length into mixed value_hi
    emitter.instruction("mov x1, x0");                                          // move the C string pointer into mixed value_lo
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("b __rt_mixed_from_value");                             // persist and box the string payload for eval

    label_c_global(emitter, "__elephc_eval_value_serialize");
    emitter.instruction("sub sp, sp, #16");                                     // reserve a wrapper frame across unbox and serialize
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_unbox");                                 // expose the concrete tag and payload words
    emitter.instruction("bl __rt_serialize_call_value");                        // serialize the tagged value through the shared runtime
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the serialized string
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the serialize wrapper frame
    emitter.instruction("ret");                                                 // return the boxed serialized string to Rust

    label_c_global(emitter, "__elephc_eval_value_unserialize");
    emitter.instruction("sub sp, sp, #48");                                     // reserve slots for pointer/length and the boxed result
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish a stable wrapper frame pointer
    emitter.instruction("bl __rt_mixed_cast_string");                           // coerce the eval value to PHP's string context
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save the string pointer and length across context calls
    emitter.instruction("bl __rt_unserialize_begin");                           // start an isolated unserialize context
    emitter.instruction("bl __rt_unserialize_inherit_policy");                  // use the default allowed-classes policy
    abi::emit_store_zero_to_symbol(emitter, "_unser_call_line", 0);             // eval warnings report the fragment root line
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // restore the string pointer and length
    emitter.instruction("bl __rt_unserialize_mixed");                           // parse the payload into a boxed Mixed value
    emitter.instruction("str x0, [sp, #16]");                                   // save the boxed result across context teardown
    emitter.instruction("bl __rt_unserialize_end");                             // close the unserialize context
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the parse result
    emitter.instruction("cbnz x0, __elephc_eval_value_unserialize_done");       // preserve a successful boxed value
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::BOOL);                                          // runtime tag 3 = boolean
    emitter.instruction("mov x1, xzr");                                         // false has no low payload word
    emitter.instruction("mov x2, xzr");                                         // false has no high payload word
    emitter.instruction("bl __rt_mixed_from_value");                            // box PHP's false parse failure
    emitter.label("__elephc_eval_value_unserialize_done");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the unserialize wrapper frame
    emitter.instruction("ret");                                                 // return the boxed unserialized value to Rust

}
