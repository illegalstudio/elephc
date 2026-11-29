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
pub(crate) fn emit_json_encode_mixed(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_json_encode_mixed_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: json_encode_mixed ---");
    emitter.label_global("__rt_json_encode_mixed");

    emitter.instruction("cbz x0, __rt_json_encode_mixed_null");                 // null mixed pointers encode as JSON null
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x0");
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::MIXED);
    emitter.instruction("b.eq __rt_json_encode_mixed_nested");                  // peel the wrapper without changing its ownership
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::REFERENCE_CELL);
    emitter.instruction("b.eq __rt_json_encode_mixed_invoker");                 // encode the current caller value instead of null
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::INT);
    emitter.instruction("b.eq __rt_json_encode_mixed_int");                     // encode integers via itoa
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::STRING);
    emitter.instruction("b.eq __rt_json_encode_mixed_str");                     // encode strings with JSON escaping
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::FLOAT);
    emitter.instruction("b.eq __rt_json_encode_mixed_float");                   // encode floats via ftoa
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::BOOL);
    emitter.instruction("b.eq __rt_json_encode_mixed_bool");                    // encode bools via json_encode_bool
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::INDEXED_ARRAY);
    emitter.instruction("b.eq __rt_json_encode_mixed_array");                   // encode nested arrays via the indexed-array helpers
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::ASSOC_ARRAY);
    emitter.instruction("b.eq __rt_json_encode_mixed_assoc");                   // encode nested associative arrays recursively
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::OBJECT);
    emitter.instruction("b.eq __rt_json_encode_mixed_object");                  // encode objects via the public-property descriptor walker
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::NULL);
    emitter.instruction("b.eq __rt_json_encode_mixed_null");                    // encode null via json_encode_null
    emitter.instruction("b __rt_json_encode_mixed_null");                       // remaining tags (resource, ...) currently encode as null

    emitter.label("__rt_json_encode_mixed_nested");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emitter.instruction("b __rt_json_encode_mixed");                            // redispatch until the value is concrete

    emitter.label("__rt_json_encode_mixed_invoker");
    elephc_memoir::layout::emit_load_mixed_pair(emitter, "x10", "x9", "x0");
    emitter.instruction("ldr x0, [x10]");                                       // borrow its current low payload or Mixed cell
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::MIXED);
    emitter.instruction("b.eq __rt_json_encode_mixed");                         // encode the borrowed box directly
    emitter.instruction("sub sp, sp, #48");                                     // reserve a borrowed stack cell and return-address pair
    emitter.instruction("stp x29, x30, [sp, #32]");                             // preserve the caller frame and return address across encoding
    elephc_memoir::layout::emit_store_mixed_tag(emitter, "x9", "sp");
    elephc_memoir::layout::emit_store_mixed_low(emitter, "x0", "sp");
    emitter.instruction("mov x11, #0");                                         // ordinary scalar and heap values have no high payload
    elephc_memoir::emit_compare_value_tag(emitter, "x9", elephc_memoir::ValueTag::STRING);
    emitter.instruction("b.ne __rt_json_encode_mixed_invoker_ready");           // only strings need a high payload word
    emitter.instruction("ldr x11, [x10, #8]");                                  // borrow the current caller string length
    emitter.label("__rt_json_encode_mixed_invoker_ready");
    elephc_memoir::layout::emit_store_mixed_high(emitter, "x11", "sp");
    emitter.instruction("mov x0, sp");                                          // pass the borrowed cell through ordinary JSON dispatch
    emitter.instruction("bl __rt_json_encode_mixed");                           // encode without retaining or releasing the caller payload
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller frame and return address
    emitter.instruction("add sp, sp, #48");                                     // discard the non-owning stack cell
    emitter.instruction("ret");                                                 // preserve the returned JSON pointer and length

    emitter.label("__rt_json_encode_mixed_int");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emitter.instruction("b __rt_itoa");                                         // tail-call to integer JSON encoding

    emitter.label("__rt_json_encode_mixed_str");
    elephc_memoir::layout::emit_load_mixed_pair(emitter, "x1", "x2", "x0");
    emitter.instruction("b __rt_json_encode_str");                              // tail-call to string JSON encoding

    emitter.label("__rt_json_encode_mixed_float");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x9", "x0");
    emitter.instruction("fmov d0, x9");                                         // move the boxed float bits into the FP argument register
    emitter.instruction("b __rt_json_encode_float");                            // tail-call the Inf/NaN-checking float JSON encoder

    emitter.label("__rt_json_encode_mixed_bool");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emitter.instruction("b __rt_json_encode_bool");                             // tail-call to bool JSON encoding

    emitter.label("__rt_json_encode_mixed_array");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_json_encode_mixed_null");
    emitter.instruction("b __rt_json_encode_array_dynamic");                    // tail-call to the dynamic indexed-array JSON encoder

    emitter.label("__rt_json_encode_mixed_assoc");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_json_encode_mixed_null");
    emitter.instruction("b __rt_json_encode_assoc");                            // tail-call to associative-array JSON encoding

    emitter.label("__rt_json_encode_mixed_object");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "x0", "x0");
    emit_branch_if_null_container(emitter, "x0", "x9", "__rt_json_encode_mixed_null");
    // stdClass instances do not have static property descriptors; encode them
    // through the assoc-array path using the dynamic-property hash at obj+8.
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x9", "x0");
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
fn emit_json_encode_mixed_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: json_encode_mixed ---");
    emitter.label_global("__rt_json_encode_mixed");

    emitter.instruction("test rax, rax");                                       // null mixed boxes encode as the JSON null literal immediately
    emitter.instruction("jz __rt_json_encode_mixed_null");                      // branch to the shared null encoder when no mixed box exists
    elephc_memoir::layout::emit_load_mixed_tag(emitter, "r10", "rax");
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::MIXED);
    emitter.instruction("je __rt_json_encode_mixed_nested");                    // peel the wrapper without changing its ownership
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::REFERENCE_CELL);
    emitter.instruction("je __rt_json_encode_mixed_invoker");                   // encode the current caller value instead of null
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::INT);
    emitter.instruction("je __rt_json_encode_mixed_int");                       // encode integers through the decimal integer helper
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::STRING);
    emitter.instruction("je __rt_json_encode_mixed_str");                       // encode strings through the JSON string helper
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::FLOAT);
    emitter.instruction("je __rt_json_encode_mixed_float");                     // encode floats through the decimal float helper
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::BOOL);
    emitter.instruction("je __rt_json_encode_mixed_bool");                      // encode bools through the JSON bool helper
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::INDEXED_ARRAY);
    emitter.instruction("je __rt_json_encode_mixed_array");                     // encode nested indexed arrays recursively
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::ASSOC_ARRAY);
    emitter.instruction("je __rt_json_encode_mixed_assoc");                     // encode nested associative arrays recursively
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::OBJECT);
    emitter.instruction("je __rt_json_encode_mixed_object");                    // encode objects via the public-property descriptor walker
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::NULL);
    emitter.instruction("je __rt_json_encode_mixed_null");                      // encode explicit null payloads through the shared helper
    emitter.instruction("jmp __rt_json_encode_mixed_null");                     // remaining tags (resource, ...) currently encode as null on x86_64 too

    emitter.label("__rt_json_encode_mixed_nested");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emitter.instruction("jmp __rt_json_encode_mixed");                          // redispatch until the value is concrete

    emitter.label("__rt_json_encode_mixed_invoker");
    elephc_memoir::layout::emit_load_mixed_pair(emitter, "r11", "r10", "rax");
    emitter.instruction("mov rax, QWORD PTR [r11]");                            // borrow its current low payload or Mixed cell
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::MIXED);
    emitter.instruction("je __rt_json_encode_mixed");                           // encode the borrowed box directly
    emitter.instruction("sub rsp, 40");                                         // reserve a borrowed stack cell and align the recursive call
    elephc_memoir::layout::emit_store_mixed_tag(emitter, "r10", "rsp");
    elephc_memoir::layout::emit_store_mixed_low(emitter, "rax", "rsp");
    emitter.instruction("xor edx, edx");                                        // ordinary scalar and heap values have no high payload
    elephc_memoir::emit_compare_value_tag(emitter, "r10", elephc_memoir::ValueTag::STRING);
    emitter.instruction("jne __rt_json_encode_mixed_invoker_ready");            // only strings need a high payload word
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // borrow the current caller string length
    emitter.label("__rt_json_encode_mixed_invoker_ready");
    elephc_memoir::layout::emit_store_mixed_high(emitter, "rdx", "rsp");
    emitter.instruction("mov rax, rsp");                                        // pass the borrowed cell through ordinary JSON dispatch
    emitter.instruction("call __rt_json_encode_mixed");                         // encode without retaining or releasing the caller payload
    emitter.instruction("add rsp, 40");                                         // discard the non-owning stack cell
    emitter.instruction("ret");                                                 // preserve the returned JSON pointer and length

    emitter.label("__rt_json_encode_mixed_int");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emitter.instruction("jmp __rt_itoa");                                       // tail-call to the integer JSON encoder

    emitter.label("__rt_json_encode_mixed_str");
    elephc_memoir::layout::emit_load_mixed_pair(emitter, "rax", "rdx", "rax");
    emitter.instruction("jmp __rt_json_encode_str");                            // tail-call to the JSON string encoder

    emitter.label("__rt_json_encode_mixed_float");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "r10", "rax");
    emitter.instruction("movq xmm0, r10");                                      // move the boxed float bits into the x86_64 floating-point argument register
    emitter.instruction("jmp __rt_json_encode_float");                          // tail-call the Inf/NaN-checking float JSON encoder

    emitter.label("__rt_json_encode_mixed_bool");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emitter.instruction("jmp __rt_json_encode_bool");                           // tail-call to the JSON bool encoder

    emitter.label("__rt_json_encode_mixed_array");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emit_branch_if_null_container(emitter, "rax", "r10", "__rt_json_encode_mixed_null");
    emitter.instruction("jmp __rt_json_encode_array_dynamic");                  // tail-call to the dynamic indexed-array JSON encoder

    emitter.label("__rt_json_encode_mixed_assoc");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emit_branch_if_null_container(emitter, "rax", "r10", "__rt_json_encode_mixed_null");
    emitter.instruction("jmp __rt_json_encode_assoc");                          // tail-call to the associative-array JSON encoder

    emitter.label("__rt_json_encode_mixed_object");
    elephc_memoir::layout::emit_load_mixed_low(emitter, "rax", "rax");
    emit_branch_if_null_container(emitter, "rax", "r10", "__rt_json_encode_mixed_null");
    // stdClass instances do not have static property descriptors; encode them
    // through the assoc-array path using the dynamic-property hash at obj+8.
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r10", "rax");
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
