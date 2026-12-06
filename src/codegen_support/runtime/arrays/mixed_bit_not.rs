//! Purpose:
//! Complements boxed PHP integers, floats and byte strings and rejects other values.
//!
//! Called from:
//! - The typed EIR MixedBitNot operation and Magician's scalar bit-not callback.
//!
//! Key details:
//! - The input is borrowed; no input owner survives a float diagnostic callback.
//! - Float conversion shares PHP array-key precision and range diagnostics.
//! - String results are independently boxed and scratch reservations are retired.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Prefix used by the shared target-aware TypeError constructor.
pub(crate) const BIT_NOT_PREFIX: &str = "Cannot perform bitwise not on ";
/// Persistent diagnostic rows, with ordinary objects using their actual class-name row.
pub(crate) const BIT_NOT_TYPE_ROWS: [(&str, usize); 8] = [
    ("_unser_type_true", 4), ("_unser_type_false", 5),
    ("_unser_type_array", 5), ("_unser_type_null", 4),
    ("_unser_type_resource", 8), ("_sprintf_closure_class_name", 7),
    ("_unser_type_object", 6), ("_unser_type_unknown", 7),
];

/// Borrows a Mixed cell in the integer result register and returns a fresh Mixed owner.
pub(crate) fn emit_mixed_bit_not(e: &mut Emitter) {
    if e.target.arch == Arch::X86_64 { emit_x86_64(e); } else { emit_aarch64(e); }
}

