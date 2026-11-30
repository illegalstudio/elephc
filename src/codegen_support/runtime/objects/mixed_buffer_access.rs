//! Purpose:
//! Emits `__rt_mixed_buffer_get` and `__rt_mixed_buffer_set`: element reads and writes on a
//! `Buffer` handle that sits inside a boxed Mixed cell (an untyped property, a static property,
//! a `mixed` local).
//!
//! Called from:
//! - `__rt_mixed_array_get` and `__rt_mixed_array_set`, when an int payload carries the buffer
//!   marker in its hi word.
//! - `crate::codegen_support::runtime::emitters::managed`.
//!
//! Key details:
//! - A buffer handle is not a PHP value, so it has its own Mixed tag, 15 (`BUFFER_TAG` in
//!   `value_boxing`): the low payload word is the scalar handle and the hi word is `kind`, written
//!   by `emit_box_current_value_as_mixed`. `kind` names the element shape, which the descriptor
//!   does not record:
//!   1 int-like (8 bytes), 2 float, 3 bool, 4 i8, 5 u8, 6 i16, 7 u16, 8 i32, 9 u32, 10 f32.
//! - The handle goes through `__rt_buffer_resolve` and the descriptor bounds check, so a stale
//!   handle or an out-of-range index fails exactly as on the typed path.
//! - `__rt_mixed_buffer_set` consumes the boxed value, like `__rt_mixed_array_set`.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the shared address helper plus the boxed get and set helpers for the active target.
pub fn emit_mixed_buffer_access(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }
    emit_aarch64(emitter);
}

