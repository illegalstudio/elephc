//! Purpose:
//! Emits the `__rt_mixed_array_get` runtime helper for `$mixed[$key]` access.
//! Routes boxed JSON-style values to string, indexed-array, hash, stdClass, or `ArrayAccess` paths.
//!
//! Called from:
//! - `crate::codegen_support::runtime::objects::emit_mixed_array_get()`.
//!
//! Key details:
//! - The key tuple matches `emit_normalized_hash_key`: int keys use `key_hi = -1`.
//! - Mode bit zero enables read warnings; bit one selects attached internal SPL storage.
//! - Callers pass an explicit warning flag so normal reads diagnose missing/null
//!   offsets while `isset()`/`??` keep the same helper quiet.
//! - Boxed strings share PHP's negative-index, numeric-string, missing-offset, and TypeError rules.
//! - A container payload that is null or the in-band null-container sentinel
//!   (`NULL_SENTINEL`, materialized by a missed read forwarded through a ternary merge)
//!   is treated as an absent container and also returns `Mixed(null)` (issue #585).
//! - Every successful return is an owned `Mixed*`; borrowed array/hash slots are retained first.
//! - A PHP offset getter's boxed key is an unwind-visible owner until the call returns.
//! - Objects resolve in two steps: the runtime's OWN containers by class id, then any PHP class
//!   declaring `ArrayAccess`, through the dense `_class_offsetget_ptrs` table. Without the second
//!   step a synthetic `ArrayObject` read as `$m["a"]` answered null while `$m->offsetGet("a")` on
//!   the SAME object answered correctly.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::emit_branch_if_null_container;

const STRING_OFFSET_TYPE_ERROR_MSG_LEN: usize =
    "Cannot access offset of type string on string".len();

/// Dispatches to the target-specific `__rt_mixed_array_get` emitter.
///
/// Checks `emitter.target.arch` and routes to either `emit_mixed_array_get_x86_64`
/// (SysV ABI) or `emit_mixed_array_get_aarch64` (AAPCS64). The helper is emitted
/// once into the runtime object and is called by generated code for `$mixed[$key]`
/// access on a boxed `Mixed` value.
pub fn emit_mixed_array_get(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_mixed_array_get_x86_64(emitter);
        return;
    }
    emit_mixed_array_get_aarch64(emitter);
}

/// Selects a trusted attached getter for write context, retaining the ordinary getter fallback.
fn emit_offset_get_table(emitter: &mut Emitter, stack_bias: usize) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x12, [sp, #{}]", 40 + stack_bias)); // recover mode above any published operand-owner record
            emitter.instruction("tbz x12, #1, 976f");                           // ordinary reads always use the public offset getter
            abi::emit_symbol_address(emitter, "x12", "_class_offsetget_forwrite_ptrs");
            emitter.instruction("ldr x12, [x12, x11, lsl #3]");                 // only inherited internal SPL getters have an attached entry
            emitter.instruction("cbnz x12, 977f");                              // a trusted private selector already supplies the final method pointer
        }
        Arch::X86_64 => {
            emitter.instruction("test QWORD PTR [rbp - 32], 2");                // write fetches request the private attached selector
            emitter.instruction("jz 976f");                                     // reads and quiet probes use public offsetGet
            abi::emit_symbol_address(emitter, "r12", "_class_offsetget_forwrite_ptrs");
            emitter.instruction("mov r12, QWORD PTR [r12 + r11 * 8]");          // user overrides have zero entries and keep their ordinary behavior
            emitter.instruction("test r12, r12");                               // test the selected attached entry
            emitter.instruction("jnz 977f");                                    // skip public lookup when trusted native storage is selected
        }
    }
    emitter.label("976");
    match emitter.target.arch {
        Arch::AArch64 => abi::emit_symbol_address(emitter, "x12", "_class_offsetget_ptrs"),
        Arch::X86_64 => abi::emit_symbol_address(emitter, "r12", "_class_offsetget_ptrs"),
    }
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("ldr x12, [x12, x11, lsl #3]"),    // resolve the concrete or inherited public offset getter
        Arch::X86_64 => {
            emitter.instruction("mov r12, QWORD PTR [r12 + r11 * 8]");          // resolve the concrete or inherited public offset getter
        }
    }
    emitter.label("977");
}

