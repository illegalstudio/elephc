//! Purpose:
//! Emits the run-time probes that decide why a class-method callback is not callable from the
//! registering scope: missing method, instance method named statically, private, protected.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Both probes share one body; only the static check differs between a `C::m` target and an
//!   `[$obj, m]` target, so a wrapper label sets the flag and jumps into the common body.
//! - Parameters are NUL-terminated `char*` (the extern `string` ABI), compared by an internal
//!   ASCII case-insensitive routine, matching PHP case-insensitive class and method lookup.
//! - The probes scan `_cbmvis_method_table` / `_cbmvis_parent_table` emitted with the program.
//! - Result codes: -1 no such method, 0 callable, 3 non-static named statically, 4 private
//!   denied, 5 protected denied.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits both callback-visibility probes for the current target.
/// Dispatches to x86_64 or ARM64 emitters based on `emitter.target.arch`.
pub(crate) fn emit_callback_method_visibility(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }
    emit_aarch64(emitter);
}

/// Emits the ARM64 probes. Entry: x0 target class cstr, x1 method cstr, x2 scope class cstr
/// (empty when global), x6 set by the wrapper to 0 for a static call or 1 for an object call.
/// Result in x0.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: case-insensitive cstr equality (internal) ---");
    emitter.label_shared("__elephc_cbvm_strieq");
    emitter.label("__elephc_cbvm_strieq_loop");
    emitter.instruction("ldrb w4, [x0]");                                       // load one byte of the first string
    emitter.instruction("ldrb w5, [x1]");                                       // load one byte of the second string
    emitter.instruction("cmp w4, #65");                                         // is the first byte an uppercase ASCII letter?
    emitter.instruction("b.lt __elephc_cbvm_strieq_low1");                      // no: keep the byte as it is
    emitter.instruction("cmp w4, #90");                                         // is it past Z?
    emitter.instruction("b.gt __elephc_cbvm_strieq_low1");                      // no: lowercase it
    emitter.instruction("add w4, w4, #32");                                     // lowercase the first byte
    emitter.label("__elephc_cbvm_strieq_low1");
    emitter.instruction("cmp w5, #65");                                         // is the second byte an uppercase ASCII letter?
    emitter.instruction("b.lt __elephc_cbvm_strieq_cmp");                       // no: keep the byte as it is
    emitter.instruction("cmp w5, #90");                                         // is it past Z?
    emitter.instruction("b.gt __elephc_cbvm_strieq_cmp");                       // no: lowercase it
    emitter.instruction("add w5, w5, #32");                                     // lowercase the second byte
    emitter.label("__elephc_cbvm_strieq_cmp");
    emitter.instruction("cmp w4, w5");                                          // compare the two lowercased bytes
    emitter.instruction("b.ne __elephc_cbvm_strieq_ne");                        // different bytes: the strings differ
    emitter.instruction("cbz w4, __elephc_cbvm_strieq_eq");                     // both NUL: the strings are equal
    emitter.instruction("add x0, x0, #1");                                      // advance the first string
    emitter.instruction("add x1, x1, #1");                                      // advance the second string
    emitter.instruction("b __elephc_cbvm_strieq_loop");                         // compare the next byte pair
    emitter.label("__elephc_cbvm_strieq_eq");
    emitter.instruction("mov x0, #0");                                          // equal: return zero
    emitter.instruction("ret");                                                 // return to the probe
    emitter.label("__elephc_cbvm_strieq_ne");
    emitter.instruction("mov x0, #1");                                          // different: return nonzero
    emitter.instruction("ret");                                                 // return to the probe
    emitter.blank();
    emitter.comment("--- runtime: callback method visibility, static-call probe ---");
    emitter.label_global(&emitter.target.extern_symbol("__elephc_callback_method_visibility_raw"));
    emitter.instruction("mov x6, #0");                                          // static-call probe: the static check applies
    emitter.instruction("b __elephc_cbvm_common");                              // enter the shared body
    emitter.blank();
    emitter.comment("--- runtime: callback method visibility, object-call probe ---");
    emitter.label_global(&emitter.target.extern_symbol("__elephc_callback_object_method_visibility_raw"));
    emitter.instruction("mov x6, #1");                                          // object-call probe: instance methods are callable
    emitter.label_shared("__elephc_cbvm_common");
    emitter.instruction("sub sp, sp, #112");                                    // reserve the probe frame
    emitter.instruction("stp x29, x30, [sp, #96]");                             // save the frame pointer and return address
    emitter.instruction("add x29, sp, #96");                                    // establish this helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the target class cstr
    emitter.instruction("str x1, [sp, #8]");                                    // save the method cstr
    emitter.instruction("str x2, [sp, #16]");                                   // save the scope class cstr
    emitter.instruction("str x6, [sp, #24]");                                   // save the object-target flag
    abi::emit_symbol_address(emitter, "x9", "_cbmvis_method_table");
    emitter.instruction("str x9, [sp, #32]");                                   // save the method table base
    abi::emit_symbol_address(emitter, "x9", "_cbmvis_method_count");
    emitter.instruction("ldr x9, [x9]");                                        // load the method row count
    emitter.instruction("str x9, [sp, #40]");                                   // bound the method table scan
    emitter.instruction("str xzr, [sp, #48]");                                  // scan the method table from row zero
    emitter.label("__elephc_cbvm_scan");
    emitter.instruction("ldr x10, [sp, #48]");                                  // load the current row index
    emitter.instruction("ldr x11, [sp, #40]");                                  // load the row count
    emitter.instruction("cmp x10, x11");                                        // is the scan exhausted?
    emitter.instruction("b.ge __elephc_cbvm_missing");                          // no row matched the class and method
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the method table base
    emitter.instruction("mov x12, #32");                                        // one method row is four words
    emitter.instruction("madd x10, x10, x12, x9");                              // address the current row
    emitter.instruction("str x10, [sp, #56]");                                  // keep the row pointer across the comparisons
    emitter.instruction("ldr x0, [sp, #0]");                                    // candidate class cstr
    emitter.instruction("ldr x1, [x10]");                                       // row class cstr
    emitter.instruction("bl __elephc_cbvm_strieq");                             // PHP compares class names case-insensitively
    emitter.instruction("cbnz x0, __elephc_cbvm_next");                         // a different class: keep scanning
    emitter.instruction("ldr x10, [sp, #56]");                                  // reload the row pointer
    emitter.instruction("ldr x0, [sp, #8]");                                    // candidate method cstr
    emitter.instruction("ldr x1, [x10, #8]");                                   // row method cstr
    emitter.instruction("bl __elephc_cbvm_strieq");                             // method names are case-insensitive too
    emitter.instruction("cbnz x0, __elephc_cbvm_next");                         // a different method: keep scanning
    emitter.instruction("ldr x10, [sp, #56]");                                  // reload the matched row
    emitter.instruction("ldr x13, [x10, #16]");                                 // load the flags word
    emitter.instruction("str x13, [sp, #64]");                                  // save the flags for the decision
    emitter.instruction("ldr x9, [x10, #24]");                                  // declaring class cstr
    emitter.instruction("str x9, [sp, #72]");                                   // save it for the private check
    emitter.instruction("b __elephc_cbvm_decide");                              // a matching row: decide the reason code
    emitter.label("__elephc_cbvm_next");
    emitter.instruction("ldr x10, [sp, #48]");                                  // advance to the next row
    emitter.instruction("add x10, x10, #1");                                    // next row index
    emitter.instruction("str x10, [sp, #48]");                                  // store the row index
    emitter.instruction("b __elephc_cbvm_scan");                                // continue the scan
    emitter.label("__elephc_cbvm_decide");
    emitter.instruction("ldr x13, [sp, #64]");                                  // reload the flags
    emitter.instruction("and x14, x13, #3");                                    // visibility: 0 public, 1 protected, 2 private
    emitter.instruction("lsr x15, x13, #2");                                    // extract the static bit
    emitter.instruction("and x15, x15, #1");                                    // static flag as 0 or 1
    emitter.instruction("ldr x6, [sp, #24]");                                   // reload the object-target flag
    emitter.instruction("cbnz x6, __elephc_cbvm_static_ok");                    // an object call skips the static check
    emitter.instruction("cbnz x15, __elephc_cbvm_static_ok");                   // a static method named statically is fine
    emitter.instruction("mov x0, #3");                                          // instance method named statically
    emitter.instruction("b __elephc_cbvm_done");                                // publish the reason code
    emitter.label("__elephc_cbvm_static_ok");
    emitter.instruction("cmp x14, #2");                                         // is the method private?
    emitter.instruction("b.ne __elephc_cbvm_protected");                        // no: try the protected check
    emitter.instruction("ldr x9, [sp, #16]");                                   // load the scope cstr
    emitter.instruction("ldrb w9, [x9]");                                       // load the first scope byte
    emitter.instruction("cbz w9, __elephc_cbvm_private_denied");                // empty scope: private is unreachable
    emitter.instruction("ldr x0, [sp, #16]");                                   // scope class cstr
    emitter.instruction("ldr x1, [sp, #72]");                                   // declaring class cstr
    emitter.instruction("bl __elephc_cbvm_strieq");                             // private needs the declaring scope
    emitter.instruction("cbnz x0, __elephc_cbvm_private_denied");               // a foreign scope cannot call a private method
    emitter.instruction("mov x0, #0");                                          // the declaring scope may call it
    emitter.instruction("b __elephc_cbvm_done");                                // publish the reason code
    emitter.label("__elephc_cbvm_private_denied");
    emitter.instruction("mov x0, #4");                                          // private method from a foreign scope
    emitter.instruction("b __elephc_cbvm_done");                                // publish the reason code
    emitter.label("__elephc_cbvm_protected");
    emitter.instruction("cmp x14, #1");                                         // is the method protected?
    emitter.instruction("b.ne __elephc_cbvm_public");                           // no: the method is public
    emitter.instruction("ldr x9, [sp, #16]");                                   // load the scope cstr
    emitter.instruction("ldrb w10, [x9]");                                      // load the first scope byte
    emitter.instruction("cbz w10, __elephc_cbvm_protected_denied");             // empty scope: protected is unreachable
    emitter.instruction("str x9, [sp, #80]");                                   // start the ancestor walk at the scope
    emitter.label("__elephc_cbvm_prot_loop");
    emitter.instruction("ldr x0, [sp, #80]");                                   // ancestor cstr
    emitter.instruction("ldr x1, [sp, #0]");                                    // target class cstr
    emitter.instruction("bl __elephc_cbvm_strieq");                             // the target itself grants protected access
    emitter.instruction("cbz x0, __elephc_cbvm_public");                        // scope is the target: protected is visible
    abi::emit_symbol_address(emitter, "x9", "_cbmvis_parent_table");
    emitter.instruction("str x9, [sp, #32]");                                   // parent table base
    abi::emit_symbol_address(emitter, "x9", "_cbmvis_parent_count");
    emitter.instruction("ldr x9, [x9]");                                        // parent row count
    emitter.instruction("str x9, [sp, #40]");                                   // bound the parent scan
    emitter.instruction("str xzr, [sp, #48]");                                  // scan the parent table from row zero
    emitter.label("__elephc_cbvm_parent_scan");
    emitter.instruction("ldr x10, [sp, #48]");                                  // parent row index
    emitter.instruction("ldr x11, [sp, #40]");                                  // parent row count
    emitter.instruction("cmp x10, x11");                                        // is the parent scan exhausted?
    emitter.instruction("b.ge __elephc_cbvm_protected_denied");                 // no ancestor matched the target: denied
    emitter.instruction("ldr x9, [sp, #32]");                                   // parent table base
    emitter.instruction("mov x12, #16");                                        // one parent row is two words
    emitter.instruction("madd x10, x10, x12, x9");                              // address the current parent row
    emitter.instruction("ldr x0, [sp, #80]");                                   // ancestor cstr
    emitter.instruction("ldr x1, [x10]");                                       // row class cstr
    emitter.instruction("bl __elephc_cbvm_strieq");                             // find the row of this ancestor
    emitter.instruction("cbnz x0, __elephc_cbvm_parent_next");                  // not this ancestor: keep scanning
    emitter.instruction("ldr x9, [x10, #8]");                                   // parent cstr
    emitter.instruction("str x9, [sp, #80]");                                   // walk up to the parent
    emitter.instruction("b __elephc_cbvm_prot_loop");                           // compare the parent against the target
    emitter.label("__elephc_cbvm_parent_next");
    emitter.instruction("ldr x10, [sp, #48]");                                  // advance to the next parent row
    emitter.instruction("add x10, x10, #1");                                    // next parent row index
    emitter.instruction("str x10, [sp, #48]");                                  // store the parent row index
    emitter.instruction("b __elephc_cbvm_parent_scan");                         // continue the parent scan
    emitter.label("__elephc_cbvm_protected_denied");
    emitter.instruction("mov x0, #5");                                          // protected method from a foreign scope
    emitter.instruction("b __elephc_cbvm_done");                                // publish the reason code
    emitter.label("__elephc_cbvm_public");
    emitter.instruction("mov x0, #0");                                          // public method: callable
    emitter.instruction("b __elephc_cbvm_done");                                // publish the reason code
    emitter.label("__elephc_cbvm_missing");
    emitter.instruction("mov x0, #-1");                                         // the class has no method of this name
    emitter.label("__elephc_cbvm_done");
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the probe frame
    emitter.instruction("ret");                                                 // return the reason code in x0
}