/// ARM64: `__rt_mixed_buffer_addr` (x0 cell, x1 index -> x0 element address, x1 kind).
fn emit_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: mixed_buffer_addr ---");
    e.label_global("__rt_mixed_buffer_addr");
    e.instruction("stp x29, x30, [sp, #-32]!");                                 // frame for the saved index and kind
    e.instruction("mov x29, sp");                                               // establish the frame
    e.instruction("ldr x9, [x0, #16]");                                         // the element kind in the hi word
    e.instruction("str x9, [sp, #16]");                                         // keep the kind across the resolver
    e.instruction("str x1, [sp, #24]");                                         // keep the index across the resolver
    e.instruction("ldr x0, [x0, #8]");                                          // the scalar buffer handle
    e.instruction("bl __rt_buffer_resolve");                                    // validate it: x0 = descriptor
    e.instruction("ldr x10, [sp, #24]");                                        // reload the index
    e.instruction("ldr x12, [x0, #8]");                                         // descriptor logical length
    e.instruction("cmp x10, x12");                                              // unsigned compare also rejects negative indexes
    e.instruction("b.lo __rt_mixed_buffer_addr_ok");                            // in range
    e.instruction("b __rt_buffer_bounds_fail");                                 // out of range never returns
    e.label("__rt_mixed_buffer_addr_ok");
    e.instruction("ldr x11, [x0]");                                             // payload base
    e.instruction("ldr x12, [x0, #16]");                                        // element stride
    e.instruction("madd x0, x10, x12, x11");                                    // element address
    e.instruction("ldr x1, [sp, #16]");                                         // the element kind
    e.instruction("ldp x29, x30, [sp], #32");                                   // restore the frame
    e.instruction("ret");                                                       // x0 = address, x1 = kind

    e.blank();
    e.comment("--- runtime: mixed_buffer_get ---");
    e.label_global("__rt_mixed_buffer_get");
    e.instruction("stp x29, x30, [sp, #-16]!");                                 // save the frame
    e.instruction("mov x29, sp");                                               // establish the frame
    e.instruction("bl __rt_mixed_buffer_addr");                                 // x0 = address, x1 = kind
    e.label_shared("__rt_mixed_buffer_get_after_addr");
    e.instruction("mov x9, x0");                                                // address
    e.instruction("mov x10, x1");                                               // kind
    e.instruction("cmp x10, #10");                                              // a packed record's kind is its layout address
    e.instruction("b.hi __rt_mixed_buffer_get_record");                         // box a reference to the record
    e.instruction("mov x0, #0");                                                // default tag: int
    e.instruction("cmp x10, #2");                                               // float?
    e.instruction("b.eq __rt_mixed_buffer_get_f64");
    e.instruction("cmp x10, #3");                                               // bool?
    e.instruction("b.eq __rt_mixed_buffer_get_bool");
    e.instruction("cmp x10, #4");                                               // i8?
    e.instruction("b.eq __rt_mixed_buffer_get_i8");
    e.instruction("cmp x10, #5");                                               // u8?
    e.instruction("b.eq __rt_mixed_buffer_get_u8");
    e.instruction("cmp x10, #6");                                               // i16?
    e.instruction("b.eq __rt_mixed_buffer_get_i16");
    e.instruction("cmp x10, #7");                                               // u16?
    e.instruction("b.eq __rt_mixed_buffer_get_u16");
    e.instruction("cmp x10, #8");                                               // i32?
    e.instruction("b.eq __rt_mixed_buffer_get_i32");
    e.instruction("cmp x10, #9");                                               // u32?
    e.instruction("b.eq __rt_mixed_buffer_get_u32");
    e.instruction("cmp x10, #10");                                              // f32?
    e.instruction("b.eq __rt_mixed_buffer_get_f32");
    e.instruction("ldr x1, [x9]");                                              // an 8-byte int-like element
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_f64");
    e.instruction("ldr x1, [x9]");                                              // the float's bits
    e.instruction("mov x0, #2");                                                // tag float
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_f32");
    e.instruction("ldr s0, [x9]");                                              // the single-precision element
    e.instruction("fcvt d0, s0");                                               // widen to a double
    e.instruction("fmov x1, d0");                                               // the float's bits
    e.instruction("mov x0, #2");                                                // tag float
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_bool");
    e.instruction("ldr x1, [x9]");                                              // the stored 0 or 1
    e.instruction("mov x0, #3");                                                // tag bool
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_i8");
    e.instruction("ldrsb x1, [x9]");                                            // sign-extend a byte
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_u8");
    e.instruction("ldrb w1, [x9]");                                             // zero-extend a byte
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_i16");
    e.instruction("ldrsh x1, [x9]");                                            // sign-extend a halfword
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_u16");
    e.instruction("ldrh w1, [x9]");                                             // zero-extend a halfword
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_i32");
    e.instruction("ldrsw x1, [x9]");                                            // sign-extend a word
    e.instruction("b __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_u32");
    e.instruction("ldr w1, [x9]");                                              // zero-extend a word
    e.label("__rt_mixed_buffer_get_box");
    e.instruction("mov x2, xzr");                                               // scalar payloads use one word
    e.label("__rt_mixed_buffer_get_box_hi");
    e.instruction("bl __rt_mixed_from_value");                                  // box the element as an owned Mixed
    e.instruction("ldp x29, x30, [sp], #16");                                   // restore the frame
    e.instruction("ret");                                                       // x0 = Mixed*

    e.label("__rt_mixed_buffer_get_record");
    e.instruction("mov x1, x9");                                                // the record address
    e.instruction("mov x2, x10");                                               // its layout
    e.instruction("mov x0, #16");                                               // tag 16: reference to a packed record
    e.instruction("b __rt_mixed_buffer_get_box_hi");                            // box it without clearing the layout word

    e.blank();
    e.comment("--- runtime: mixed_buffer_set ---");
    e.label_global("__rt_mixed_buffer_set");
    e.instruction("stp x29, x30, [sp, #-48]!");                                 // frame for the value, address and kind
    e.instruction("mov x29, sp");                                               // establish the frame
    e.instruction("str x3, [sp, #16]");                                         // the boxed value this write consumes
    e.instruction("bl __rt_mixed_buffer_addr");                                 // x0 = address, x1 = kind
    e.instruction("str x0, [sp, #24]");                                         // keep the address across the casts
    e.instruction("str x1, [sp, #32]");                                         // keep the kind across the casts
    e.instruction("cmp x1, #10");                                               // a packed record element cannot take a scalar
    e.instruction("b.hi __rt_mixed_buffer_set_record");                         // refuse the write
    e.label_shared("__rt_mixed_buffer_set_after_stash");
    e.instruction("ldr x0, [sp, #16]");                                         // the boxed value
    e.instruction("cmp x1, #2");                                                // float?
    e.instruction("b.eq __rt_mixed_buffer_set_float");
    e.instruction("cmp x1, #10");                                               // f32?
    e.instruction("b.eq __rt_mixed_buffer_set_float");
    e.instruction("cmp x1, #3");                                                // bool?
    e.instruction("b.eq __rt_mixed_buffer_set_bool");
    e.instruction("bl __rt_mixed_cast_int");                                    // PHP int cast of the value
    e.instruction("b __rt_mixed_buffer_set_store");
    e.label("__rt_mixed_buffer_set_bool");
    e.instruction("bl __rt_mixed_cast_bool");                                   // PHP bool cast of the value
    e.instruction("b __rt_mixed_buffer_set_store");
    e.label("__rt_mixed_buffer_set_float");
    e.instruction("bl __rt_mixed_cast_float");                                  // PHP float cast of the value: d0
    e.label("__rt_mixed_buffer_set_store");
    e.instruction("ldr x9, [sp, #24]");                                         // element address
    e.instruction("ldr x10, [sp, #32]");                                        // element kind
    e.instruction("cmp x10, #2");
    e.instruction("b.eq __rt_mixed_buffer_set_f64");
    e.instruction("cmp x10, #10");
    e.instruction("b.eq __rt_mixed_buffer_set_f32");
    e.instruction("cmp x10, #4");
    e.instruction("b.eq __rt_mixed_buffer_set_b8");
    e.instruction("cmp x10, #5");
    e.instruction("b.eq __rt_mixed_buffer_set_b8");
    e.instruction("cmp x10, #6");
    e.instruction("b.eq __rt_mixed_buffer_set_b16");
    e.instruction("cmp x10, #7");
    e.instruction("b.eq __rt_mixed_buffer_set_b16");
    e.instruction("cmp x10, #8");
    e.instruction("b.eq __rt_mixed_buffer_set_b32");
    e.instruction("cmp x10, #9");
    e.instruction("b.eq __rt_mixed_buffer_set_b32");
    e.instruction("str x0, [x9]");                                              // an 8-byte int-like or bool element
    e.instruction("b __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_f64");
    e.instruction("str d0, [x9]");                                              // an 8-byte float element
    e.instruction("b __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_f32");
    e.instruction("fcvt s0, d0");                                               // round to single precision
    e.instruction("str s0, [x9]");                                              // a 4-byte float element
    e.instruction("b __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_b8");
    e.instruction("strb w0, [x9]");                                             // keep the low byte
    e.instruction("b __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_b16");
    e.instruction("strh w0, [x9]");                                             // keep the low halfword
    e.instruction("b __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_b32");
    e.instruction("str w0, [x9]");                                              // keep the low word
    e.label("__rt_mixed_buffer_set_release");
    e.instruction("ldr x0, [sp, #16]");                                         // the consumed boxed value
    e.instruction("bl __rt_decref_mixed");                                      // release it
    e.instruction("ldp x29, x30, [sp], #48");                                   // restore the frame
    e.instruction("ret");                                                       // done
    e.label("__rt_mixed_buffer_set_record");
    e.instruction("b __rt_throw_packed_as_value");                              // a record is not a scalar: raise instead of corrupting it

    // __rt_packed_ref_field: x0 = Mixed tag 16, x1 = name, x2 = length -> x0 = field address (0 when
    // the record has no such field), x1 = kind, x2 = nested layout.
    e.blank();
    e.comment("--- runtime: packed_ref_field ---");
    e.label_global("__rt_packed_ref_field");
    e.instruction("ldr x9, [x0, #8]");                                          // the record address
    e.instruction("ldr x10, [x0, #16]");                                        // the layout table
    e.label("__rt_packed_ref_field_loop");
    e.instruction("ldr x11, [x10]");                                            // the next field name, 0 ends the table
    e.instruction("cbz x11, __rt_packed_ref_field_miss");                       // no such field
    e.instruction("ldr x12, [x10, #8]");                                        // its length
    e.instruction("cmp x12, x2");                                               // same length as the requested name?
    e.instruction("b.ne __rt_packed_ref_field_next");                           // no
    e.instruction("mov x13, #0");                                               // byte index
    e.label("__rt_packed_ref_field_cmp");
    e.instruction("cmp x13, x2");                                               // compared every byte?
    e.instruction("b.eq __rt_packed_ref_field_found");                          // the names are equal
    e.instruction("ldrb w14, [x11, x13]");                                      // a byte of the field name
    e.instruction("ldrb w15, [x1, x13]");                                       // the same byte of the request
    e.instruction("cmp w14, w15");                                              // equal?
    e.instruction("b.ne __rt_packed_ref_field_next");                           // no: try the next field
    e.instruction("add x13, x13, #1");                                          // next byte
    e.instruction("b __rt_packed_ref_field_cmp");                               // keep comparing
    e.label("__rt_packed_ref_field_next");
    e.instruction("add x10, x10, #40");                                         // the next 5-word layout entry
    e.instruction("b __rt_packed_ref_field_loop");                              // keep scanning
    e.label("__rt_packed_ref_field_found");
    e.instruction("ldr x12, [x10, #16]");                                       // the field offset
    e.instruction("add x0, x9, x12");                                           // the field address
    e.instruction("ldr x1, [x10, #24]");                                        // the field kind
    e.instruction("ldr x2, [x10, #32]");                                        // the nested layout of an embedded record
    e.instruction("ret");                                                       // x0 = address
    e.label("__rt_packed_ref_field_miss");
    e.instruction("mov x0, #0");                                                // no such field
    e.instruction("ret");                                                       // x0 = 0

    // __rt_packed_ref_get: x0 = Mixed tag 16, x1 = name, x2 = length -> x0 owned Mixed (null when
    // the record has no such field).
    e.blank();
    e.comment("--- runtime: packed_ref_get ---");
    e.label_global("__rt_packed_ref_get");
    e.instruction("stp x29, x30, [sp, #-16]!");                                 // save the frame
    e.instruction("mov x29, sp");                                               // establish the frame
    e.instruction("bl __rt_packed_ref_field");                                  // x0 = address, x1 = kind, x2 = nested layout
    e.instruction("cbz x0, __rt_packed_ref_get_miss");                          // unknown field reads null
    e.instruction("cmp x1, #11");                                               // an embedded record?
    e.instruction("b.eq __rt_packed_ref_get_embedded");                         // reference it
    e.instruction("b __rt_mixed_buffer_get_after_addr");                        // scalar fields box like buffer elements
    e.label("__rt_packed_ref_get_embedded");
    e.instruction("mov x1, x0");                                                // the embedded record's address
    e.instruction("mov x0, #16");                                               // tag 16
    e.instruction("bl __rt_mixed_from_value");                                  // box the reference
    e.instruction("ldp x29, x30, [sp], #16");                                   // restore the frame
    e.instruction("ret");                                                       // x0 = Mixed*
    e.label("__rt_packed_ref_get_miss");
    e.instruction("mov x0, #8");                                                // tag null
    e.instruction("mov x1, #0");                                                // no payload
    e.instruction("mov x2, #0");                                                // no payload
    e.instruction("bl __rt_mixed_from_value");                                  // box null
    e.instruction("ldp x29, x30, [sp], #16");                                   // restore the frame
    e.instruction("ret");                                                       // x0 = Mixed*

    // __rt_packed_ref_set: x0 = Mixed tag 16, x1 = name, x2 = length, x3 = boxed value (borrowed).
    e.blank();
    e.comment("--- runtime: packed_ref_set ---");
    e.label_global("__rt_packed_ref_set");
    e.instruction("stp x29, x30, [sp, #-48]!");                                 // frame for the value, address and kind
    e.instruction("mov x29, sp");                                               // establish the frame
    e.instruction("str x3, [sp, #16]");                                         // the borrowed value
    e.instruction("bl __rt_packed_ref_field");                                  // x0 = address, x1 = kind
    e.instruction("cbz x0, __rt_packed_ref_set_miss");                          // an unknown field takes no write
    e.instruction("cmp x1, #11");                                               // an embedded record?
    e.instruction("b.eq __rt_packed_ref_set_record");                           // a record is not a scalar
    e.instruction("str x0, [sp, #24]");                                         // keep the address
    e.instruction("str x1, [sp, #32]");                                         // keep the kind
    e.instruction("ldr x0, [sp, #16]");                                         // the value
    e.instruction("bl __rt_incref");                                            // the shared tail consumes one reference
    e.instruction("ldr x1, [sp, #32]");                                         // reload the kind
    e.instruction("b __rt_mixed_buffer_set_after_stash");                       // store it like a buffer element
    e.label("__rt_packed_ref_set_record");
    e.instruction("b __rt_throw_packed_as_value");                              // a record is not a scalar: raise instead of corrupting it
    e.label("__rt_packed_ref_set_miss");
    e.instruction("ldp x29, x30, [sp], #48");                                   // restore the frame
    e.instruction("ret");                                                       // nothing to write
}

