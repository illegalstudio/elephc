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
    e.instruction("mov x9, x0");                                                // address
    e.instruction("mov x10, x1");                                               // kind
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
    e.instruction("bl __rt_mixed_from_value");                                  // box the element as an owned Mixed
    e.instruction("ldp x29, x30, [sp], #16");                                   // restore the frame
    e.instruction("ret");                                                       // x0 = Mixed*

    e.blank();
    e.comment("--- runtime: mixed_buffer_set ---");
    e.label_global("__rt_mixed_buffer_set");
    e.instruction("stp x29, x30, [sp, #-48]!");                                 // frame for the value, address and kind
    e.instruction("mov x29, sp");                                               // establish the frame
    e.instruction("str x3, [sp, #16]");                                         // the boxed value this write consumes
    e.instruction("bl __rt_mixed_buffer_addr");                                 // x0 = address, x1 = kind
    e.instruction("str x0, [sp, #24]");                                         // keep the address across the casts
    e.instruction("str x1, [sp, #32]");                                         // keep the kind across the casts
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
    e.instruction("mov r9, rax");                                               // address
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
}