/// Emits the x86_64 probes. Entry: rdi target class cstr, rsi method cstr, rdx scope class
/// cstr (empty when global), r10 set by the wrapper to 0 for a static call or 1 for an
/// object call. Result in rax.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: case-insensitive cstr equality (internal) ---");
    emitter.label_shared("__elephc_cbvm_strieq_x86_64");
    emitter.label("__elephc_cbvm_strieq_loop_x86_64");
    emitter.instruction("movzx r8d, BYTE PTR [rdi]");                           // load one byte of the first string
    emitter.instruction("movzx r9d, BYTE PTR [rsi]");                           // load one byte of the second string
    emitter.instruction("cmp r8b, 65");                                         // is the first byte an uppercase ASCII letter?
    emitter.instruction("jl __elephc_cbvm_strieq_low1_x86_64");                 // no: keep the byte as it is
    emitter.instruction("cmp r8b, 90");                                         // is it past Z?
    emitter.instruction("jg __elephc_cbvm_strieq_low1_x86_64");                 // no: lowercase it
    emitter.instruction("add r8b, 32");                                         // lowercase the first byte
    emitter.label("__elephc_cbvm_strieq_low1_x86_64");
    emitter.instruction("cmp r9b, 65");                                         // is the second byte an uppercase ASCII letter?
    emitter.instruction("jl __elephc_cbvm_strieq_cmp_x86_64");                  // no: keep the byte as it is
    emitter.instruction("cmp r9b, 90");                                         // is it past Z?
    emitter.instruction("jg __elephc_cbvm_strieq_cmp_x86_64");                  // no: lowercase it
    emitter.instruction("add r9b, 32");                                         // lowercase the second byte
    emitter.label("__elephc_cbvm_strieq_cmp_x86_64");
    emitter.instruction("cmp r8b, r9b");                                        // compare the two lowercased bytes
    emitter.instruction("jne __elephc_cbvm_strieq_ne_x86_64");                  // different bytes: the strings differ
    emitter.instruction("test r8b, r8b");                                       // both bytes NUL?
    emitter.instruction("jz __elephc_cbvm_strieq_eq_x86_64");                   // both NUL: the strings are equal
    emitter.instruction("inc rdi");                                             // advance the first string
    emitter.instruction("inc rsi");                                             // advance the second string
    emitter.instruction("jmp __elephc_cbvm_strieq_loop_x86_64");                // compare the next byte pair
    emitter.label("__elephc_cbvm_strieq_eq_x86_64");
    emitter.instruction("xor eax, eax");                                        // equal: return zero
    emitter.instruction("ret");                                                 // return to the probe
    emitter.label("__elephc_cbvm_strieq_ne_x86_64");
    emitter.instruction("mov eax, 1");                                          // different: return nonzero
    emitter.instruction("ret");                                                 // return to the probe
    emitter.blank();
    emitter.comment("--- runtime: callback method visibility, static-call probe ---");
    emitter.label_global(&emitter.target.extern_symbol("__elephc_callback_method_visibility_raw"));
    emitter.instruction("xor r10d, r10d");                                      // static-call probe: the static check applies
    emitter.instruction("jmp __elephc_cbvm_common_x86_64");                     // enter the shared body
    emitter.blank();
    emitter.comment("--- runtime: callback method visibility, object-call probe ---");
    emitter.label_global(&emitter.target.extern_symbol("__elephc_callback_object_method_visibility_raw"));
    emitter.instruction("mov r10d, 1");                                         // object-call probe: instance methods are callable
    emitter.label_shared("__elephc_cbvm_common_x86_64");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish this helper frame pointer
    emitter.instruction("sub rsp, 96");                                         // reserve twelve spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the target class cstr
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the method cstr
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the scope class cstr
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save the object-target flag
    abi::emit_symbol_address(emitter, "r10", "_cbmvis_method_table");
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save the method table base
    abi::emit_symbol_address(emitter, "r10", "_cbmvis_method_count");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the method row count
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // bound the method table scan
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // scan the method table from row zero
    emitter.label("__elephc_cbvm_scan_x86_64");
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // load the current row index
    emitter.instruction("cmp r10, QWORD PTR [rbp - 48]");                       // is the scan exhausted?
    emitter.instruction("jge __elephc_cbvm_missing_x86_64");                    // no row matched the class and method
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the method table base
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // row index for scaling
    emitter.instruction("imul rax, rax, 32");                                   // one method row is four words
    emitter.instruction("add r11, rax");                                        // address the current row
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // keep the row pointer across the comparisons
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // candidate class cstr
    emitter.instruction("mov rsi, QWORD PTR [r11]");                            // row class cstr
    emitter.instruction("call __elephc_cbvm_strieq_x86_64");                    // PHP compares class names case-insensitively
    emitter.instruction("test rax, rax");                                       // zero means the class names match
    emitter.instruction("jnz __elephc_cbvm_next_x86_64");                       // a different class: keep scanning
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // reload the row pointer
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // candidate method cstr
    emitter.instruction("mov rsi, QWORD PTR [r11 + 8]");                        // row method cstr
    emitter.instruction("call __elephc_cbvm_strieq_x86_64");                    // method names are case-insensitive too
    emitter.instruction("test rax, rax");                                       // zero means the method names match
    emitter.instruction("jnz __elephc_cbvm_next_x86_64");                       // a different method: keep scanning
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // reload the matched row
    emitter.instruction("mov rax, QWORD PTR [r11 + 16]");                       // load the flags word
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // save the flags for the decision
    emitter.instruction("mov rax, QWORD PTR [r11 + 24]");                       // declaring class cstr
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // save it for the private check
    emitter.instruction("jmp __elephc_cbvm_decide_x86_64");                     // a matching row: decide the reason code
    emitter.label("__elephc_cbvm_next_x86_64");
    emitter.instruction("inc QWORD PTR [rbp - 56]");                            // advance to the next row
    emitter.instruction("jmp __elephc_cbvm_scan_x86_64");                       // continue the scan
    emitter.label("__elephc_cbvm_decide_x86_64");
    emitter.instruction("mov r13, QWORD PTR [rbp - 72]");                       // reload the flags
    emitter.instruction("mov r14, r13");                                        // copy for the visibility mask
    emitter.instruction("and r14, 3");                                          // visibility: 0 public, 1 protected, 2 private
    emitter.instruction("shr r13, 2");                                          // extract the static bit
    emitter.instruction("and r13, 1");                                          // static flag as 0 or 1
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // object-target flag
    emitter.instruction("jne __elephc_cbvm_static_ok_x86_64");                  // an object call skips the static check
    emitter.instruction("test r13, r13");                                       // static flag
    emitter.instruction("jz __elephc_cbvm_ret3_x86_64");                        // instance method named statically
    emitter.label("__elephc_cbvm_static_ok_x86_64");
    emitter.instruction("cmp r14, 2");                                          // is the method private?
    emitter.instruction("jne __elephc_cbvm_protected_x86_64");                  // no: try the protected check
    emitter.instruction("cmp BYTE PTR [rbp - 24], 0");                          // first scope byte
    emitter.instruction("je __elephc_cbvm_ret4_x86_64");                        // empty scope: private is unreachable
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // scope class cstr
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");                       // declaring class cstr
    emitter.instruction("call __elephc_cbvm_strieq_x86_64");                    // private needs the declaring scope
    emitter.instruction("test rax, rax");                                       // zero means the scope is the declaring class
    emitter.instruction("jnz __elephc_cbvm_ret4_x86_64");                       // a foreign scope cannot call a private method
    emitter.instruction("jmp __elephc_cbvm_ret0_x86_64");                       // the declaring scope may call it
    emitter.label("__elephc_cbvm_protected_x86_64");
    emitter.instruction("cmp r14, 1");                                          // is the method protected?
    emitter.instruction("jne __elephc_cbvm_ret0_x86_64");                       // no: the method is public
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // load the scope cstr
    emitter.instruction("cmp BYTE PTR [rax], 0");                               // first scope byte
    emitter.instruction("je __elephc_cbvm_ret5_x86_64");                        // empty scope: protected is unreachable
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // start the ancestor walk at the scope
    emitter.label("__elephc_cbvm_prot_loop_x86_64");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");                       // ancestor cstr
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // target class cstr
    emitter.instruction("call __elephc_cbvm_strieq_x86_64");                    // the target itself grants protected access
    emitter.instruction("test rax, rax");                                       // zero means the target itself grants access
    emitter.instruction("jz __elephc_cbvm_ret0_x86_64");                        // the target itself grants protected access
    abi::emit_symbol_address(emitter, "r10", "_cbmvis_parent_table");
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // parent table base
    abi::emit_symbol_address(emitter, "r10", "_cbmvis_parent_count");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // parent row count
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // bound the parent scan
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // scan the parent table from row zero
    emitter.label("__elephc_cbvm_parent_scan_x86_64");
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // parent row index
    emitter.instruction("cmp r10, QWORD PTR [rbp - 48]");                       // is the parent scan exhausted?
    emitter.instruction("jge __elephc_cbvm_ret5_x86_64");                       // no ancestor matched the target: denied
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // parent table base
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // parent row index for scaling
    emitter.instruction("imul rax, rax, 16");                                   // one parent row is two words
    emitter.instruction("add r11, rax");                                        // address the current parent row
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");                       // ancestor cstr
    emitter.instruction("mov rsi, QWORD PTR [r11]");                            // row class cstr
    emitter.instruction("call __elephc_cbvm_strieq_x86_64");                    // find the row of this ancestor
    emitter.instruction("test rax, rax");                                       // zero means this ancestor owns the row
    emitter.instruction("jnz __elephc_cbvm_parent_next_x86_64");                // not this ancestor: keep scanning
    emitter.instruction("mov rax, QWORD PTR [r11 + 8]");                        // parent cstr
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // walk up to the parent
    emitter.instruction("jmp __elephc_cbvm_prot_loop_x86_64");                  // compare the parent against the target
    emitter.label("__elephc_cbvm_parent_next_x86_64");
    emitter.instruction("inc QWORD PTR [rbp - 56]");                            // advance to the next parent row
    emitter.instruction("jmp __elephc_cbvm_parent_scan_x86_64");                // continue the parent scan
    emitter.label("__elephc_cbvm_ret3_x86_64");
    emitter.instruction("mov eax, 3");                                          // instance method named statically
    emitter.instruction("jmp __elephc_cbvm_done_x86_64");                       // publish the reason code
    emitter.label("__elephc_cbvm_ret4_x86_64");
    emitter.instruction("mov eax, 4");                                          // private method from a foreign scope
    emitter.instruction("jmp __elephc_cbvm_done_x86_64");                       // publish the reason code
    emitter.label("__elephc_cbvm_ret5_x86_64");
    emitter.instruction("mov eax, 5");                                          // protected method from a foreign scope
    emitter.instruction("jmp __elephc_cbvm_done_x86_64");                       // publish the reason code
    emitter.label("__elephc_cbvm_ret0_x86_64");
    emitter.instruction("xor eax, eax");                                        // public or in-scope method: callable
    emitter.instruction("jmp __elephc_cbvm_done_x86_64");                       // publish the reason code
    emitter.label("__elephc_cbvm_missing_x86_64");
    emitter.instruction("mov rax, -1");                                         // the class has no method of this name
    emitter.label("__elephc_cbvm_done_x86_64");
    emitter.instruction("mov rsp, rbp");                                        // release the spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the reason code in rax
}
