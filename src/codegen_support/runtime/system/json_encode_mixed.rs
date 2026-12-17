//! Purpose:
//! Emits the `__rt_json_encode_mixed`, `__rt_json_encode_mixed_null` runtime helper assembly for json encode mixed.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - JSON encoders are emitted formatter state machines; escaping, type tags, and buffer growth are observable PHP behavior.
//! - Nested wrappers and invoker markers borrow caller values without consuming their ownership.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::ref_markers;
use crate::codegen_support::sentinels::emit_branch_if_null_container;

/// Emits the `__rt_json_encode_mixed` runtime helper, dispatching on the boxed `Mixed` value_tag.
///
/// ## Inputs
/// - ARM64: `x0` holds the pointer to the boxed `Mixed` cell; null pointers encode as JSON null.
/// - x86_64: `rax` holds the pointer to the boxed `Mixed` cell; null pointers encode as JSON null.
///
/// ## Dispatch
/// Dispatches to the appropriate specialized encoder based on the value_tag:
/// - `0` → integer payload → `__rt_itoa`
/// - `1` → string payload → `__rt_json_encode_str`
/// - `2` → float payload → `__rt_json_encode_float`
/// - `3` → bool payload → `__rt_json_encode_bool`
/// - `4` → indexed array payload → `__rt_json_encode_array_dynamic`
/// - `5` → associative array payload → `__rt_json_encode_assoc`
/// - `6` → object payload → `__rt_json_encode_object` (or `__rt_json_encode_stdclass` for stdClass)
/// - `7` → nested Mixed or persistent reference wrapper → borrowed concrete cell
/// - `8` → explicit null payload → `__rt_json_encode_null`
/// - `11` → invoker marker → borrowed current caller value
/// - Unknown tags → falls through to `__rt_json_encode_null` for PHP compatibility
pub(crate) fn emit_json_encode_mixed(emitter: &mut Emitter, eval_bridge: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_json_encode_mixed_linux_x86_64(emitter, eval_bridge);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: json_encode_mixed ---");
    emitter.label_global("__rt_json_encode_mixed");

    emitter.instruction("cbz x0, __rt_json_encode_mixed_null");                 // null mixed pointers encode as JSON null
    emitter.instruction("ldr x9, [x0]");                                        // load the boxed runtime value_tag
    emitter.instruction("cmp x9, #7");                                          // nested Mixed wrappers expose their current referenced value
    emitter.instruction("b.eq __rt_json_encode_mixed_nested");                  // peel the wrapper without changing its ownership
    emitter.instruction("cmp x9, #11");                                         // descriptor-invoker markers point at caller storage
    emitter.instruction("b.eq __rt_json_encode_mixed_invoker");                 // encode the current caller value instead of null
    emitter.instruction("cmp x9, #0");                                          // is the boxed value an integer?
    emitter.instruction("b.eq __rt_json_encode_mixed_int");                     // encode integers via itoa
    emitter.instruction("cmp x9, #1");                                          // is the boxed value a string?
    emitter.instruction("b.eq __rt_json_encode_mixed_str");                     // encode strings with JSON escaping
    emitter.instruction("cmp x9, #2");                                          // is the boxed value a float?
    emitter.instruction("b.eq __rt_json_encode_mixed_float");                   // encode floats via ftoa
    emitter.instruction("cmp x9, #3");                                          // is the boxed value a bool?
    emitter.instruction("b.eq __rt_json_encode_mixed_bool");                    // encode bools via json_encode_bool
    emitter.instruction("cmp x9, #4");                                          // is the boxed value an indexed array?
    emitter.instruction("b.eq __rt_json_encode_mixed_array");                   // encode nested arrays via the indexed-array helpers
    emitter.instruction("cmp x9, #5");                                          // is the boxed value an associative array?
    emitter.instruction("b.eq __rt_json_encode_mixed_assoc");                   // encode nested associative arrays recursively
    emitter.instruction("cmp x9, #6");                                          // is the boxed value an object instance?
    emitter.instruction("b.eq __rt_json_encode_mixed_object");                  // encode objects via the public-property descriptor walker
    emitter.instruction("cmp x9, #8");                                          // is the boxed value null?
    emitter.instruction("b.eq __rt_json_encode_mixed_null");                    // encode null via json_encode_null
    emitter.instruction("cmp x9, #15");                                         // a boxed buffer handle encodes as null, like a typed buffer
    emitter.instruction("b.eq __rt_json_encode_mixed_null");                    // explicit, not an unknown-tag fall
    emitter.instruction("cmp x9, #16");                                         // so does a reference to a packed record
    emitter.instruction("b.eq __rt_json_encode_mixed_null");                    // explicit, not an unknown-tag fall
    ref_markers::emit_follow_boxed_ref_marker(
        emitter,
        "x0",
        "x9",
        "__rt_json_encode_mixed",
        "__rt_json_encode_mixed_typed_ref",
        "__rt_json_encode_mixed",
    );                                                                          // a reference element encodes its value; resources encode as null

    // A reference marker over a typed cell (`$a[0] =& $int`) has the invoker marker's layout:
    // cell address at +8, stored representation at +16. Anything else encodes as null.
    emitter.label("__rt_json_encode_mixed_typed_ref");
    emitter.instruction("ldr x9, [x0]");                                        // reload the tag the marker follower did not take
    emitter.instruction("cmp x9, #12");                                         // a global reference marker?
    emitter.instruction("b.eq __rt_json_encode_mixed_invoker");                 // encode the typed cell like borrowed caller storage
    emitter.instruction("cmp x9, #13");                                         // a local reference marker?
    emitter.instruction("b.eq __rt_json_encode_mixed_invoker");                 // encode the typed cell like borrowed caller storage
    emitter.instruction("b __rt_json_encode_mixed_null");                       // resources and unknown tags encode as null

    emitter.label("__rt_json_encode_mixed_nested");
    emitter.instruction("ldr x0, [x0, #8]");                                    // borrow the wrapped Mixed cell
    emitter.instruction("b __rt_json_encode_mixed");                            // redispatch until the value is concrete

    emitter.label("__rt_json_encode_mixed_invoker");
    emitter.instruction("ldr x9, [x0, #16]");                                   // load the caller storage representation
    emitter.instruction("ldr x10, [x0, #8]");                                   // load the caller storage address
    emitter.instruction("ldr x0, [x10]");                                       // borrow its current low payload or Mixed cell
    emitter.instruction("cmp x9, #7");                                          // a boxed caller already supplies a complete cell
    emitter.instruction("b.eq __rt_json_encode_mixed");                         // encode the borrowed box directly
    emitter.instruction("sub sp, sp, #48");                                     // reserve a borrowed stack cell and return-address pair
    emitter.instruction("stp x29, x30, [sp, #32]");                             // preserve the caller frame and return address across encoding
    emitter.instruction("str x9, [sp]");                                        // materialize the borrowed runtime tag
    emitter.instruction("str x0, [sp, #8]");                                    // materialize the borrowed low payload
    emitter.instruction("mov x11, #0");                                         // ordinary scalar and heap values have no high payload
    emitter.instruction("cmp x9, #1");                                          // string storage also carries its current length
    emitter.instruction("b.ne __rt_json_encode_mixed_invoker_ready");           // only strings need a high payload word
    emitter.instruction("ldr x11, [x10, #8]");                                  // borrow the current caller string length
    emitter.label("__rt_json_encode_mixed_invoker_ready");
    emitter.instruction("str x11, [sp, #16]");                                  // complete the borrowed stack cell
    emitter.instruction("mov x0, sp");                                          // pass the borrowed cell through ordinary JSON dispatch
    emitter.instruction("bl __rt_json_encode_mixed");                           // encode without retaining or releasing the caller payload
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #48");                                     // discard the non-owning stack cell
    emitter.instruction("ret");                                                 // preserve the returned JSON pointer and length

    emitter.label("__rt_json_encode_mixed_int");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed integer payload
    emitter.instruction("b __rt_itoa");                                         // tail-call to integer JSON encoding

    emitter.label("__rt_json_encode_mixed_str");
    emitter.instruction("ldr x1, [x0, #8]");                                    // load the boxed string pointer
    emitter.instruction("ldr x2, [x0, #16]");                                   // load the boxed string length
    emitter.instruction("b __rt_json_encode_str");                              // tail-call to string JSON encoding

    emitter.label("__rt_json_encode_mixed_float");
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the boxed float bits
    emitter.instruction("fmov d0, x9");                                         // move the boxed float bits into the FP argument register
    emitter.instruction("b __rt_json_encode_float");                            // tail-call the Inf/NaN-checking float JSON encoder

    emitter.label("__rt_json_encode_mixed_bool");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed bool payload
    emitter.instruction("b __rt_json_encode_bool");                             // tail-call to bool JSON encoding

    emitter.label("__rt_json_encode_mixed_array");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed array pointer
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_json_encode_mixed_null");
    emitter.instruction("b __rt_json_encode_array_dynamic");                    // tail-call to the dynamic indexed-array JSON encoder

    emitter.label("__rt_json_encode_mixed_assoc");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed associative-array pointer
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_json_encode_mixed_null");
    emitter.instruction("b __rt_json_encode_assoc");                            // tail-call to associative-array JSON encoding

    emitter.label("__rt_json_encode_mixed_object");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed object pointer
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_json_encode_mixed_null");
    // stdClass instances do not have static property descriptors; encode them
    // through the assoc-array path using the dynamic-property hash at obj+8.
    if eval_bridge {
        // An object the interpreter declared wears the generic stdClass wrapper header, so the
        // class-id test below would send it down the dynamic-property path and encode `{}`.
        // The regular object encoder asks the bridge for `jsonSerialize()` / public properties.
        emitter.instruction("stp x0, x30, [sp, #-16]!");                        // keep the object and return address across the owner probe
        let probe = emitter.target.extern_symbol("__elephc_eval_object_has_dynamic_owner");
        crate::codegen_support::abi::emit_call_label(emitter, &probe);
        emitter.instruction("mov x9, x0");                                      // keep the probe answer while the object is restored
        emitter.instruction("ldp x0, x30, [sp], #16");                          // restore the object and return address
        emitter.instruction("cbnz x9, __rt_json_encode_mixed_object_regular");  // an interpreter-owned object goes to the bridge-aware encoder
    }
    emitter.instruction("ldr x9, [x0]");                                        // load class_id from the object header
    crate::codegen_support::abi::emit_symbol_address(emitter, "x10", "_stdclass_class_id");
    emitter.instruction("ldr x10, [x10]");                                      // load the compile-time stdClass class_id sentinel
    emitter.instruction("cmp x9, x10");                                         // is the receiver a stdClass instance?
    emitter.instruction("b.ne __rt_json_encode_mixed_object_regular");          // no → fall through to the standard property-walking encoder
    emitter.instruction("ldr x0, [x0, #8]");                                    // yes → load the dynamic-property hash from obj+8
    emitter.instruction("b __rt_json_encode_stdclass");                         // tail-call to the stdClass-aware encoder so empty hashes render as `{}`

    emitter.label("__rt_json_encode_mixed_object_regular");
    emitter.instruction("b __rt_json_encode_object");                           // tail-call to the object JSON encoder for declared classes

    emitter.label("__rt_json_encode_mixed_null");
    emitter.instruction("b __rt_json_encode_null");                             // tail-call to JSON null encoding
}

