//! Purpose:
//! Emits `__rt_mixed_add_int` and `__rt_mixed_sub_int`, the runtime kernel of `$x = $x + k` and
//! `$x = $x - k` on a boxed Mixed local.
//!
//! Called from:
//! - `crate::codegen::lower_inst::strings::lower_mixed_add_int()` for `Op::MixedAddInt` and
//!   `Op::MixedSubInt`.
//!
//! Key details:
//! - A sole-owner integer box in the managed heap is updated in place and returned with one more
//!   owner, exactly as `__rt_mixed_inc_dec` does for `++`, so a widened by-reference parameter
//!   stepped by a literal allocates nothing.
//! - A shared integer box or a float box gets a freshly boxed result without a frame.
//! - An integer overflow and every other payload (null, bool, string, array, object) go through
//!   the numeric helper of the OPERATOR, which owns PHP's float promotion, coercion, warnings and
//!   the TypeError text that names `+` or `-`.
//! - Both entries share one body: the subtracting entry negates the literal (the lowering never
//!   emits `i64::MIN`), runs the same additive fast paths, and a mode register chooses the
//!   numeric helper and the original literal on the slow path.
//! - Contract: AArch64 `x0` = borrowed boxed Mixed, `x1` = literal; x86_64 `rax` / `rdi`. The
//!   result register holds an owned boxed Mixed.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::ir::MixedNumericOp;