/// x86_64: the same three helpers, SysV registers.
fn emit_x86_64(e: &mut Emitter) {
    // __rt_mixed_buffer_addr: rdi cell, rsi index -> rax address, rdx kind.
    e.blank();
    e.comment("--- runtime: mixed_buffer_addr ---");
    e.label_global("__rt_mixed_buffer_addr");
    e.instruction("push rbp");                                                  // save the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the frame
    e.instruction("sub rsp, 16");                                               // slots for the index and kind
    e.instruction("mov r10, QWORD PTR [rdi + 16]");                             // the element kind in the hi word
    e.instruction("mov QWORD PTR [rbp - 8], r10");                              // keep the kind across the resolver
    e.instruction("mov QWORD PTR [rbp - 16], rsi");                             // keep the index across the resolver
    e.instruction("mov rax, QWORD PTR [rdi + 8]");                              // the scalar buffer handle
    e.instruction("call __rt_buffer_resolve");                                  // validate it: rax = descriptor
    e.instruction("mov r10, QWORD PTR [rbp - 16]");                             // reload the index
    e.instruction("cmp r10, QWORD PTR [rax + 8]");                              // unsigned compare also rejects negative indexes
    e.instruction("jb __rt_mixed_buffer_addr_ok");                              // in range
    e.instruction("jmp __rt_buffer_bounds_fail");                               // out of range never returns
    e.label("__rt_mixed_buffer_addr_ok");
    e.instruction("imul r10, QWORD PTR [rax + 16]");                            // index times the element stride
    e.instruction("add r10, QWORD PTR [rax]");                                  // plus the payload base
    e.instruction("mov rax, r10");                                              // element address
    e.instruction("mov rdx, QWORD PTR [rbp - 8]");                              // the element kind
    e.instruction("mov rsp, rbp");                                              // restore the stack pointer
    e.instruction("pop rbp");                                                   // restore the frame pointer
    e.instruction("ret");                                                       // rax = address, rdx = kind

    // __rt_mixed_buffer_get: rdi cell, rsi index -> rax Mixed*.
    e.blank();
    e.comment("--- runtime: mixed_buffer_get ---");
    e.label_global("__rt_mixed_buffer_get");
    e.instruction("push rbp");                                                  // save the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the frame
    e.instruction("call __rt_mixed_buffer_addr");                               // rax = address, rdx = kind
    e.label_shared("__rt_mixed_buffer_get_after_addr");
    e.instruction("mov r9, rax");                                               // address
    e.instruction("cmp rdx, 10");                                               // a packed record's kind is its layout address
    e.instruction("ja __rt_mixed_buffer_get_record");                           // box a reference to the record
    e.instruction("xor eax, eax");                                              // default tag: int
    e.instruction("xor esi, esi");                                              // scalar payloads use one word
    e.instruction("cmp rdx, 2");
    e.instruction("je __rt_mixed_buffer_get_f64");
    e.instruction("cmp rdx, 3");
    e.instruction("je __rt_mixed_buffer_get_bool");
    e.instruction("cmp rdx, 4");
    e.instruction("je __rt_mixed_buffer_get_i8");
    e.instruction("cmp rdx, 5");
    e.instruction("je __rt_mixed_buffer_get_u8");
    e.instruction("cmp rdx, 6");
    e.instruction("je __rt_mixed_buffer_get_i16");
    e.instruction("cmp rdx, 7");
    e.instruction("je __rt_mixed_buffer_get_u16");
    e.instruction("cmp rdx, 8");
    e.instruction("je __rt_mixed_buffer_get_i32");
    e.instruction("cmp rdx, 9");
    e.instruction("je __rt_mixed_buffer_get_u32");
    e.instruction("cmp rdx, 10");
    e.instruction("je __rt_mixed_buffer_get_f32");
    e.instruction("mov rdi, QWORD PTR [r9]");                                   // an 8-byte int-like element
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_f64");
    e.instruction("mov rdi, QWORD PTR [r9]");                                   // the float's bits
    e.instruction("mov eax, 2");                                                // tag float
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_f32");
    e.instruction("cvtss2sd xmm0, DWORD PTR [r9]");                             // widen the single to a double
    e.instruction("movq rdi, xmm0");                                            // the float's bits
    e.instruction("mov eax, 2");                                                // tag float
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_bool");
    e.instruction("mov rdi, QWORD PTR [r9]");                                   // the stored 0 or 1
    e.instruction("mov eax, 3");                                                // tag bool
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_i8");
    e.instruction("movsx rdi, BYTE PTR [r9]");                                  // sign-extend a byte
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_u8");
    e.instruction("movzx edi, BYTE PTR [r9]");                                  // zero-extend a byte
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_i16");
    e.instruction("movsx rdi, WORD PTR [r9]");                                  // sign-extend a halfword
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_u16");
    e.instruction("movzx edi, WORD PTR [r9]");                                  // zero-extend a halfword
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_i32");
    e.instruction("movsxd rdi, DWORD PTR [r9]");                                // sign-extend a word
    e.instruction("jmp __rt_mixed_buffer_get_box");
    e.label("__rt_mixed_buffer_get_u32");
    e.instruction("mov edi, DWORD PTR [r9]");                                   // zero-extend a word
    e.label("__rt_mixed_buffer_get_box");
    e.instruction("call __rt_mixed_from_value");                                // box the element as an owned Mixed
    e.instruction("pop rbp");                                                   // restore the frame pointer
    e.instruction("ret");                                                       // rax = Mixed*
    e.label("__rt_mixed_buffer_get_record");
    e.instruction("mov rdi, r9");                                               // the record address
    e.instruction("mov rsi, rdx");                                              // its layout
    e.instruction("mov eax, 16");                                               // tag 16: reference to a packed record
    e.instruction("call __rt_mixed_from_value");                                // box it
    e.instruction("pop rbp");                                                   // restore the frame pointer
    e.instruction("ret");                                                       // rax = Mixed*

    // __rt_mixed_buffer_set: rdi cell, rsi index, rcx boxed value (consumed).
    e.blank();
    e.comment("--- runtime: mixed_buffer_set ---");
    e.label_global("__rt_mixed_buffer_set");
    e.instruction("push rbp");                                                  // save the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the frame
    e.instruction("sub rsp, 32");                                               // slots for the value, address and kind
    e.instruction("mov QWORD PTR [rbp - 8], rcx");                              // the boxed value this write consumes
    e.instruction("call __rt_mixed_buffer_addr");                               // rax = address, rdx = kind
    e.instruction("mov QWORD PTR [rbp - 16], rax");                             // keep the address across the casts
    e.instruction("mov QWORD PTR [rbp - 24], rdx");                             // keep the kind across the casts
    e.instruction("cmp rdx, 10");                                               // a packed record element cannot take a scalar
    e.instruction("ja __rt_mixed_buffer_set_record");                           // refuse the write
    e.label_shared("__rt_mixed_buffer_set_after_stash");
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // the boxed value
    e.instruction("cmp rdx, 2");
    e.instruction("je __rt_mixed_buffer_set_float");
    e.instruction("cmp rdx, 10");
    e.instruction("je __rt_mixed_buffer_set_float");
    e.instruction("cmp rdx, 3");
    e.instruction("je __rt_mixed_buffer_set_bool");
    e.instruction("call __rt_mixed_cast_int");                                  // PHP int cast of the value
    e.instruction("jmp __rt_mixed_buffer_set_store");
    e.label("__rt_mixed_buffer_set_bool");
    e.instruction("call __rt_mixed_cast_bool");                                 // PHP bool cast of the value
    e.instruction("jmp __rt_mixed_buffer_set_store");
    e.label("__rt_mixed_buffer_set_float");
    e.instruction("call __rt_mixed_cast_float");                                // PHP float cast of the value: xmm0
    e.label("__rt_mixed_buffer_set_store");
    e.instruction("mov r9, QWORD PTR [rbp - 16]");                              // element address
    e.instruction("mov r10, QWORD PTR [rbp - 24]");                             // element kind
    e.instruction("cmp r10, 2");
    e.instruction("je __rt_mixed_buffer_set_f64");
    e.instruction("cmp r10, 10");
    e.instruction("je __rt_mixed_buffer_set_f32");
    e.instruction("cmp r10, 4");
    e.instruction("je __rt_mixed_buffer_set_b8");
    e.instruction("cmp r10, 5");
    e.instruction("je __rt_mixed_buffer_set_b8");
    e.instruction("cmp r10, 6");
    e.instruction("je __rt_mixed_buffer_set_b16");
    e.instruction("cmp r10, 7");
    e.instruction("je __rt_mixed_buffer_set_b16");
    e.instruction("cmp r10, 8");
    e.instruction("je __rt_mixed_buffer_set_b32");
    e.instruction("cmp r10, 9");
    e.instruction("je __rt_mixed_buffer_set_b32");
    e.instruction("mov QWORD PTR [r9], rax");                                   // an 8-byte int-like or bool element
    e.instruction("jmp __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_f64");
    e.instruction("movsd QWORD PTR [r9], xmm0");                                // an 8-byte float element
    e.instruction("jmp __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_f32");
    e.instruction("cvtsd2ss xmm0, xmm0");                                       // round to single precision
    e.instruction("movss DWORD PTR [r9], xmm0");                                // a 4-byte float element
    e.instruction("jmp __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_b8");
    e.instruction("mov BYTE PTR [r9], al");                                     // keep the low byte
    e.instruction("jmp __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_b16");
    e.instruction("mov WORD PTR [r9], ax");                                     // keep the low halfword
    e.instruction("jmp __rt_mixed_buffer_set_release");
    e.label("__rt_mixed_buffer_set_b32");
    e.instruction("mov DWORD PTR [r9], eax");                                   // keep the low word
    e.label("__rt_mixed_buffer_set_release");
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // the consumed boxed value
    e.instruction("call __rt_decref_mixed");                                    // release it
    e.instruction("mov rsp, rbp");                                              // restore the stack pointer
    e.instruction("pop rbp");                                                   // restore the frame pointer
    e.instruction("ret");                                                       // done
    e.label("__rt_mixed_buffer_set_record");
    e.instruction("call __rt_throw_packed_as_value");                           // a record is not a scalar: raise instead of corrupting it

    // __rt_packed_ref_field: rdi = Mixed tag 16, rsi = name, rdx = length -> rax = field address (0
    // when the record has no such field), rdx = kind, rcx = nested layout.
    e.blank();
    e.comment("--- runtime: packed_ref_field ---");
    e.label_global("__rt_packed_ref_field");
    e.instruction("mov r8, QWORD PTR [rdi + 8]");                               // the record address
    e.instruction("mov r9, QWORD PTR [rdi + 16]");                              // the layout table
    e.label("__rt_packed_ref_field_loop");
    e.instruction("mov r10, QWORD PTR [r9]");                                   // the next field name, 0 ends the table
    e.instruction("test r10, r10");                                             // end of table?
    e.instruction("je __rt_packed_ref_field_miss");                             // no such field
    e.instruction("cmp QWORD PTR [r9 + 8], rdx");                               // same length as the requested name?
    e.instruction("jne __rt_packed_ref_field_next");                            // no
    e.instruction("xor ecx, ecx");                                              // byte index
    e.label("__rt_packed_ref_field_cmp");
    e.instruction("cmp rcx, rdx");                                              // compared every byte?
    e.instruction("je __rt_packed_ref_field_found");                            // the names are equal
    e.instruction("mov al, BYTE PTR [r10 + rcx]");                              // a byte of the field name
    e.instruction("cmp al, BYTE PTR [rsi + rcx]");                              // the same byte of the request
    e.instruction("jne __rt_packed_ref_field_next");                            // different: try the next field
    e.instruction("inc rcx");                                                   // next byte
    e.instruction("jmp __rt_packed_ref_field_cmp");                             // keep comparing
    e.label("__rt_packed_ref_field_next");
    e.instruction("add r9, 40");                                                // the next 5-word layout entry
    e.instruction("jmp __rt_packed_ref_field_loop");                            // keep scanning
    e.label("__rt_packed_ref_field_found");
    e.instruction("mov rax, QWORD PTR [r9 + 16]");                              // the field offset
    e.instruction("add rax, r8");                                               // the field address
    e.instruction("mov rdx, QWORD PTR [r9 + 24]");                              // the field kind
    e.instruction("mov rcx, QWORD PTR [r9 + 32]");                              // the nested layout of an embedded record
    e.instruction("ret");                                                       // rax = address
    e.label("__rt_packed_ref_field_miss");
    e.instruction("xor eax, eax");                                              // no such field
    e.instruction("ret");                                                       // rax = 0

    // __rt_packed_ref_get: rdi = Mixed tag 16, rsi = name, rdx = length -> rax owned Mixed.
    e.blank();
    e.comment("--- runtime: packed_ref_get ---");
    e.label_global("__rt_packed_ref_get");
    e.instruction("push rbp");                                                  // save the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the frame
    e.instruction("call __rt_packed_ref_field");                                // rax = address, rdx = kind, rcx = nested layout
    e.instruction("test rax, rax");                                             // a known field?
    e.instruction("je __rt_packed_ref_get_miss");                               // unknown field reads null
    e.instruction("cmp rdx, 11");                                               // an embedded record?
    e.instruction("je __rt_packed_ref_get_embedded");                           // reference it
    e.instruction("jmp __rt_mixed_buffer_get_after_addr");                      // scalar fields box like buffer elements
    e.label("__rt_packed_ref_get_embedded");
    e.instruction("mov rdi, rax");                                              // the embedded record's address
    e.instruction("mov rsi, rcx");                                              // its layout
    e.instruction("mov eax, 16");                                               // tag 16
    e.instruction("call __rt_mixed_from_value");                                // box the reference
    e.instruction("pop rbp");                                                   // restore the frame pointer
    e.instruction("ret");                                                       // rax = Mixed*
    e.label("__rt_packed_ref_get_miss");
    e.instruction("mov eax, 8");                                                // tag null
    e.instruction("xor edi, edi");                                              // no payload
    e.instruction("xor esi, esi");                                              // no payload
    e.instruction("call __rt_mixed_from_value");                                // box null
    e.instruction("pop rbp");                                                   // restore the frame pointer
    e.instruction("ret");                                                       // rax = Mixed*

    // __rt_packed_ref_set: rdi = Mixed tag 16, rsi = name, rdx = length, rcx = boxed value (borrowed).
    e.blank();
    e.comment("--- runtime: packed_ref_set ---");
    e.label_global("__rt_packed_ref_set");
    e.instruction("push rbp");                                                  // save the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the frame
    e.instruction("sub rsp, 32");                                               // slots for the value, address and kind
    e.instruction("mov QWORD PTR [rbp - 8], rcx");                              // the borrowed value
    e.instruction("call __rt_packed_ref_field");                                // rax = address, rdx = kind
    e.instruction("test rax, rax");                                             // a known field?
    e.instruction("je __rt_packed_ref_set_miss");                               // an unknown field takes no write
    e.instruction("cmp rdx, 11");                                               // an embedded record?
    e.instruction("je __rt_packed_ref_set_record");                             // a record is not a scalar
    e.instruction("mov QWORD PTR [rbp - 16], rax");                             // keep the address
    e.instruction("mov QWORD PTR [rbp - 24], rdx");                             // keep the kind
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // the value
    e.instruction("call __rt_incref");                                          // the shared tail consumes one reference
    e.instruction("mov rdx, QWORD PTR [rbp - 24]");                             // reload the kind
    e.instruction("jmp __rt_mixed_buffer_set_after_stash");                     // store it like a buffer element
    e.label("__rt_packed_ref_set_record");
    e.instruction("call __rt_throw_packed_as_value");                           // a record is not a scalar: raise instead of corrupting it
    e.label("__rt_packed_ref_set_miss");
    e.instruction("mov rsp, rbp");                                              // restore the stack pointer
    e.instruction("pop rbp");                                                   // restore the frame pointer
    e.instruction("ret");                                                       // nothing to write
}