/// x86_64-specific emission of `__rt_json_encode_mixed`, matching the ARM64 dispatcher above.
///
/// ## Inputs
/// - `rax` holds the pointer to the boxed `Mixed` cell; null pointers encode as JSON null.
///
/// ## Dispatch
/// Mirrors the ARM64 dispatch logic using System V AMD64 ABI register conventions:
/// - `0` → integer → `__rt_itoa`
/// - `1` → string → `__rt_json_encode_str` (rax=ptr, rdx=len)
/// - `2` → float → `__rt_json_encode_float` (xmm0=float)
/// - `3` → bool → `__rt_json_encode_bool`
/// - `4` → indexed array → `__rt_json_encode_array_dynamic`
/// - `5` → associative array → `__rt_json_encode_assoc`
/// - `6` → object → `__rt_json_encode_object` or `__rt_json_encode_stdclass`
/// - `7` → nested Mixed or persistent reference wrapper → borrowed concrete cell
/// - `8` → explicit null → `__rt_json_encode_null`
/// - `11` → invoker marker → borrowed current caller value
/// - Unknown tags → `__rt_json_encode_null`
fn emit_json_encode_mixed_linux_x86_64(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: json_encode_mixed ---");
    emitter.label_global("__rt_json_encode_mixed");

    emitter.instruction("test rax, rax");                                       // null mixed boxes encode as the JSON null literal immediately
    emitter.instruction("jz __rt_json_encode_mixed_null");                      // branch to the shared null encoder when no mixed box exists
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the boxed runtime value tag from the mixed cell header
    emitter.instruction("cmp r10, 7");                                          // nested Mixed wrappers expose their current referenced value
    emitter.instruction("je __rt_json_encode_mixed_nested");                    // peel the wrapper without changing its ownership
    emitter.instruction("cmp r10, 11");                                         // descriptor-invoker markers point at caller storage
    emitter.instruction("je __rt_json_encode_mixed_invoker");                   // encode the current caller value instead of null
    emitter.instruction("cmp r10, 0");                                          // is the boxed payload an integer?
    emitter.instruction("je __rt_json_encode_mixed_int");                       // encode integers through the decimal integer helper
    emitter.instruction("cmp r10, 1");                                          // is the boxed payload a string?
    emitter.instruction("je __rt_json_encode_mixed_str");                       // encode strings through the JSON string helper
    emitter.instruction("cmp r10, 2");                                          // is the boxed payload a float?
    emitter.instruction("je __rt_json_encode_mixed_float");                     // encode floats through the decimal float helper
    emitter.instruction("cmp r10, 3");                                          // is the boxed payload a bool?
    emitter.instruction("je __rt_json_encode_mixed_bool");                      // encode bools through the JSON bool helper
    emitter.instruction("cmp r10, 4");                                          // is the boxed payload an indexed array?
    emitter.instruction("je __rt_json_encode_mixed_array");                     // encode nested indexed arrays recursively
    emitter.instruction("cmp r10, 5");                                          // is the boxed payload an associative array?
    emitter.instruction("je __rt_json_encode_mixed_assoc");                     // encode nested associative arrays recursively
    emitter.instruction("cmp r10, 6");                                          // is the boxed payload an object instance?
    emitter.instruction("je __rt_json_encode_mixed_object");                    // encode objects via the public-property descriptor walker
    emitter.instruction("cmp r10, 8");                                          // is the boxed payload null?
    emitter.instruction("je __rt_json_encode_mixed_null");                      // encode explicit null payloads through the shared helper
    emitter.instruction("cmp r10, 15");                                         // a boxed buffer handle encodes as null, like a typed buffer
    emitter.instruction("je __rt_json_encode_mixed_null");                      // explicit, not an unknown-tag fall
    emitter.instruction("cmp r10, 16");                                         // so does a reference to a packed record
    emitter.instruction("je __rt_json_encode_mixed_null");                      // explicit, not an unknown-tag fall
    ref_markers::emit_follow_boxed_ref_marker(
        emitter,
        "rax",
        "r10",
        "__rt_json_encode_mixed",
        "__rt_json_encode_mixed_typed_ref",
        "__rt_json_encode_mixed",
    );                                                                          // a reference element encodes its value; resources encode as null

    // A reference marker over a typed cell has the invoker marker's layout (see AArch64).
    emitter.label("__rt_json_encode_mixed_typed_ref");
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // reload the tag the marker follower did not take
    emitter.instruction("cmp r10, 12");                                         // a global reference marker?
    emitter.instruction("je __rt_json_encode_mixed_invoker");                   // encode the typed cell like borrowed caller storage
    emitter.instruction("cmp r10, 13");                                         // a local reference marker?
    emitter.instruction("je __rt_json_encode_mixed_invoker");                   // encode the typed cell like borrowed caller storage
    emitter.instruction("jmp __rt_json_encode_mixed_null");                     // resources and unknown tags encode as null

    emitter.label("__rt_json_encode_mixed_nested");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // borrow the wrapped Mixed cell
    emitter.instruction("jmp __rt_json_encode_mixed");                          // redispatch until the value is concrete

    emitter.label("__rt_json_encode_mixed_invoker");
    emitter.instruction("mov r10, QWORD PTR [rax + 16]");                       // load the caller storage representation
    emitter.instruction("mov r11, QWORD PTR [rax + 8]");                        // load the caller storage address
    emitter.instruction("mov rax, QWORD PTR [r11]");                            // borrow its current low payload or Mixed cell
    emitter.instruction("cmp r10, 7");                                          // a boxed caller already supplies a complete cell
    emitter.instruction("je __rt_json_encode_mixed");                           // encode the borrowed box directly
    emitter.instruction("sub rsp, 40");                                         // reserve a borrowed stack cell and align the recursive call
    emitter.instruction("mov QWORD PTR [rsp], r10");                            // materialize the borrowed runtime tag
    emitter.instruction("mov QWORD PTR [rsp + 8], rax");                        // materialize the borrowed low payload
    emitter.instruction("xor edx, edx");                                        // ordinary scalar and heap values have no high payload
    emitter.instruction("cmp r10, 1");                                          // string storage also carries its current length
    emitter.instruction("jne __rt_json_encode_mixed_invoker_ready");            // only strings need a high payload word
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // borrow the current caller string length
    emitter.label("__rt_json_encode_mixed_invoker_ready");
    emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                       // complete the borrowed stack cell
    emitter.instruction("mov rax, rsp");                                        // pass the borrowed cell through ordinary JSON dispatch
    emitter.instruction("call __rt_json_encode_mixed");                         // encode without retaining or releasing the caller payload
    emitter.instruction("add rsp, 40");                                         // discard the non-owning stack cell
    emitter.instruction("ret");                                                 // preserve the returned JSON pointer and length

    emitter.label("__rt_json_encode_mixed_int");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed integer payload into the standard integer result register
    emitter.instruction("jmp __rt_itoa");                                       // tail-call to the integer JSON encoder

    emitter.label("__rt_json_encode_mixed_str");
    emitter.instruction("mov rdx, QWORD PTR [rax + 16]");                       // load the boxed string length into the paired x86_64 string result register
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed string pointer into the leading x86_64 string result register
    emitter.instruction("jmp __rt_json_encode_str");                            // tail-call to the JSON string encoder

    emitter.label("__rt_json_encode_mixed_float");
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // load the boxed float bit-pattern from the mixed cell payload
    emitter.instruction("movq xmm0, r10");                                      // move the boxed float bits into the x86_64 floating-point argument register
    emitter.instruction("jmp __rt_json_encode_float");                          // tail-call the Inf/NaN-checking float JSON encoder

    emitter.label("__rt_json_encode_mixed_bool");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed bool payload into the standard integer result register
    emitter.instruction("jmp __rt_json_encode_bool");                           // tail-call to the JSON bool encoder

    emitter.label("__rt_json_encode_mixed_array");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed indexed-array pointer from the mixed cell payload
    emit_branch_if_null_container(emitter, "rax", "r10", "__rt_json_encode_mixed_null");
    emitter.instruction("jmp __rt_json_encode_array_dynamic");                  // tail-call to the dynamic indexed-array JSON encoder

    emitter.label("__rt_json_encode_mixed_assoc");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed associative-array pointer from the mixed cell payload
    emit_branch_if_null_container(emitter, "rax", "r10", "__rt_json_encode_mixed_null");
    emitter.instruction("jmp __rt_json_encode_assoc");                          // tail-call to the associative-array JSON encoder

    emitter.label("__rt_json_encode_mixed_object");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed object pointer from the mixed cell payload
    emit_branch_if_null_container(emitter, "rax", "r10", "__rt_json_encode_mixed_null");
    // stdClass instances do not have static property descriptors; encode them
    // through the assoc-array path using the dynamic-property hash at obj+8.
    if eval_bridge {
        // See the AArch64 emitter: interpreter-owned objects wear the stdClass wrapper header.
        emitter.instruction("push rax");                                        // keep the object across the owner probe (re-aligns the stack)
        emitter.instruction("mov rdi, rax");                                    // pass the object identity to the owner probe
        let probe = emitter.target.extern_symbol("__elephc_eval_object_has_dynamic_owner");
        abi::emit_call_label(emitter, &probe);
        emitter.instruction("mov r10, rax");                                    // keep the probe answer while the object is restored
        emitter.instruction("pop rax");                                         // restore the object pointer
        emitter.instruction("test r10, r10");                                   // does the interpreter own this object?
        emitter.instruction("jnz __rt_json_encode_mixed_object_regular");       // an interpreter-owned object goes to the bridge-aware encoder
    }
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load class_id from the object header
    abi::emit_load_symbol_to_reg(emitter, "r11", "_stdclass_class_id", 0);      // load the compile-time stdClass class_id sentinel
    emitter.instruction("cmp r10, r11");                                        // is the receiver a stdClass instance?
    emitter.instruction("jne __rt_json_encode_mixed_object_regular");           // no → fall through to the standard property-walking encoder
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // yes → load the dynamic-property hash from obj+8
    emitter.instruction("jmp __rt_json_encode_stdclass");                       // tail-call to the stdClass-aware encoder so empty hashes render as `{}`

    emitter.label("__rt_json_encode_mixed_object_regular");
    emitter.instruction("jmp __rt_json_encode_object");                         // tail-call to the object JSON encoder for declared classes

    emitter.label("__rt_json_encode_mixed_null");
    emitter.instruction("jmp __rt_json_encode_null");                           // tail-call to the shared JSON null encoder
}