/// Emits both helpers for the active target.
pub fn emit_mixed_add_int(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_add_int / mixed_sub_int (PHP $x +/- k on a boxed value) ---");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// The AArch64 bodies; `x3` is the mode register (0 add, 1 sub).
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.label_global("__rt_mixed_sub_int");
    emitter.instruction("neg x1, x1");                                          // subtract by adding the negated literal
    emitter.instruction("mov x3, #1");                                          // remember the operator for the slow path
    emitter.instruction("b __rt_mixed_add_int_body");                           // share the additive fast paths
    emitter.label_global("__rt_mixed_add_int");
    emitter.instruction("mov x3, #0");                                          // remember the operator for the slow path
    emitter.label_shared("__rt_mixed_add_int_body");
    emitter.instruction("cbz x0, __rt_mai_frame");                              // a null pointer needs the generic numeric path
    emitter.instruction("ldr x9, [x0]");                                        // load the boxed cell's runtime tag
    emitter.instruction("cbnz x9, __rt_mai_not_int");                           // only a concrete integer cell can update in place
    abi::emit_symbol_address(emitter, "x10", "_heap_buf");
    emitter.instruction("add x10, x10, #16");                                   // first possible managed payload base
    emitter.instruction("cmp x0, x10");                                         // is the cell below the managed heap window?
    emitter.instruction("b.lo __rt_mai_shared");                                // static and stack cells are never mutated
    abi::emit_symbol_address(emitter, "x11", "_heap_buf");
    abi::emit_symbol_address(emitter, "x12", "_heap_off");
    emitter.instruction("ldr x12, [x12]");                                      // load the live bump extent
    emitter.instruction("add x12, x11, x12");                                   // derive the current heap end
    emitter.instruction("cmp x0, x12");                                         // is the cell outside the live heap window?
    emitter.instruction("b.hs __rt_mai_shared");                                // foreign pointers are never mutated
    emitter.instruction("ldr w12, [x0, #-12]");                                 // load the heap block's reference count
    emitter.instruction("cmp w12, #1");                                         // is this the sole owner of the cell?
    emitter.instruction("b.ne __rt_mai_shared");                                // shared cells must not change under another alias
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the integer payload
    emitter.instruction("adds x10, x9, x1");                                    // apply the literal with PHP's overflow check
    emitter.instruction("b.vs __rt_mai_frame");                                 // an overflowing integer promotes to float in the numeric helper
    emitter.instruction("str x10, [x0, #8]");                                   // publish the result in place
    emitter.instruction("add w12, w12, #1");                                    // retain one reference for the owned result
    emitter.instruction("str w12, [x0, #-12]");                                 // record the retained result owner
    emitter.instruction("ret");                                                 // return the same cell as the owned result
    emitter.label("__rt_mai_shared");
    emitter.instruction("ldr x9, [x0]");                                        // reload the runtime tag of the shared cell
    emitter.label("__rt_mai_not_int");
    emitter.instruction("cbnz x9, __rt_mai_float");                             // a non-integer tag may still be a float
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the integer payload
    emitter.instruction("adds x9, x9, x1");                                     // apply the literal with PHP's overflow check
    emitter.instruction("b.vs __rt_mai_frame");                                 // an overflowing integer promotes to float in the numeric helper
    emitter.instruction("mov x1, x9");                                          // pass the result as the boxing helper's low payload word
    emitter.instruction("mov x2, xzr");                                         // integer payloads do not use a second word
    emitter.instruction("mov x0, #0");                                          // runtime tag 0 = int
    emitter.instruction("b __rt_mixed_from_value");                             // tail-call the boxing helper: it returns the owned result
    emitter.label("__rt_mai_float");
    emitter.instruction("cmp x9, #2");                                          // a float cell uses a double add
    emitter.instruction("b.ne __rt_mai_frame");                                 // every other tag keeps the generic numeric path
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the float payload bits
    emitter.instruction("fmov d0, x9");                                         // move the payload into a float register
    emitter.instruction("scvtf d1, x1");                                        // convert the (possibly negated) literal to a double
    emitter.instruction("fadd d0, d0, d1");                                     // x + k and x + (-k) equal x - k in IEEE double
    emitter.instruction("fmov x1, d0");                                         // pass the result bits as the boxing helper's low payload word
    emitter.instruction("mov x2, xzr");                                         // float payloads only use the low word
    emitter.instruction("mov x0, #2");                                          // runtime tag 2 = float
    emitter.instruction("b __rt_mixed_from_value");                             // tail-call the boxing helper: it returns the owned result
    emitter.label("__rt_mai_frame");
    emitter.instruction("sub sp, sp, #32");                                     // reserve the saved frame without a heap-delta temporary
    emitter.instruction("stp x29, x30, [sp, #16]");                             // preserve the caller frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("cbnz x3, __rt_mai_frame_sub");                         // the subtracting entry uses the subtraction helper
    assert!(abi::emit_mixed_numeric_integer_rhs_call(emitter, MixedNumericOp::Add));
    emitter.instruction("b __rt_mai_frame_done");
    emitter.label("__rt_mai_frame_sub");
    emitter.instruction("neg x1, x1");                                          // restore the literal the program wrote
    assert!(abi::emit_mixed_numeric_integer_rhs_call(emitter, MixedNumericOp::Sub));
    emitter.label("__rt_mai_frame_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the boxed Mixed result in x0
}

/// The x86_64 bodies; `rcx` is the mode register (0 add, 1 sub).
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.label_global("__rt_mixed_sub_int");
    emitter.instruction("neg rdi");                                             // subtract by adding the negated literal
    emitter.instruction("mov ecx, 1");                                          // remember the operator for the slow path
    emitter.instruction("jmp __rt_mixed_add_int_body");                         // share the additive fast paths
    emitter.label_global("__rt_mixed_add_int");
    emitter.instruction("xor ecx, ecx");                                        // remember the operator for the slow path
    emitter.label_shared("__rt_mixed_add_int_body");
    emitter.instruction("test rax, rax");                                       // a null pointer needs the generic numeric path
    emitter.instruction("jz __rt_mai_frame_x86");
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the boxed cell's runtime tag
    emitter.instruction("test r10, r10");                                       // only a concrete integer cell can update in place
    emitter.instruction("jnz __rt_mai_not_int_x86");
    abi::emit_symbol_address(emitter, "r11", "_heap_buf");
    emitter.instruction("lea r8, [r11 + 16]");                                  // first possible managed payload base
    emitter.instruction("cmp rax, r8");                                         // is the cell below the managed heap window?
    emitter.instruction("jb __rt_mai_shared_x86");                              // static and stack cells are never mutated
    abi::emit_symbol_address(emitter, "r9", "_heap_off");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // load the live bump extent
    emitter.instruction("add r9, r11");                                         // derive the current heap end
    emitter.instruction("cmp rax, r9");                                         // is the cell outside the live heap window?
    emitter.instruction("jae __rt_mai_shared_x86");                             // foreign pointers are never mutated
    emitter.instruction("mov r10d, DWORD PTR [rax - 12]");                      // load the heap block's reference count
    emitter.instruction("cmp r10d, 1");                                         // is this the sole owner of the cell?
    emitter.instruction("jne __rt_mai_shared_x86");                             // shared cells must not change under another alias
    emitter.instruction("mov r8, QWORD PTR [rax + 8]");                         // load the integer payload
    emitter.instruction("add r8, rdi");                                         // apply the literal with PHP's overflow check
    emitter.instruction("jo __rt_mai_frame_x86");                               // an overflowing integer promotes to float in the numeric helper
    emitter.instruction("mov QWORD PTR [rax + 8], r8");                         // publish the result in place
    emitter.instruction("add r10d, 1");                                         // retain one reference for the owned result
    emitter.instruction("mov DWORD PTR [rax - 12], r10d");                      // record the retained result owner
    emitter.instruction("ret");                                                 // return the same cell as the owned result
    emitter.label("__rt_mai_shared_x86");
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // reload the runtime tag of the shared cell
    emitter.label("__rt_mai_not_int_x86");
    emitter.instruction("test r10, r10");                                       // is this a shared integer cell?
    emitter.instruction("jnz __rt_mai_float_x86");
    emitter.instruction("mov r8, QWORD PTR [rax + 8]");                         // load the integer payload
    emitter.instruction("add r8, rdi");                                         // apply the literal with PHP's overflow check
    emitter.instruction("jo __rt_mai_frame_x86");                               // an overflowing integer promotes to float in the numeric helper
    emitter.instruction("mov rdi, r8");                                         // pass the result as the boxing helper's low payload word
    emitter.instruction("xor esi, esi");                                        // integer payloads do not use a second word
    emitter.instruction("xor eax, eax");                                        // runtime tag 0 = int
    emitter.instruction("jmp __rt_mixed_from_value");                           // tail-call the boxing helper: it returns the owned result
    emitter.label("__rt_mai_float_x86");
    emitter.instruction("cmp r10, 2");                                          // a float cell uses a double add
    emitter.instruction("jne __rt_mai_frame_x86");                              // every other tag keeps the generic numeric path
    emitter.instruction("movq xmm0, QWORD PTR [rax + 8]");                      // load the float payload
    emitter.instruction("cvtsi2sd xmm1, rdi");                                  // convert the (possibly negated) literal to a double
    emitter.instruction("addsd xmm0, xmm1");                                    // x + k and x + (-k) equal x - k in IEEE double
    emitter.instruction("movq rdi, xmm0");                                      // pass the result bits as the boxing helper's low payload word
    emitter.instruction("xor esi, esi");                                        // float payloads only use the low word
    emitter.instruction("mov eax, 2");                                          // runtime tag 2 = float
    emitter.instruction("jmp __rt_mixed_from_value");                           // tail-call the boxing helper: it returns the owned result
    emitter.label("__rt_mai_frame_x86");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before nested runtime calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 32");                                         // reserve aligned slots as the inc/dec frame does
    emitter.instruction("test ecx, ecx");                                       // which operator was written?
    emitter.instruction("jnz __rt_mai_frame_sub_x86");
    assert!(abi::emit_mixed_numeric_integer_rhs_call(emitter, MixedNumericOp::Add));
    emitter.instruction("jmp __rt_mai_frame_done_x86");
    emitter.label("__rt_mai_frame_sub_x86");
    emitter.instruction("neg rdi");                                             // restore the literal the program wrote
    assert!(abi::emit_mixed_numeric_integer_rhs_call(emitter, MixedNumericOp::Sub));
    emitter.label("__rt_mai_frame_done_x86");
    emitter.instruction("mov rsp, rbp");                                        // release every helper-local slot
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the boxed Mixed result in rax
}