/// Emits `__rt_mixed_array_get` for ARM64 (AAPCS64 ABI).
///
/// Inputs arrive in `x0` = mixed_ptr, `x1` = key_lo, `x2` = key_hi,
/// `x3` = nonzero when missing/null-offset warnings are enabled.
/// Returns an owned pointer to a boxed `Mixed` cell in `x0`.
///
/// The function dispatches on the mixed value's tag:
/// - Tag 1 → string offset path
/// - Tag 4 → indexed array path
/// - Tag 5 → associative array path
/// - Tag 6 → stdClass object path
/// - All others → null (boxed `Mixed(null)`)
///
/// For indexed arrays the key must be integer (`key_hi == -1` sentinel); string keys
/// return null. For objects, `stdClass` supports string keys only, the runtime's own SPL
/// containers dispatch by class id, and any other class reaches its `ArrayAccess::offsetGet`
/// through `_class_offsetget_ptrs`; a class declaring no such interface returns null. Missing keys return null. All paths that
/// produce a value box it through `__rt_mixed_from_value` except when storage already
/// holds a boxed `Mixed` pointer (tag 7), which is retained before returning.
fn emit_mixed_array_get_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_array_get ---");
    emitter.label_global("__rt_mixed_array_get");

    // Stack:
    //   [sp, #0]  = mixed_ptr
    //   [sp, #8]  = key_lo
    //   [sp, #16] = key_hi
    //   [sp, #24] = saved x29
    //   [sp, #32] = saved x30
    //   [sp, #40] = warn_on_missing
    emitter.instruction("sub sp, sp, #48");                                     // reserve frame: 3 inputs + saved fp/lr (16-byte aligned)
    emitter.instruction("stp x29, x30, [sp, #24]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #24");                                    // set new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save mixed_ptr
    emitter.instruction("str x1, [sp, #8]");                                    // save key_lo
    emitter.instruction("str x2, [sp, #16]");                                   // save key_hi
    emitter.instruction("str x3, [sp, #40]");                                   // save whether this read should emit PHP offset warnings
    emitter.instruction("bl __rt_mixed_deref");                                 // read the current array held by any reference wrapper
    emitter.instruction("str x0, [sp, #0]");                                    // save the concrete receiver for later dispatch

    emitter.instruction("cbz x0, __rt_mixed_array_get_null_container");         // null Mixed pointers behave as PHP null receivers
    emitter.instruction("ldr x9, [x0]");                                        // load tag from mixed[0]
    emitter.instruction("cmp x9, #1");                                          // tag = 1 (string)?
    emitter.instruction("b.eq __rt_mixed_array_get_string");                    // read one byte through PHP's string-offset rules
    emitter.instruction("cmp x9, #4");                                          // tag = 4 (indexed array)?
    emitter.instruction("b.eq __rt_mixed_array_get_indexed");                   // branch on the current JSON decoder condition
    emitter.instruction("cmp x9, #5");                                          // tag = 5 (associative array)?
    emitter.instruction("b.eq __rt_mixed_array_get_assoc");                     // branch on the current JSON decoder condition
    emitter.instruction("cmp x9, #6");                                          // tag = 6 (object)?
    emitter.instruction("b.eq __rt_mixed_array_get_object");                    // branch on the current JSON decoder condition
    emitter.instruction("cmp x9, #8");                                          // tag = 8 (canonical PHP null)?
    emitter.instruction("b.eq __rt_mixed_array_get_null_container");            // null receivers warn only for ordinary reads
    emitter.instruction("b __rt_mixed_array_get_null");                         // any other payload → null

    // String: accept integer keys and integer-form numeric strings, then return one owned byte.
    emitter.label("__rt_mixed_array_get_string");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the normalized key high word
    emitter.instruction("cmn x9, #1");                                          // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.eq __rt_mixed_array_get_string_index");              // integer keys need no further validation
    emitter.instruction("ldr x0, [sp, #8]");                                    // pass the string key pointer to the bounded numeric parser
    emitter.instruction("mov x1, x9");                                          // pass the string key byte length
    emitter.instruction("bl __rt_str_numeric_value");                           // x0=number tag, x1=value, x2=status
    emitter.instruction("cbnz x2, __rt_mixed_array_get_string_key_error");      // a prefix or non-numeric key is not a string offset
    emitter.instruction("cbnz x0, __rt_mixed_array_get_string_key_error");      // float-form numeric strings are not integer offsets
    emitter.instruction("str x1, [sp, #8]");                                    // retain the parsed integer offset in the key slot
    emitter.label("__rt_mixed_array_get_string_index");
    emitter.instruction("ldr x12, [sp, #8]");                                   // x12 = requested integer offset
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the concrete Mixed string cell
    emitter.instruction("ldr x1, [x10, #8]");                                   // x1 = string byte pointer
    emitter.instruction("ldr x2, [x10, #16]");                                  // x2 = string byte length
    emitter.instruction("cmp x12, #0");                                         // check whether the requested string offset is negative
    emitter.instruction("b.ge __rt_mixed_array_get_string_non_negative");       // keep non-negative offsets unchanged
    emitter.instruction("add x12, x2, x12");                                    // convert negative offsets to length plus offset
    emitter.instruction("cmp x12, #0");                                         // does the adjusted offset still precede the string?
    emitter.instruction("b.lt __rt_mixed_array_get_string_missing");            // out-of-range negative offsets return an empty string
    emitter.label("__rt_mixed_array_get_string_non_negative");
    emitter.instruction("cmp x12, x2");                                         // compare the requested offset against the string length
    emitter.instruction("b.ge __rt_mixed_array_get_string_missing");            // offsets at or beyond length are absent
    emitter.instruction("add x1, x1, x12");                                     // point the boxed result at the selected byte
    emitter.instruction("mov x2, #1");                                          // an in-bounds string offset contains one byte
    emitter.instruction("mov x0, #1");                                          // runtime value tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the selected byte
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return the owned Mixed string in x0
    emitter.label("__rt_mixed_array_get_string_missing");
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload whether ordinary read warnings are enabled
    emitter.instruction("tbz x9, #0, __rt_mixed_array_get_null");               // quiet reads report an absent offset as null
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the original offset for PHP's warning
    emitter.instruction("bl __rt_warn_string_offset");                          // emit the uninitialized string-offset warning
    emitter.instruction("mov x0, #1");                                          // runtime value tag 1 = string
    emitter.instruction("mov x1, #0");                                          // an ordinary missing read returns the empty string
    emitter.instruction("mov x2, #0");                                          // the empty string contains no bytes
    emitter.instruction("bl __rt_mixed_from_value");                            // box an owned empty-string result
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return the owned Mixed empty string in x0
    emitter.label("__rt_mixed_array_get_string_key_error");
    emitter.instruction("ldr x9, [sp, #40]");                                   // recover the read or write-fetch mode before diagnosing the key
    emitter.instruction("cbz x9, __rt_mixed_array_get_null");                   // existence and coalescing probes treat nonnumeric string keys as absent
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address before throwing
    emitter.instruction("add sp, sp, #48");                                     // release the local frame before the non-returning throw
    crate::codegen_support::runtime::arrays::value_error::emit_throw_static_message_aarch64(
        emitter,
        "_spl_type_error_class_id",
        "_string_offset_type_error_msg",
        STRING_OFFSET_TYPE_ERROR_MSG_LEN,
    );

    // Indexed array: integer key only. key_hi == -1 marks int keys.
    emitter.label("__rt_mixed_array_get_indexed");
    emitter.instruction("ldr x10, [x0, #8]");                                   // x10 = array pointer
    // treat a null or in-band null-container sentinel payload as an absent container (issue #585)
    emit_branch_if_null_container(
        emitter,
        "x10",
        "x9",
        "__rt_mixed_array_get_null_container",
    );
    emitter.instruction("ldr x11, [sp, #16]");                                  // load key_hi
    emitter.instruction("cmn x11, #1");                                         // compare with -1 (int-key sentinel)
    emitter.instruction("b.ne __rt_mixed_array_get_indexed_missing_string");    // missing string keys use PHP's string-key warning
    emitter.instruction("ldr x12, [sp, #8]");                                   // x12 = key_lo (int index)
    emitter.instruction("ldr x9, [x10]");                                       // x9 = array length (header offset 0)
    emitter.instruction("cmp x12, #0");                                         // negative index → null
    emitter.instruction("b.lt __rt_mixed_array_get_indexed_missing");           // warn and return null for a negative indexed-array key
    emitter.instruction("cmp x12, x9");                                         // index >= length → null
    emitter.instruction("b.ge __rt_mixed_array_get_indexed_missing");           // warn and return null for an out-of-bounds indexed-array key
    emitter.instruction("ldr x13, [x10, #-8]");                                 // load packed indexed-array kind metadata
    emitter.instruction("ubfx x13, x13, #8, #7");                               // extract the runtime element value_type tag
    emitter.instruction("add x10, x10, #24");                                   // skip the 24-byte array header to reach the contiguous payload
    emitter.instruction("cmp x13, #7");                                         // are indexed slots already boxed Mixed pointers?
    emitter.instruction("b.eq __rt_mixed_array_get_indexed_boxed");             // boxed slots must be retained before returning
    emitter.instruction("cmp x13, #1");                                         // do indexed slots contain string pointer/length pairs?
    emitter.instruction("b.eq __rt_mixed_array_get_indexed_string");            // string slots need a 16-byte load before boxing
    emitter.instruction("cmp x13, #8");                                         // do indexed slots represent null payloads?
    emitter.instruction("b.eq __rt_mixed_array_get_indexed_null");              // null slots have no payload to read
    emitter.instruction("ldr x1, [x10, x12, lsl #3]");                          // load scalar or pointer payload from the typed indexed slot
    emitter.instruction("mov x2, #0");                                          // typed indexed slots use one payload word except strings
    emitter.instruction("mov x0, x13");                                         // x0 = runtime value_type tag for the boxed result
    emitter.instruction("bl __rt_mixed_from_value");                            // box the typed indexed-array element into a Mixed cell
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0
    emitter.label("__rt_mixed_array_get_indexed_boxed");
    emitter.instruction("ldr x0, [x10, x12, lsl #3]");                          // load the boxed Mixed pointer from the indexed slot
    emitter.instruction("cbz x0, __rt_mixed_array_get_indexed_missing");        // zero-filled gaps are undefined keys, not present null values
    emitter.instruction("bl __rt_incref");                                      // retain the stored Mixed cell so the caller owns the returned result
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0
    emitter.label("__rt_mixed_array_get_indexed_string");
    emitter.instruction("lsl x12, x12, #4");                                    // convert the element index to a 16-byte string slot offset
    emitter.instruction("add x10, x10, x12");                                   // x10 = address of the selected string slot
    emitter.instruction("ldr x1, [x10]");                                       // load string pointer from the selected slot
    emitter.instruction("ldr x2, [x10, #8]");                                   // load string length from the selected slot
    emitter.instruction("mov x0, #1");                                          // x0 = string runtime value_type tag
    emitter.instruction("bl __rt_mixed_from_value");                            // box the string indexed-array element into a Mixed cell
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0
    emitter.label("__rt_mixed_array_get_indexed_null");
    emitter.instruction("mov x0, #8");                                          // x0 = null runtime value_type tag
    emitter.instruction("mov x1, #0");                                          // value_lo = 0 for null
    emitter.instruction("mov x2, #0");                                          // value_hi = 0 for null
    emitter.instruction("bl __rt_mixed_from_value");                            // box the null indexed-array element into a Mixed cell
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0
    emitter.label("__rt_mixed_array_get_indexed_missing");
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload whether ordinary read warnings are enabled
    emitter.instruction("tbz x9, #0, __rt_mixed_array_get_null");               // `isset()`/`??` suppress undefined-key warnings
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the missing integer key for the PHP warning
    emitter.instruction("bl __rt_warn_undefined_array_key_int");                // emit or suppress the undefined-array-key warning
    emitter.instruction("b __rt_mixed_array_get_null");                         // return boxed Mixed(null) after the warning
    emitter.label("__rt_mixed_array_get_indexed_missing_string");
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload whether ordinary read warnings are enabled
    emitter.instruction("tbz x9, #0, __rt_mixed_array_get_null");               // `isset()`/`??` suppress undefined-key warnings
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the missing string key pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the missing string key length
    emitter.instruction("bl __rt_warn_undefined_array_key_str");                // emit the PHP warning for a missing string key
    emitter.instruction("b __rt_mixed_array_get_null");                         // return boxed Mixed(null) after the warning

    // Associative array: hash_get with normalized key.
    emitter.label("__rt_mixed_array_get_assoc");
    emitter.instruction("ldr x10, [x0, #8]");                                   // x10 = hash pointer
    // treat a null or in-band null-container sentinel payload as an absent container (issue #585)
    emit_branch_if_null_container(
        emitter,
        "x10",
        "x9",
        "__rt_mixed_array_get_null_container",
    );
    emitter.instruction("mov x0, x10");                                         // x0 = hash pointer for hash_get
    emitter.instruction("ldr x1, [sp, #8]");                                    // x1 = key_lo
    emitter.instruction("ldr x2, [sp, #16]");                                   // x2 = key_hi
    emitter.instruction("bl __rt_hash_get");                                    // x0=found, x1=value_lo, x2=value_hi, x3=value_tag
    emitter.instruction("cbz x0, __rt_mixed_array_get_assoc_missing");          // diagnose an absent hash key for ordinary reads
    // For value_tag == 7 the entry already holds a boxed Mixed pointer
    // (json_decode and stdClass populate hashes this way). Anything else
    // (typed string/int/array entries from non-Mixed assoc arrays passing
    // through a Mixed receiver) needs to be re-boxed via mixed_from_value
    // so callers always see a uniform Mixed cell.
    emitter.instruction("cmp x3, #7");                                          // is the hash entry already a boxed Mixed?
    emitter.instruction("b.ne __rt_mixed_array_get_assoc_box");                 // no → box (lo, hi, tag) into a fresh Mixed cell
    emitter.instruction("mov x0, x1");                                          // yes → move the stored Mixed cell into the return register
    emitter.instruction("bl __rt_incref");                                      // retain the stored Mixed cell so the caller owns the returned result
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0

    emitter.label("__rt_mixed_array_get_assoc_missing");
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload whether ordinary read warnings are enabled
    emitter.instruction("tbz x9, #0, __rt_mixed_array_get_null");               // `isset()`/`??` suppress undefined-key warnings
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the normalized key high word
    emitter.instruction("cmn x9, #1");                                          // does the missing key use the integer-key sentinel?
    emitter.instruction("b.eq __rt_mixed_array_get_assoc_missing_int");         // integer keys use the decimal warning formatter
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the missing string key pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the missing string key length
    emitter.instruction("bl __rt_warn_undefined_array_key_str");                // emit the PHP warning for a missing string key
    emitter.instruction("b __rt_mixed_array_get_null");                         // return boxed Mixed(null) after the warning
    emitter.label("__rt_mixed_array_get_assoc_missing_int");
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the missing integer key
    emitter.instruction("bl __rt_warn_undefined_array_key_int");                // emit the PHP warning for a missing integer key
    emitter.instruction("b __rt_mixed_array_get_null");                         // return boxed Mixed(null) after the warning
    emitter.label("__rt_mixed_array_get_assoc_box");
    // mixed_from_value(tag, lo, hi). Move (x1, x2, x3) into (x1, x2, x0).
    emitter.instruction("mov x0, x3");                                          // x0 = value_tag (mixed_from_value first arg)
    // x1 already holds value_lo; x2 already holds value_hi.
    emitter.instruction("bl __rt_mixed_from_value");                            // box the typed entry into a Mixed cell
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0

    // Object: SPL ArrayAccess containers or stdClass with string key.
    emitter.label("__rt_mixed_array_get_object");
    emitter.instruction("ldr x10, [x0, #8]");                                   // x10 = obj pointer
    // treat a null or in-band null-container sentinel payload as an absent container (issue #585)
    emit_branch_if_null_container(
        emitter,
        "x10",
        "x9",
        "__rt_mixed_array_get_null_container",
    );
    emitter.instruction("ldr x11, [x10]");                                      // x11 = class_id
    abi::emit_symbol_address(emitter, "x12", "_spl_fixed_array_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // x12 = compile-time SplFixedArray class_id
    emitter.instruction("cmp x11, x12");                                        // is the receiver a SplFixedArray instance?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_fixed");                 // dispatch mixed object indexing to SplFixedArray::offsetGet
    abi::emit_symbol_address(emitter, "x12", "_spl_dll_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // x12 = compile-time SplDoublyLinkedList class_id
    emitter.instruction("cmp x11, x12");                                        // is the receiver a SplDoublyLinkedList instance?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_dll");                   // dispatch mixed object indexing to the list ArrayAccess helper
    abi::emit_symbol_address(emitter, "x12", "_spl_stack_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // x12 = compile-time SplStack class_id
    emitter.instruction("cmp x11, x12");                                        // is the receiver a SplStack instance?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_dll");                   // SplStack shares the list ArrayAccess helper
    abi::emit_symbol_address(emitter, "x12", "_spl_queue_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // x12 = compile-time SplQueue class id
    emitter.instruction("cmp x11, x12");                                        // is the receiver a SplQueue instance?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_dll");                   // SplQueue shares the list ArrayAccess helper
    emitter.instruction("b __rt_mixed_array_get_php_offset_get");               // every other class goes through PHP ArrayAccess or raises
    emitter.label("__rt_mixed_array_get_spl_fixed");
    emitter.instruction("str x10, [sp, #0]");                                   // save unboxed SplFixedArray receiver while boxing the key
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the quiet-probe flag (isset/empty/??)
    emitter.instruction("cbnz x9, __rt_mixed_array_get_spl_fixed_read");       // ordinary reads go straight to offsetGet
    // Quiet probes call offsetExists first: out-of-range indexes are absent (null),
    // while a non-integer offset still throws, as PHP's offsetExists does.
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_fixed_probe_int_key");   // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_get_spl_fixed_probe_box_key");      // share the offsetExists call after key boxing
    emitter.label("__rt_mixed_array_get_spl_fixed_probe_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_fixed_probe_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed probe offset
    emitter.instruction("mov x1, x0");                                          // pass boxed offset as argument 1
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass unboxed SplFixedArray receiver as argument 0
    emitter.instruction("bl __rt_spl_fixed_offset_exists");                     // offsetExists consumes the boxed key
    emitter.instruction("cbz x0, __rt_mixed_array_get_null");                   // an absent offset reads as null without throwing
    emitter.label("__rt_mixed_array_get_spl_fixed_read");
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_fixed_int_key");         // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_get_spl_fixed_box_key");            // share the offsetGet call after key boxing
    emitter.label("__rt_mixed_array_get_spl_fixed_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_fixed_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed ArrayAccess offset
    emitter.instruction("mov x1, x0");                                          // pass boxed offset as argument 1
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass unboxed SplFixedArray receiver as argument 0
    emitter.instruction("bl __rt_spl_fixed_offset_get");                        // read through SplFixedArray::offsetGet
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0
    emitter.label("__rt_mixed_array_get_spl_dll");
    emitter.instruction("str x10, [sp, #0]");                                   // save unboxed SPL list receiver while boxing the key
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the quiet-probe flag (isset/empty/??)
    emitter.instruction("cbnz x9, __rt_mixed_array_get_spl_dll_read");          // ordinary reads go straight to offsetGet
    // Quiet probes call offsetExists first: out-of-range indexes are absent (null),
    // while a non-integer offset still throws, as PHP's offsetExists does.
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_dll_probe_int_key");       // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_get_spl_dll_probe_box_key");          // share the offsetExists call after key boxing
    emitter.label("__rt_mixed_array_get_spl_dll_probe_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_dll_probe_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed probe offset
    emitter.instruction("mov x1, x0");                                          // pass boxed offset as argument 1
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass unboxed SPL list receiver as argument 0
    emitter.instruction("bl __rt_spl_dll_offset_exists");                        // offsetExists consumes the boxed key
    emitter.instruction("cbz x0, __rt_mixed_array_get_null");                   // an absent offset reads as null without throwing
    emitter.label("__rt_mixed_array_get_spl_dll_read");
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.eq __rt_mixed_array_get_spl_dll_int_key");           // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_get_spl_dll_box_key");              // share the offsetGet call after key boxing
    emitter.label("__rt_mixed_array_get_spl_dll_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_dll_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed ArrayAccess offset
    emitter.instruction("mov x1, x0");                                          // pass boxed offset as argument 1
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass unboxed SPL list receiver as argument 0
    emitter.instruction("bl __rt_spl_dll_offset_get");                          // read through the shared SPL list offsetGet helper
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0

    // Classes above are the runtime's OWN containers, recognised by class id. Everything else is a
    // PHP class, and its `ArrayAccess::offsetGet` is reachable only through the dense method table
    // — without this a synthetic `ArrayObject` read as `$m["a"]` answered null while
    // `$m->offsetGet("a")` on the SAME object answered correctly.
    //
    // The table is consulted TWICE on purpose: once here to decide whether to commit, and again
    // after the key is boxed. Boxing allocates, so bailing out afterwards would strand a cell, and
    // no register survives the call to hold the resolved pointer across it.
    emitter.label("__rt_mixed_array_get_php_offset_get");
    emitter.instruction("tbnz x11, #63, __rt_mixed_array_get_not_indexable");   // synthetic negative ids cannot index metadata
    abi::emit_load_symbol_to_reg(emitter, "x12", "_class_iface_method_count", 0);
    emitter.instruction("cmp x11, x12");                                        // is the id within the dense table?
    emitter.instruction("b.hs __rt_mixed_array_get_not_indexable");             // out-of-range ids have no entry
    emit_offset_get_table(emitter, 0);
    emitter.instruction("cbz x12, __rt_mixed_array_get_not_indexable");         // 0 means the class is not ArrayAccess at all
    emitter.instruction("str x10, [sp, #0]");                                   // save unboxed receiver while boxing the key
    emitter.instruction("ldr x11, [sp, #16]");                                  // reload normalized key high word
    emitter.instruction("cmn x11, #1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("b.eq __rt_mixed_array_get_php_int_key");               // integer keys box as Mixed int
    emitter.instruction("mov x0, #1");                                          // tag = string for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key string pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key string length
    emitter.instruction("b __rt_mixed_array_get_php_box_key");                  // share the offsetGet call after key boxing
    emitter.label("__rt_mixed_array_get_php_int_key");
    emitter.instruction("mov x0, #0");                                          // tag = int for mixed_from_value
    emitter.instruction("ldr x1, [sp, #8]");                                    // key integer payload
    emitter.instruction("mov x2, #0");                                          // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_php_box_key");
    emitter.instruction("bl __rt_mixed_from_value");                            // allocate the boxed ArrayAccess offset
    emitter.instruction("str x0, [sp, #8]");                                    // stash the box; key_lo has served its purpose
    // -- retain the boxed key across normal and exceptional getter exits --
    emitter.instruction("add x11, sp, #8");                                     // address the owning key slot before reserving its cleanup record
    abi::emit_push_call_operand_owner(emitter, "x11", false);
    emitter.instruction("ldr x1, [sp, #56]");                                   // pass boxed offset above the 48-byte cleanup record
    emitter.instruction("ldr x0, [sp, #48]");                                   // pass the receiver above the same cleanup record
    emitter.instruction("ldr x11, [x0]");                                       // reload class id, clobbered across the boxing call
    emit_offset_get_table(emitter, 48);
    emitter.instruction("blr x12");                                             // read through PHP's ArrayAccess::offsetGet
    emitter.instruction("str x0, [sp, #48]");                                   // stash the owned result in the original receiver slot
    abi::emit_pop_call_operand_owner(emitter);
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the boxed offset
    emitter.instruction("bl __rt_decref_mixed");                                // a PHP method BORROWS its argument, so this frame frees the box
    emitter.instruction("ldr x0, [sp, #0]");                                    // recover the owned result
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0

    // PHP does not answer for an object it cannot index — not even quietly. `$o["k"]` on anything
    // that is not ArrayAccess raises, in every context including `isset`, `??` and `empty`, so
    // this leaves through the Error rather than through the shared null tail.
    emitter.label("__rt_mixed_array_get_not_indexable");
    emitter.instruction("mov x0, x10");                                         // pass the unboxed receiver to name its class
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame before the tail-call
    emitter.instruction("b __rt_throw_object_not_array");                       // never returns

    emitter.label("__rt_mixed_array_get_null_container");
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload whether ordinary read warnings are enabled
    emitter.instruction("tbz x9, #0, __rt_mixed_array_get_null");               // quiet read contexts suppress the null-offset warning
    emitter.instruction("bl __rt_warn_array_offset_on_null");                   // emit PHP's warning for indexing a null receiver
    emitter.label("__rt_mixed_array_get_null");
    emitter.instruction("mov x0, #8");                                          // tag = 8 (null)
    emitter.instruction("mov x1, #0");                                          // value_lo = 0
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    emitter.instruction("bl __rt_mixed_from_value");                            // box null into a fresh Mixed cell
    emitter.instruction("ldp x29, x30, [sp, #24]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the local frame
    emitter.instruction("ret");                                                 // return Mixed* in x0
}

/// Emits `__rt_mixed_array_get` for x86_64 (SysV ABI).
///
/// Inputs arrive in `rdi` = mixed_ptr, `rsi` = key_lo, `rdx` = key_hi,
/// `rcx` = nonzero when missing/null-offset warnings are enabled.
/// Returns an owned pointer to a boxed `Mixed` cell in `rax`.
///
/// Same dispatch and return semantics as `emit_mixed_array_get_aarch64`:
/// - Tag 1 → string offset, tag 4 → indexed array, tag 5 → associative array, tag 6 → object (stdClass, an SPL
///   container, or any PHP `ArrayAccess`)
/// - Integer keys on indexed arrays required (`key_hi == -1`); string keys return null
/// - Objects: only `stdClass` with string key supported; int keys return null
/// - Missing keys and unsupported payloads return boxed `Mixed(null)`
/// - Slots already holding a boxed `Mixed` (tag 7) are retained before return;
///   all other values are boxed through `__rt_mixed_from_value`
fn emit_mixed_array_get_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_array_get ---");
    emitter.label_global("__rt_mixed_array_get");

    // Inputs (SysV): rdi = mixed_ptr, rsi = key_lo, rdx = key_hi, rcx = warn_on_missing.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 32");                                         // reserve slots for the 3 saved inputs (16-byte aligned)
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save mixed_ptr
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save key_lo
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save key_hi
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save whether this read should emit PHP offset warnings
    emitter.instruction("mov rax, rdi");                                        // pass the possibly referenced receiver
    emitter.instruction("call __rt_mixed_deref");                               // read the current array held by any reference wrapper
    emitter.instruction("mov rdi, rax");                                        // restore the concrete receiver argument
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the concrete receiver for later dispatch

    emitter.instruction("test rdi, rdi");                                       // null Mixed → null
    emitter.instruction("je __rt_mixed_array_get_null_container");              // null Mixed pointers behave as PHP null receivers
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load tag from mixed[0]
    emitter.instruction("cmp r10, 1");                                          // tag = 1 (string)?
    emitter.instruction("je __rt_mixed_array_get_string");                      // read one byte through PHP's string-offset rules
    emitter.instruction("cmp r10, 4");                                          // tag = 4 (indexed array)?
    emitter.instruction("je __rt_mixed_array_get_indexed");                     // branch on the current JSON decoder condition
    emitter.instruction("cmp r10, 5");                                          // tag = 5 (associative array)?
    emitter.instruction("je __rt_mixed_array_get_assoc");                       // branch on the current JSON decoder condition
    emitter.instruction("cmp r10, 6");                                          // tag = 6 (object)?
    emitter.instruction("je __rt_mixed_array_get_object");                      // branch on the current JSON decoder condition
    emitter.instruction("cmp r10, 8");                                          // tag = 8 (canonical PHP null)?
    emitter.instruction("je __rt_mixed_array_get_null_container");              // null receivers warn only for ordinary reads
    emitter.instruction("jmp __rt_mixed_array_get_null");                       // any other payload → null

    // String: accept integer keys and integer-form numeric strings, then return one owned byte.
    emitter.label("__rt_mixed_array_get_string");
    emitter.instruction("cmp QWORD PTR [rbp - 24], -1");                        // does key_hi carry the integer-key sentinel?
    emitter.instruction("je __rt_mixed_array_get_string_index");                // integer keys need no further validation
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // pass the string key pointer to the bounded numeric parser
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // pass the string key byte length
    emitter.instruction("call __rt_str_numeric_value");                         // rax=number tag, rdi=value, rdx=status
    emitter.instruction("test rdx, rdx");                                       // is the complete key numeric?
    emitter.instruction("jnz __rt_mixed_array_get_string_key_error");           // a prefix or non-numeric key is not a string offset
    emitter.instruction("test rax, rax");                                       // did the key parse as an integer rather than a float?
    emitter.instruction("jnz __rt_mixed_array_get_string_key_error");           // float-form numeric strings are not integer offsets
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // retain the parsed integer offset in the key slot
    emitter.label("__rt_mixed_array_get_string_index");
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // r8 = requested integer offset
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the concrete Mixed string cell
    emitter.instruction("mov rdi, QWORD PTR [r10 + 8]");                        // rdi = string byte pointer
    emitter.instruction("mov rsi, QWORD PTR [r10 + 16]");                       // rsi = string byte length
    emitter.instruction("cmp r8, 0");                                           // check whether the requested string offset is negative
    emitter.instruction("jge __rt_mixed_array_get_string_non_negative");        // keep non-negative offsets unchanged
    emitter.instruction("add r8, rsi");                                         // convert negative offsets to length plus offset
    emitter.instruction("cmp r8, 0");                                           // does the adjusted offset still precede the string?
    emitter.instruction("jl __rt_mixed_array_get_string_missing");              // out-of-range negative offsets return an empty string
    emitter.label("__rt_mixed_array_get_string_non_negative");
    emitter.instruction("cmp r8, rsi");                                         // compare the requested offset against the string length
    emitter.instruction("jge __rt_mixed_array_get_string_missing");             // offsets at or beyond length are absent
    emitter.instruction("add rdi, r8");                                         // point the boxed result at the selected byte
    emitter.instruction("mov rsi, 1");                                          // an in-bounds string offset contains one byte
    emitter.instruction("mov rax, 1");                                          // runtime value tag 1 = string
    emitter.instruction("call __rt_mixed_from_value");                          // persist and box the selected byte
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the owned Mixed string in rax
    emitter.label("__rt_mixed_array_get_string_missing");
    emitter.instruction("test QWORD PTR [rbp - 32], 1");                        // are ordinary read warnings enabled?
    emitter.instruction("je __rt_mixed_array_get_null");                        // quiet reads report an absent offset as null
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the original offset for PHP's warning
    emitter.instruction("call __rt_warn_string_offset");                        // emit the uninitialized string-offset warning
    emitter.instruction("mov rax, 1");                                          // runtime value tag 1 = string
    emitter.instruction("xor edi, edi");                                        // an ordinary missing read returns the empty string
    emitter.instruction("xor esi, esi");                                        // the empty string contains no bytes
    emitter.instruction("call __rt_mixed_from_value");                          // box an owned empty-string result
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the owned Mixed empty string in rax
    emitter.label("__rt_mixed_array_get_string_key_error");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // distinguish a quiet probe from ordinary reads and write fetches
    emitter.instruction("je __rt_mixed_array_get_null");                        // quiet string-key probes return an absent value
    emitter.instruction("mov rsp, rbp");                                        // release the local frame before throwing
    emitter.instruction("pop rbp");                                             // restore caller frame pointer before throwing
    crate::codegen_support::runtime::arrays::value_error::emit_throw_static_message_x86_64(
        emitter,
        "_spl_type_error_class_id",
        "_string_offset_type_error_msg",
        STRING_OFFSET_TYPE_ERROR_MSG_LEN,
    );

    emitter.label("__rt_mixed_array_get_indexed");
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // r10 = array pointer
    emit_branch_if_null_container(
        emitter,
        "r10",
        "r11",
        "__rt_mixed_array_get_null_container",
    );
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // load key_hi
    emitter.instruction("cmp r11, -1");                                         // int-key sentinel?
    emitter.instruction("jne __rt_mixed_array_get_indexed_missing_string");     // missing string keys use PHP's string-key warning
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // r8 = key_lo (int index)
    emitter.instruction("mov r9, QWORD PTR [r10]");                             // r9 = array length
    emitter.instruction("cmp r8, 0");                                           // negative index → null
    emitter.instruction("jl __rt_mixed_array_get_indexed_missing");             // warn and return null for a negative indexed-array key
    emitter.instruction("cmp r8, r9");                                          // index >= length → null
    emitter.instruction("jge __rt_mixed_array_get_indexed_missing");            // warn and return null for an out-of-bounds indexed-array key
    emitter.instruction("mov r9, QWORD PTR [r10 - 8]");                         // load packed indexed-array kind metadata
    emitter.instruction("shr r9, 8");                                           // shift the runtime element value_type tag into the low bits
    emitter.instruction("and r9, 0x7f");                                        // remove the persistent COW flag from the extracted tag
    emitter.instruction("lea r10, [r10 + 24]");                                 // skip the 24-byte array header to reach the contiguous payload
    emitter.instruction("cmp r9, 7");                                           // are indexed slots already boxed Mixed pointers?
    emitter.instruction("je __rt_mixed_array_get_indexed_boxed");               // boxed slots must be retained before returning
    emitter.instruction("cmp r9, 1");                                           // do indexed slots contain string pointer/length pairs?
    emitter.instruction("je __rt_mixed_array_get_indexed_string");              // string slots need a 16-byte load before boxing
    emitter.instruction("cmp r9, 8");                                           // do indexed slots represent null payloads?
    emitter.instruction("je __rt_mixed_array_get_indexed_null");                // null slots have no payload to read
    emitter.instruction("mov rax, r9");                                         // rax = runtime value_type tag for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [r10 + r8 * 8]");                   // rdi = scalar or pointer payload from the typed indexed slot
    emitter.instruction("xor esi, esi");                                        // typed indexed slots use one payload word except strings
    emitter.instruction("call __rt_mixed_from_value");                          // box the typed indexed-array element into a Mixed cell
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax
    emitter.label("__rt_mixed_array_get_indexed_boxed");
    emitter.instruction("mov rax, QWORD PTR [r10 + r8 * 8]");                   // load the boxed Mixed pointer from the indexed slot
    emitter.instruction("test rax, rax");                                       // empty slot → null
    emitter.instruction("je __rt_mixed_array_get_indexed_missing");             // zero-filled gaps are undefined keys, not present null values
    abi::emit_push_reg(emitter, "rax");
    emitter.instruction("call __rt_incref");                                    // retain the stored Mixed cell so the caller owns the returned result
    abi::emit_pop_reg(emitter, "rax");
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax
    emitter.label("__rt_mixed_array_get_indexed_string");
    emitter.instruction("shl r8, 4");                                           // convert the element index to a 16-byte string slot offset
    emitter.instruction("add r10, r8");                                         // r10 = address of the selected string slot
    emitter.instruction("mov rax, 1");                                          // rax = string runtime value_type tag
    emitter.instruction("mov rdi, QWORD PTR [r10]");                            // rdi = selected string pointer
    emitter.instruction("mov rsi, QWORD PTR [r10 + 8]");                        // rsi = selected string length
    emitter.instruction("call __rt_mixed_from_value");                          // box the string indexed-array element into a Mixed cell
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax
    emitter.label("__rt_mixed_array_get_indexed_null");
    emitter.instruction("mov rax, 8");                                          // rax = null runtime value_type tag
    emitter.instruction("mov rdi, 0");                                          // value_lo = 0 for null
    emitter.instruction("mov rsi, 0");                                          // value_hi = 0 for null
    emitter.instruction("call __rt_mixed_from_value");                          // box the null indexed-array element into a Mixed cell
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax
    emitter.label("__rt_mixed_array_get_indexed_missing");
    emitter.instruction("test QWORD PTR [rbp - 32], 1");                        // are ordinary read warnings enabled?
    emitter.instruction("je __rt_mixed_array_get_null");                        // `isset()`/`??` suppress undefined-key warnings
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the missing integer key for the PHP warning
    emitter.instruction("call __rt_warn_undefined_array_key_int");              // emit or suppress the undefined-array-key warning
    emitter.instruction("jmp __rt_mixed_array_get_null");                       // return boxed Mixed(null) after the warning
    emitter.label("__rt_mixed_array_get_indexed_missing_string");
    emitter.instruction("test QWORD PTR [rbp - 32], 1");                        // are ordinary read warnings enabled?
    emitter.instruction("je __rt_mixed_array_get_null");                        // `isset()`/`??` suppress undefined-key warnings
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // reload the missing string key pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // reload the missing string key length
    emitter.instruction("call __rt_warn_undefined_array_key_str");              // emit the PHP warning for a missing string key
    emitter.instruction("jmp __rt_mixed_array_get_null");                       // return boxed Mixed(null) after the warning

    emitter.label("__rt_mixed_array_get_assoc");
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // r10 = hash pointer
    emit_branch_if_null_container(
        emitter,
        "r10",
        "r11",
        "__rt_mixed_array_get_null_container",
    );
    emitter.instruction("mov rdi, r10");                                        // rdi = hash pointer for hash_get
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // rsi = key_lo
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // rdx = key_hi
    emitter.instruction("call __rt_hash_get");                                  // rax=found, rdi=value_lo, rsi=value_hi, rcx=value_tag
    emitter.instruction("test rax, rax");                                       // miss → null
    emitter.instruction("je __rt_mixed_array_get_assoc_missing");               // diagnose an absent hash key for ordinary reads
    // For value_tag == 7 the entry is already a boxed Mixed pointer; for
    // any other tag (typed string/int/array entries from non-Mixed assoc
    // arrays passing through a Mixed receiver) re-box (lo, hi, tag) so
    // callers always see a uniform Mixed cell.
    emitter.instruction("cmp rcx, 7");                                          // is the hash entry already a boxed Mixed?
    emitter.instruction("jne __rt_mixed_array_get_assoc_box");                  // no → box (lo, hi, tag) into a fresh Mixed cell
    emitter.instruction("mov rax, rdi");                                        // yes → move the stored Mixed cell into the return register
    abi::emit_push_reg(emitter, "rax");
    emitter.instruction("call __rt_incref");                                    // retain the stored Mixed cell so the caller owns the returned result
    abi::emit_pop_reg(emitter, "rax");
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax

    emitter.label("__rt_mixed_array_get_assoc_missing");
    emitter.instruction("test QWORD PTR [rbp - 32], 1");                        // are ordinary read warnings enabled?
    emitter.instruction("je __rt_mixed_array_get_null");                        // `isset()`/`??` suppress undefined-key warnings
    emitter.instruction("cmp QWORD PTR [rbp - 24], -1");                        // does the missing key use the integer-key sentinel?
    emitter.instruction("je __rt_mixed_array_get_assoc_missing_int");           // integer keys use the decimal warning formatter
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // reload the missing string key pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // reload the missing string key length
    emitter.instruction("call __rt_warn_undefined_array_key_str");              // emit the PHP warning for a missing string key
    emitter.instruction("jmp __rt_mixed_array_get_null");                       // return boxed Mixed(null) after the warning
    emitter.label("__rt_mixed_array_get_assoc_missing_int");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the missing integer key
    emitter.instruction("call __rt_warn_undefined_array_key_int");              // emit the PHP warning for a missing integer key
    emitter.instruction("jmp __rt_mixed_array_get_null");                       // return boxed Mixed(null) after the warning
    emitter.label("__rt_mixed_array_get_assoc_box");
    // mixed_from_value(tag, lo, hi). Helper expects rax=tag, rdi=lo, rsi=hi.
    emitter.instruction("mov rax, rcx");                                        // rax = value_tag
    // rdi and rsi already hold value_lo and value_hi.
    emitter.instruction("call __rt_mixed_from_value");                          // box the typed entry into a Mixed cell
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax

    emitter.label("__rt_mixed_array_get_object");
    emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                        // r10 = obj pointer
    emit_branch_if_null_container(
        emitter,
        "r10",
        "r11",
        "__rt_mixed_array_get_null_container",
    );
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // r11 = class_id
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_fixed_array_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is the receiver a SplFixedArray instance?
    emitter.instruction("je __rt_mixed_array_get_spl_fixed");                   // dispatch mixed object indexing to SplFixedArray::offsetGet
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_dll_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is the receiver a SplDoublyLinkedList instance?
    emitter.instruction("je __rt_mixed_array_get_spl_dll");                     // dispatch mixed object indexing to the list ArrayAccess helper
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_stack_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is the receiver a SplStack instance?
    emitter.instruction("je __rt_mixed_array_get_spl_dll");                     // SplStack shares the list ArrayAccess helper
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_queue_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is the receiver a SplQueue instance?
    emitter.instruction("je __rt_mixed_array_get_spl_dll");                     // SplQueue shares the list ArrayAccess helper
    emitter.instruction("jmp __rt_mixed_array_get_php_offset_get");             // every other class goes through PHP ArrayAccess or raises
    emitter.label("__rt_mixed_array_get_spl_fixed");
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // save unboxed SplFixedArray receiver while boxing the key
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // reload the quiet-probe flag (isset/empty/??)
    emitter.instruction("jne __rt_mixed_array_get_spl_fixed_read");            // ordinary reads go straight to offsetGet
    // Quiet probes call offsetExists first: out-of-range indexes are absent (null),
    // while a non-integer offset still throws, as PHP's offsetExists does.
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("je __rt_mixed_array_get_spl_fixed_probe_int_key");     // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_get_spl_fixed_probe_box_key");    // share the offsetExists call after key boxing
    emitter.label("__rt_mixed_array_get_spl_fixed_probe_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_fixed_probe_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed probe offset
    emitter.instruction("mov rsi, rax");                                        // pass boxed offset as argument 1
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass unboxed SplFixedArray receiver as argument 0
    emitter.instruction("call __rt_spl_fixed_offset_exists");                     // offsetExists consumes the boxed key
    emitter.instruction("test rax, rax");                                         // did offsetExists report the offset present?
    emitter.instruction("jz __rt_mixed_array_get_null");                         // an absent offset reads as null without throwing
    emitter.label("__rt_mixed_array_get_spl_fixed_read");
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("je __rt_mixed_array_get_spl_fixed_int_key");           // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_get_spl_fixed_box_key");          // share the offsetGet call after key boxing
    emitter.label("__rt_mixed_array_get_spl_fixed_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_fixed_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed ArrayAccess offset
    emitter.instruction("mov rsi, rax");                                        // pass boxed offset as argument 1
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass unboxed SplFixedArray receiver as argument 0
    emitter.instruction("call __rt_spl_fixed_offset_get");                      // read through SplFixedArray::offsetGet
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax
    emitter.label("__rt_mixed_array_get_spl_dll");
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // save unboxed SPL list receiver while boxing the key
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // reload the quiet-probe flag (isset/empty/??)
    emitter.instruction("jne __rt_mixed_array_get_spl_dll_read");              // ordinary reads go straight to offsetGet
    // Quiet probes call offsetExists first: out-of-range indexes are absent (null),
    // while a non-integer offset still throws, as PHP's offsetExists does.
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("je __rt_mixed_array_get_spl_dll_probe_int_key");         // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_get_spl_dll_probe_box_key");        // share the offsetExists call after key boxing
    emitter.label("__rt_mixed_array_get_spl_dll_probe_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_dll_probe_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed probe offset
    emitter.instruction("mov rsi, rax");                                        // pass boxed offset as argument 1
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass unboxed SPL list receiver as argument 0
    emitter.instruction("call __rt_spl_dll_offset_exists");                      // offsetExists consumes the boxed key
    emitter.instruction("test rax, rax");                                       // did offsetExists report the offset present?
    emitter.instruction("jz __rt_mixed_array_get_null");                         // an absent offset reads as null without throwing
    emitter.label("__rt_mixed_array_get_spl_dll_read");
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("je __rt_mixed_array_get_spl_dll_int_key");             // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_get_spl_dll_box_key");            // share the offsetGet call after key boxing
    emitter.label("__rt_mixed_array_get_spl_dll_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_spl_dll_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed ArrayAccess offset
    emitter.instruction("mov rsi, rax");                                        // pass boxed offset as argument 1
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass unboxed SPL list receiver as argument 0
    emitter.instruction("call __rt_spl_dll_offset_get");                        // read through the shared SPL list offsetGet helper
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax

    // See the ARM64 path: the ids above are the runtime's own containers, everything else is a PHP
    // class whose `ArrayAccess::offsetGet` is only reachable through the dense method table, and
    // the table is read twice so that no allocation happens before the decision to commit.
    emitter.label("__rt_mixed_array_get_php_offset_get");
    emitter.instruction("test r11, r11");                                       // reject negative synthetic class ids
    emitter.instruction("js __rt_mixed_array_get_not_indexable");               // synthetic ids cannot index metadata
    emitter.instruction("cmp r11, QWORD PTR [rip + _class_iface_method_count]"); // is the id within the dense table?
    emitter.instruction("jae __rt_mixed_array_get_not_indexable");              // out-of-range ids have no entry
    emit_offset_get_table(emitter, 0);
    emitter.instruction("test r12, r12");                                       // 0 means the class is not ArrayAccess
    emitter.instruction("jz __rt_mixed_array_get_not_indexable");               // 0 means the class is not ArrayAccess at all
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // save unboxed receiver while boxing the key
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload normalized key high word
    emitter.instruction("cmp r11, -1");                                         // does key_hi carry the integer-key sentinel?
    emitter.instruction("je __rt_mixed_array_get_php_int_key");                 // integer keys box as Mixed int
    emitter.instruction("mov rax, 1");                                          // tag = string for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key string pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // key string length
    emitter.instruction("jmp __rt_mixed_array_get_php_box_key");                // share the offsetGet call after key boxing
    emitter.label("__rt_mixed_array_get_php_int_key");
    emitter.instruction("mov rax, 0");                                          // tag = int for mixed_from_value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // key integer payload
    emitter.instruction("xor esi, esi");                                        // integer keys have no high payload
    emitter.label("__rt_mixed_array_get_php_box_key");
    emitter.instruction("call __rt_mixed_from_value");                          // allocate the boxed ArrayAccess offset
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // stash the box; key_lo has served its purpose
    // -- retain the boxed key across normal and exceptional getter exits --
    emitter.instruction("lea r11, [rbp - 16]");                                 // address the owning key slot before reserving its cleanup record
    abi::emit_push_call_operand_owner(emitter, "r11", false);
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the boxed offset after publishing its cleanup record
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass unboxed receiver as argument 0
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // reload class id, clobbered across the boxing call
    emit_offset_get_table(emitter, 48);
    emitter.instruction("call r12");                                            // read through PHP's ArrayAccess::offsetGet
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // stash the owned result; the receiver is done
    abi::emit_pop_call_operand_owner(emitter);
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the boxed offset
    emitter.instruction("call __rt_decref_mixed");                              // a PHP method BORROWS its argument, so this frame frees the box
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // recover the owned result
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax

    // See the ARM64 path: an object PHP cannot index raises, in every context, so this leaves
    // through the Error rather than through the shared null tail.
    emitter.label("__rt_mixed_array_get_not_indexable");
    emitter.instruction("mov rdi, r10");                                        // pass the unboxed receiver to name its class
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer before the tail-call
    emitter.instruction("jmp __rt_throw_object_not_array");                     // never returns

    emitter.label("__rt_mixed_array_get_null_container");
    emitter.instruction("test QWORD PTR [rbp - 32], 1");                        // are ordinary read warnings enabled?
    emitter.instruction("je __rt_mixed_array_get_null");                        // quiet read contexts suppress the null-offset warning
    emitter.instruction("call __rt_warn_array_offset_on_null");                 // emit PHP's warning for indexing a null receiver
    emitter.label("__rt_mixed_array_get_null");
    emitter.instruction("mov rax, 8");                                          // tag = 8 (null) for mixed_from_value
    emitter.instruction("mov rdi, 0");                                          // value_lo = 0
    emitter.instruction("mov rsi, 0");                                          // value_hi = 0
    emitter.instruction("call __rt_mixed_from_value");                          // box null into a fresh Mixed cell
    emitter.instruction("mov rsp, rbp");                                        // restore stack pointer
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return Mixed* in rax
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Invalid string keys return null only for quiet probes, preserving read and write errors.
    #[test]
    fn mixed_string_key_error_distinguishes_quiet_probes_on_all_targets() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_mixed_array_get(&mut emitter);
            let assembly = emitter.output();
            let invalid = assembly.split_once("__rt_mixed_array_get_string_key_error:\n").unwrap().1;
            let invalid = invalid.split_once("__rt_mixed_array_get_indexed:\n").unwrap().0;
            let (mode, absent) = if target == "linux-x86_64" {
                ("cmp QWORD PTR [rbp - 32], 0", "je __rt_mixed_array_get_null")
            } else { ("ldr x9, [sp, #40]", "cbz x9, __rt_mixed_array_get_null") };
            assert!(invalid.find(mode).unwrap() < invalid.find(absent).unwrap(), "{target}: {invalid}");
            assert!(invalid.contains("_string_offset_type_error_msg"), "{target}: {invalid}");
        }
    }

    /// An ARM operand-owner record cannot hide the saved mode used to select an attached getter.
    #[test]
    fn mixed_array_write_fetch_mode_survives_key_owner_publication_on_all_targets() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_mixed_array_get(&mut emitter);
            let assembly = emitter.output();
            let getter = assembly.split_once("__rt_mixed_array_get_php_box_key:\n").unwrap().1;
            let call = getter.find(if target == "linux-x86_64" { "call r12" } else { "blr x12" }).unwrap();
            let dispatch = &getter[..call];
            assert!(dispatch.contains("_class_offsetget_forwrite_ptrs"), "{target}: {dispatch}");
            let mode = if target == "linux-x86_64" { "test QWORD PTR [rbp - 32], 2" }
                else { "ldr x12, [sp, #88]" };
            assert!(dispatch.contains(mode), "{target}: {dispatch}");
            let warn = if target == "linux-x86_64" { "test QWORD PTR [rbp - 32], 1" }
                else { "tbz x9, #0, __rt_mixed_array_get_null" };
            assert_eq!(assembly.matches(warn).count(), 5, "{target}: write mode must stay quiet");
        }
    }

    /// Each native ABI roots the PHP getter's key before dispatch and detaches before release.
    #[test]
    fn mixed_array_get_key_owner_on_all_targets() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_mixed_array_get(&mut emitter);
            let asm = emitter.output();
            let getter = asm.split("__rt_mixed_array_get_php_box_key:").nth(1).unwrap();
            let publish = getter.find("publish temporary call operand owner").unwrap();
            let call = getter.find(if target == "linux-x86_64" { "call r12" } else { "blr x12" }).unwrap();
            let detach = getter.find("detach temporary call operand owner").unwrap();
            let release = getter.find("__rt_decref_mixed").unwrap();
            assert!(publish < call && call < detach && detach < release, "{target}: {getter}");
            assert!(getter[..call].contains("__rt_cleanup_call_operand_owner"), "{target}");
        }
    }
}