/// Emits the AArch64 borrowed-value dispatch and independent result construction.
fn emit_aarch64(e: &mut Emitter) {
    e.blank();
    e.label_global("__rt_mixed_bit_not");
    e.instruction("sub sp, sp, #64");                                           // reserve source, reservation, result and linkage slots
    e.instruction("stp x29, x30, [sp, #48]");                                   // preserve the caller linkage
    e.instruction("add x29, sp, #48");                                          // establish the helper frame
    abi::emit_call_label(e, "__rt_mixed_unbox");
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::INT); // select integer complement
    e.instruction("b.eq __rt_mixed_bit_not_int");                               // integers need no conversion
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::STRING); // select byte-string complement
    e.instruction("b.eq __rt_mixed_bit_not_string");                            // preserve string byte semantics
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::FLOAT); // select implicit float conversion
    e.instruction("b.eq __rt_mixed_bit_not_float");                             // diagnostics precede allocation of the result
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::BOOL); // bool errors name the literal value
    e.instruction("b.eq __rt_mixed_bit_not_bool");                              // distinguish true and false
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::INDEXED_ARRAY); // indexed arrays are unsupported operands
    e.instruction("b.eq __rt_mixed_bit_not_array");                             // select the array diagnostic
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::ASSOC_ARRAY); // associative arrays have the same PHP type
    e.instruction("b.eq __rt_mixed_bit_not_array");                             // select the array diagnostic
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::OBJECT); // objects name their concrete class
    e.instruction("b.eq __rt_mixed_bit_not_object");                            // consult dense class-name metadata
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::NULL); // null is an unsupported operand
    e.instruction("b.eq __rt_mixed_bit_not_null");                              // select the null diagnostic
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::RESOURCE); // resources are unsupported operands
    e.instruction("b.eq __rt_mixed_bit_not_resource");                          // select the resource diagnostic
    elephc_memoir::emit_compare_value_tag(e, "x0", elephc_memoir::ValueTag::CALLABLE); // callable descriptors represent Closure objects
    e.instruction("b.eq __rt_mixed_bit_not_closure");                           // select the Closure diagnostic
    e.instruction("mov x10, #7");                                               // malformed tags use the unknown type
    e.instruction("b __rt_mixed_bit_not_row");                                  // select a persistent diagnostic row
    e.label("__rt_mixed_bit_not_float");
    e.instruction("fmov d0, x1");                                               // pass the unboxed float to the shared conversion
    abi::emit_call_label(e, "__rt_float_key_to_int");
    e.instruction("mov x1, x0");                                                // reuse the converted integer after diagnostics
    e.label("__rt_mixed_bit_not_int");
    e.instruction("mvn x1, x1");                                                // complement the integer payload
    elephc_memoir::emit_load_value_tag(e, "x0", elephc_memoir::ValueTag::INT); // runtime tag identifies an integer
    e.instruction("mov x2, #0");                                                // integer payloads have no high word
    abi::emit_call_label(e, "__rt_mixed_from_value");
    e.instruction("b __rt_mixed_bit_not_done");                                 // return the fresh integer box
    e.label("__rt_mixed_bit_not_string");
    e.instruction("stp x1, x2, [sp]");                                          // preserve the borrowed source slice
    e.instruction("mov x0, x2");                                                // reserve the original string length
    abi::emit_call_label(e, "__rt_concat_reserve");
    e.instruction("str x0, [sp, #16]");                                         // remember the reservation for conditional retirement
    e.instruction("ldp x9, x10, [sp]");                                         // reload source pointer and length
    e.instruction("mov x11, x0");                                               // initialize the destination cursor
    e.label("__rt_mixed_bit_not_bytes");
    e.instruction("cbz x10, __rt_mixed_bit_not_bytes_done");                    // finish after every byte is complemented
    e.instruction("ldrb w12, [x9], #1");                                        // read and advance the source cursor
    e.instruction("mvn w12, w12");                                              // complement the byte without integer string coercion
    e.instruction("strb w12, [x11], #1");                                       // write and advance the destination cursor
    e.instruction("sub x10, x10, #1");                                          // count the remaining bytes
    e.instruction("b __rt_mixed_bit_not_bytes");                                // complement the next source byte
    e.label("__rt_mixed_bit_not_bytes_done");
    e.instruction("ldr x1, [sp, #16]");                                         // return the reserved destination pointer
    e.instruction("ldr x2, [sp, #8]");                                          // return the unchanged byte length
    elephc_memoir::strings::concat_scratch::emit_box_string_and_retire(e, 16, 24);
    e.instruction("b __rt_mixed_bit_not_done");                                 // leave through the common epilogue
    e.label("__rt_mixed_bit_not_bool");
    e.instruction("cmp x1, #0");                                                // inspect the boolean payload
    e.instruction("cset x10, eq");                                              // true uses row zero and false row one
    e.instruction("b __rt_mixed_bit_not_row");                                  // select the literal boolean spelling
    e.label("__rt_mixed_bit_not_array");
    e.instruction("mov x10, #2");                                               // select the array type row
    e.instruction("b __rt_mixed_bit_not_row");                                  // build the catchable TypeError
    e.label("__rt_mixed_bit_not_null");
    e.instruction("mov x10, #3");                                               // select the null type row
    e.instruction("b __rt_mixed_bit_not_row");                                  // build the catchable TypeError
    e.label("__rt_mixed_bit_not_resource");
    e.instruction("mov x10, #4");                                               // select the resource type row
    e.instruction("b __rt_mixed_bit_not_row");                                  // build the catchable TypeError
    e.label("__rt_mixed_bit_not_closure");
    e.instruction("mov x10, #5");                                               // select the Closure class row
    e.instruction("b __rt_mixed_bit_not_row");                                  // build the catchable TypeError
    e.label("__rt_mixed_bit_not_object");
    elephc_memoir::values::object_storage::emit_load_class_id(e, "x13", "x1");
    elephc_memoir::values::class_metadata::emit_load_class_name_count(e, "x10");
    e.instruction("cmp x13, x10");                                              // reject ids outside the metadata table
    e.instruction("b.hs __rt_mixed_bit_not_object_fallback");                   // malformed classes use the object spelling
    elephc_memoir::values::class_metadata::emit_class_name_table_address(e, "x11");
    elephc_memoir::values::class_metadata::emit_class_name_row_address(e, "x2", "x11", "x13", "x12");
    elephc_memoir::values::class_metadata::emit_load_class_name_field(
        e,
        "x12",
        "x2",
        elephc_memoir::values::class_metadata::ClassNameField::NameLength,
    );
    e.instruction("cbnz x12, __rt_mixed_bit_not_error");                        // use the declared class name when available
    e.label("__rt_mixed_bit_not_object_fallback");
    e.instruction("mov x10, #6");                                               // select the generic object spelling
    e.label("__rt_mixed_bit_not_row");
    abi::emit_symbol_address(e, "x11", "_bit_not_type_rows");
    e.instruction("add x2, x11, x10, lsl #4");                                  // select the persistent diagnostic name row
    e.label("__rt_mixed_bit_not_error");
    abi::emit_symbol_address(e, "x0", "_bit_not_prefix");
    abi::emit_load_int_immediate(e, "x1", BIT_NOT_PREFIX.len() as i64);
    e.instruction("mov x3, #0");                                                // the TypeError has no suffix pointer
    e.instruction("mov x4, #0");                                                // the TypeError has no suffix bytes
    e.instruction("ldp x29, x30, [sp, #48]");                                   // restore caller linkage before the tail throw
    e.instruction("add sp, sp, #64");                                           // retire the borrowed-input helper frame
    e.instruction("b __rt_spl_throw_offset_type");                              // construct and throw the standard TypeError
    e.label("__rt_mixed_bit_not_done");
    e.instruction("ldp x29, x30, [sp, #48]");                                   // restore caller linkage
    e.instruction("add sp, sp, #64");                                           // release the helper frame
    e.instruction("ret");                                                       // return the fresh Mixed owner
}

/// Emits the System V dispatch with the same diagnostics, byte transform and ownership.
fn emit_x86_64(e: &mut Emitter) {
    e.blank();
    e.label_global("__rt_mixed_bit_not");
    e.instruction("push rbp");                                                  // preserve and align the caller frame
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 32");                                               // reserve source, reservation and boxed-result slots
    abi::emit_call_label(e, "__rt_mixed_unbox");
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::INT); // select integer complement
    e.instruction("je __rt_mixed_bit_not_int");                                 // integers need no conversion
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::STRING); // select byte-string complement
    e.instruction("je __rt_mixed_bit_not_string");                              // preserve string byte semantics
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::FLOAT); // select implicit float conversion
    e.instruction("je __rt_mixed_bit_not_float");                               // diagnostics precede result allocation
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::BOOL); // bool errors name the literal value
    e.instruction("je __rt_mixed_bit_not_bool");                                // distinguish true and false
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::INDEXED_ARRAY); // indexed arrays are unsupported operands
    e.instruction("je __rt_mixed_bit_not_array");                               // select the array diagnostic
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::ASSOC_ARRAY); // associative arrays have the same PHP type
    e.instruction("je __rt_mixed_bit_not_array");                               // select the array diagnostic
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::OBJECT); // objects name their concrete class
    e.instruction("je __rt_mixed_bit_not_object");                              // consult dense class-name metadata
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::NULL); // null is an unsupported operand
    e.instruction("je __rt_mixed_bit_not_null");                                // select the null diagnostic
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::RESOURCE); // resources are unsupported operands
    e.instruction("je __rt_mixed_bit_not_resource");                            // select the resource diagnostic
    elephc_memoir::emit_compare_value_tag(e, "rax", elephc_memoir::ValueTag::CALLABLE); // callable descriptors represent Closure objects
    e.instruction("je __rt_mixed_bit_not_closure");                             // select the Closure diagnostic
    e.instruction("mov r10, 7");                                                // malformed tags use the unknown type
    e.instruction("jmp __rt_mixed_bit_not_row");                                // select a persistent diagnostic row
    e.label("__rt_mixed_bit_not_float");
    e.instruction("movq xmm0, rdi");                                            // pass the unboxed float to the shared conversion
    abi::emit_call_label(e, "__rt_float_key_to_int");
    e.instruction("mov rdi, rax");                                              // reuse the converted integer after diagnostics
    e.label("__rt_mixed_bit_not_int");
    e.instruction("not rdi");                                                   // complement the integer payload
    elephc_memoir::emit_load_value_tag(e, "eax", elephc_memoir::ValueTag::INT); // runtime tag identifies an integer
    e.instruction("xor esi, esi");                                              // integer payloads have no high word
    abi::emit_call_label(e, "__rt_mixed_from_value");
    e.instruction("jmp __rt_mixed_bit_not_done");                               // return the fresh integer box
    e.label("__rt_mixed_bit_not_string");
    e.instruction("mov QWORD PTR [rbp - 8], rdi");                              // preserve the borrowed source pointer
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // preserve the source byte length
    e.instruction("mov rax, rdx");                                              // reserve the original string length
    abi::emit_call_label(e, "__rt_concat_reserve");
    e.instruction("mov QWORD PTR [rbp - 24], rax");                             // remember the reservation for conditional retirement
    e.instruction("mov r8, QWORD PTR [rbp - 8]");                               // reload the source cursor
    e.instruction("mov rcx, QWORD PTR [rbp - 16]");                             // reload the remaining byte count
    e.instruction("mov r11, rax");                                              // initialize the destination cursor
    e.label("__rt_mixed_bit_not_bytes");
    e.instruction("test rcx, rcx");                                             // check whether every byte was complemented
    e.instruction("jz __rt_mixed_bit_not_bytes_done");                          // finish the bytewise transform
    e.instruction("mov dl, BYTE PTR [r8]");                                     // read the next source byte
    e.instruction("not dl");                                                    // complement the byte without integer string coercion
    e.instruction("mov BYTE PTR [r11], dl");                                    // store the complemented byte
    e.instruction("add r8, 1");                                                 // advance the source cursor
    e.instruction("add r11, 1");                                                // advance the destination cursor
    e.instruction("sub rcx, 1");                                                // count the remaining bytes
    e.instruction("jmp __rt_mixed_bit_not_bytes");                              // complement the next source byte
    e.label("__rt_mixed_bit_not_bytes_done");
    e.instruction("mov rax, QWORD PTR [rbp - 24]");                             // publish the reserved destination pointer
    e.instruction("mov rdx, QWORD PTR [rbp - 16]");                             // publish the original byte length
    elephc_memoir::strings::concat_scratch::emit_box_string_and_retire(e, 24, 32);
    e.instruction("jmp __rt_mixed_bit_not_done");                               // leave through the common epilogue
    e.label("__rt_mixed_bit_not_bool");
    e.instruction("xor r10d, r10d");                                            // true uses row zero
    e.instruction("test rdi, rdi");                                             // inspect the boolean payload
    e.instruction("setz r10b");                                                 // false uses row one
    e.instruction("jmp __rt_mixed_bit_not_row");                                // select the literal boolean spelling
    e.label("__rt_mixed_bit_not_array");
    e.instruction("mov r10, 2");                                                // select the array type row
    e.instruction("jmp __rt_mixed_bit_not_row");                                // build the catchable TypeError
    e.label("__rt_mixed_bit_not_null");
    e.instruction("mov r10, 3");                                                // select the null type row
    e.instruction("jmp __rt_mixed_bit_not_row");                                // build the catchable TypeError
    e.label("__rt_mixed_bit_not_resource");
    e.instruction("mov r10, 4");                                                // select the resource type row
    e.instruction("jmp __rt_mixed_bit_not_row");                                // build the catchable TypeError
    e.label("__rt_mixed_bit_not_closure");
    e.instruction("mov r10, 5");                                                // select the Closure class row
    e.instruction("jmp __rt_mixed_bit_not_row");                                // build the catchable TypeError
    e.label("__rt_mixed_bit_not_object");
    elephc_memoir::values::object_storage::emit_load_class_id(e, "r9", "rdi");
    elephc_memoir::values::class_metadata::emit_load_class_name_count(e, "r10");
    e.instruction("cmp r9, r10");                                               // reject ids outside the metadata table
    e.instruction("jae __rt_mixed_bit_not_object_fallback");                    // malformed classes use the object spelling
    elephc_memoir::values::class_metadata::emit_class_name_table_address(e, "r11");
    elephc_memoir::values::class_metadata::emit_class_name_row_address(e, "rdx", "r11", "r9", "r10");
    elephc_memoir::values::class_metadata::emit_load_class_name_field(
        e,
        "r10",
        "rdx",
        elephc_memoir::values::class_metadata::ClassNameField::NameLength,
    );
    e.instruction("test r10, r10");                                            // inspect the concrete name length
    e.instruction("jne __rt_mixed_bit_not_error");                              // use the declared class name when available
    e.label("__rt_mixed_bit_not_object_fallback");
    e.instruction("mov r10, 6");                                                // select the generic object spelling
    e.label("__rt_mixed_bit_not_row");
    abi::emit_symbol_address(e, "r11", "_bit_not_type_rows");
    e.instruction("shl r10, 4");                                                // compute the diagnostic row byte offset
    e.instruction("lea rdx, [r11 + r10]");                                      // select the persistent diagnostic name row
    e.label("__rt_mixed_bit_not_error");
    abi::emit_symbol_address(e, "rdi", "_bit_not_prefix");
    abi::emit_load_int_immediate(e, "rsi", BIT_NOT_PREFIX.len() as i64);
    e.instruction("xor ecx, ecx");                                              // the TypeError has no suffix pointer
    e.instruction("xor r8d, r8d");                                              // the TypeError has no suffix bytes
    e.instruction("mov rsp, rbp");                                              // retire the borrowed-input helper frame
    e.instruction("pop rbp");                                                   // restore the caller frame before the tail throw
    e.instruction("jmp __rt_spl_throw_offset_type");                            // construct and throw the standard TypeError
    e.label("__rt_mixed_bit_not_done");
    e.instruction("mov rsp, rbp");                                              // release the helper frame
    e.instruction("pop rbp");                                                   // restore the caller frame
    e.instruction("ret");                                                       // return the fresh Mixed owner
}

#[cfg(test)]
mod owner_tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// String complement boxes before retiring its scratch-or-heap reservation.
    #[test]
    fn memoir_transfer_mixed_bit_not_string_retires_reservation_on_every_target() {
        for target_name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(target_name).unwrap());
            emit_mixed_bit_not(&mut emitter);
            let asm = emitter.output();
            let string_path = asm.find("__rt_mixed_bit_not_string:").unwrap();
            let boxed = asm[string_path..].find("__rt_mixed_from_value").unwrap() + string_path;
            let retired = asm[string_path..].find("__rt_heap_free_safe").unwrap() + string_path;
            let done = asm[string_path..].find("__rt_mixed_bit_not_done").unwrap() + string_path;
            assert!(boxed < retired && retired < done, "{target_name}: {asm}");
        }
    }
}
