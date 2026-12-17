//! Purpose:
//! Emits the `__rt_get_bool_context_option` runtime helper: boolean-typed
//! sibling of `__rt_get_string_context_option`. Looks up
//! `_stream_context_options[wrapper][option]` and returns the value's PHP
//! truthiness, whatever scalar type the script stored.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `__rt_https_open` for the `ssl.verify_peer`, `ssl.verify_peer_name` and
//!   `ssl.allow_self_signed` options.
//!
//! Key details:
//! - Same two-step hash walk as the string/int variants.
//! - Truthiness follows php's boolean conversion: int/bool by payload, float by
//!   a non-zero bit pattern (both zeros are false), null false, string false
//!   only for "" and "0". Any other tag (array, object) counts as a miss, which
//!   callers treat as "option absent" and so keep the strict default.
//! - On hit, writes 0/1 to `*out_addr` and returns 1; on miss returns 0 and
//!   leaves `*out_addr` untouched so callers can pre-load a default.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// `__rt_get_bool_context_option`:
/// Input:  AArch64 x0 = wrapper_ptr, x1 = wrapper_len,
///                 x2 = opt_ptr, x3 = opt_len, x4 = out_addr.
///         x86_64  rdi = wrapper_ptr, rsi = wrapper_len,
///                 rdx = opt_ptr,     rcx = opt_len, r8 = out_addr.
/// Output: x0/rax = 1 on hit (0/1 written to `*out_addr`), 0 on miss.
pub fn emit_get_bool_context_option(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_get_bool_context_option_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: get_bool_context_option ---");
    emitter.label_global("__rt_get_bool_context_option");

    // Frame (64 bytes): [0]=wrapper_ptr [8]=wrapper_len [16]=opt_ptr
    //                   [24]=opt_len [32]=out_addr [48]=x29 [56]=x30.
    emitter.instruction("sub sp, sp, #64");                                     // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save wrapper_ptr
    emitter.instruction("str x1, [sp, #8]");                                    // save wrapper_len
    emitter.instruction("str x2, [sp, #16]");                                   // save opt_ptr
    emitter.instruction("str x3, [sp, #24]");                                   // save opt_len
    emitter.instruction("str x4, [sp, #32]");                                   // save out_addr

    // -- load the top-level options hash; bail when null --
    elephc_memoir::buffers::stream_context_owners::emit_options_address(emitter, "x9");
    emitter.instruction("ldr x0, [x9]");                                        // top hash pointer (may be null)
    emitter.instruction("cbz x0, __rt_gbco_miss");                              // no options at all means a miss

    // -- hash_get(top, wrapper) -> x1 = sub-hash on hit --
    emitter.instruction("ldr x1, [sp, #0]");                                    // wrapper_ptr
    emitter.instruction("ldr x2, [sp, #8]");                                    // wrapper_len
    emitter.instruction("bl __rt_hash_get");                                    // x0=found, x1=lo, x2=hi, x3=tag
    emitter.instruction("cbz x0, __rt_gbco_miss");                              // wrapper absent means a miss

    // -- hash_get(sub, option) -> x1 = lo, x2 = hi, x3 = tag --
    emitter.instruction("mov x0, x1");                                          // sub-hash becomes the first argument
    emitter.instruction("ldr x1, [sp, #16]");                                   // opt_ptr
    emitter.instruction("ldr x2, [sp, #24]");                                   // opt_len
    emitter.instruction("bl __rt_hash_get");                                    // x0=found, x1=lo, x2=hi, x3=tag
    emitter.instruction("cbz x0, __rt_gbco_miss");                              // option absent means a miss

    // -- convert the stored scalar to its php truthiness in x1 --
    emitter.instruction("cmp x3, #1");                                          // string tag?
    emitter.instruction("b.eq __rt_gbco_string");                               // strings are false only for "" and "0"
    emitter.instruction("cmp x3, #2");                                          // float tag?
    emitter.instruction("b.eq __rt_gbco_float");                                // floats are false for +0.0 and -0.0
    emitter.instruction("cmp x3, #8");                                          // null tag?
    emitter.instruction("b.eq __rt_gbco_false");                                // null is false
    emitter.instruction("cmp x3, #0");                                          // int tag?
    emitter.instruction("b.eq __rt_gbco_word");                                 // ints are true when non-zero
    emitter.instruction("cmp x3, #3");                                          // bool tag?
    emitter.instruction("b.ne __rt_gbco_miss");                                 // arrays and objects count as absent
    emitter.label("__rt_gbco_word");
    emitter.instruction("cmp x1, #0");                                          // payload zero?
    emitter.instruction("cset x1, ne");                                         // truthiness = payload != 0
    emitter.instruction("b __rt_gbco_write");                                   // store the result
    emitter.label("__rt_gbco_float");
    emitter.instruction("lsl x1, x1, #1");                                      // drop the sign bit so -0.0 counts as zero
    emitter.instruction("cmp x1, #0");                                          // remaining bits zero?
    emitter.instruction("cset x1, ne");                                         // truthiness = non-zero float
    emitter.instruction("b __rt_gbco_write");                                   // store the result
    emitter.label("__rt_gbco_string");
    emitter.instruction("cbz x2, __rt_gbco_false");                             // the empty string is false
    emitter.instruction("cmp x2, #1");                                          // exactly one byte long?
    emitter.instruction("b.ne __rt_gbco_true");                                 // longer strings are true
    emitter.instruction("ldrb w9, [x1]");                                       // the single byte
    emitter.instruction("cmp w9, #48");                                         // is it '0'?
    emitter.instruction("b.eq __rt_gbco_false");                                // "0" is false
    emitter.label("__rt_gbco_true");
    emitter.instruction("mov x1, #1");                                          // truthy
    emitter.instruction("b __rt_gbco_write");                                   // store the result
    emitter.label("__rt_gbco_false");
    emitter.instruction("mov x1, #0");                                          // falsy

    emitter.label("__rt_gbco_write");
    emitter.instruction("ldr x9, [sp, #32]");                                   // out_addr
    emitter.instruction("str x1, [x9]");                                        // *out = truthiness
    emitter.instruction("mov x0, #1");                                          // hit
    emitter.instruction("b __rt_gbco_done");                                    // return to the caller

    emitter.label("__rt_gbco_miss");
    emitter.instruction("mov x0, #0");                                          // miss
    emitter.label("__rt_gbco_done");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the Linux x86_64 variant of `__rt_get_bool_context_option`.
fn emit_get_bool_context_option_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: get_bool_context_option ---");
    emitter.label_global("__rt_get_bool_context_option");

    // rbp-relative frame: [-8]=wrapper_ptr [-16]=wrapper_len [-24]=opt_ptr
    //                     [-32]=opt_len [-40]=out_addr.
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // allocate the helper frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save wrapper_ptr
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save wrapper_len
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save opt_ptr
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save opt_len
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save out_addr

    // -- load the top-level options hash --
    elephc_memoir::buffers::stream_context_owners::emit_load_options(emitter, "rdi"); // top hash pointer (may be null)
    emitter.instruction("test rdi, rdi");                                       // any options at all?
    emitter.instruction("jz __rt_gbco_miss_x86");                               // no options means a miss

    // -- hash_get(top, wrapper) --
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // wrapper_ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // wrapper_len
    emitter.instruction("call __rt_hash_get");                                  // rax=found, rdi=sub-hash
    emitter.instruction("test rax, rax");                                       // wrapper present?
    emitter.instruction("jz __rt_gbco_miss_x86");                               // wrapper absent means a miss

    // -- hash_get(sub, option): sub-hash already in rdi --
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // opt_ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // opt_len
    emitter.instruction("call __rt_hash_get");                                  // rax=found, rdi=lo, rsi=hi, rcx=tag
    emitter.instruction("test rax, rax");                                       // option present?
    emitter.instruction("jz __rt_gbco_miss_x86");                               // option absent means a miss

    // -- convert the stored scalar to its php truthiness in rdi --
    emitter.instruction("cmp rcx, 1");                                          // string tag?
    emitter.instruction("je __rt_gbco_string_x86");                             // strings are false only for "" and "0"
    emitter.instruction("cmp rcx, 2");                                          // float tag?
    emitter.instruction("je __rt_gbco_float_x86");                              // floats are false for +0.0 and -0.0
    emitter.instruction("cmp rcx, 8");                                          // null tag?
    emitter.instruction("je __rt_gbco_false_x86");                              // null is false
    emitter.instruction("cmp rcx, 0");                                          // int tag?
    emitter.instruction("je __rt_gbco_word_x86");                               // ints are true when non-zero
    emitter.instruction("cmp rcx, 3");                                          // bool tag?
    emitter.instruction("jne __rt_gbco_miss_x86");                              // arrays and objects count as absent
    emitter.label("__rt_gbco_word_x86");
    emitter.instruction("xor eax, eax");                                        // clear the result register
    emitter.instruction("test rdi, rdi");                                       // payload zero?
    emitter.instruction("setne al");                                            // truthiness = payload != 0
    emitter.instruction("jmp __rt_gbco_write_x86");                             // store the result
    emitter.label("__rt_gbco_float_x86");
    emitter.instruction("shl rdi, 1");                                          // drop the sign bit so -0.0 counts as zero
    emitter.instruction("xor eax, eax");                                        // clear the result register
    emitter.instruction("test rdi, rdi");                                       // remaining bits zero?
    emitter.instruction("setne al");                                            // truthiness = non-zero float
    emitter.instruction("jmp __rt_gbco_write_x86");                             // store the result
    emitter.label("__rt_gbco_string_x86");
    emitter.instruction("test rsi, rsi");                                       // empty string?
    emitter.instruction("jz __rt_gbco_false_x86");                              // the empty string is false
    emitter.instruction("cmp rsi, 1");                                          // exactly one byte long?
    emitter.instruction("jne __rt_gbco_true_x86");                              // longer strings are true
    emitter.instruction("movzx ecx, BYTE PTR [rdi]");                           // the single byte
    emitter.instruction("cmp cl, 48");                                          // is it '0'?
    emitter.instruction("je __rt_gbco_false_x86");                              // "0" is false
    emitter.label("__rt_gbco_true_x86");
    emitter.instruction("mov eax, 1");                                          // truthy
    emitter.instruction("jmp __rt_gbco_write_x86");                             // store the result
    emitter.label("__rt_gbco_false_x86");
    emitter.instruction("xor eax, eax");                                        // falsy

    emitter.label("__rt_gbco_write_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // out_addr
    emitter.instruction("mov QWORD PTR [r10], rax");                            // *out = truthiness
    emitter.instruction("mov eax, 1");                                          // hit
    emitter.instruction("jmp __rt_gbco_done_x86");                              // return to the caller

    emitter.label("__rt_gbco_miss_x86");
    emitter.instruction("xor eax, eax");                                        // miss
    emitter.label("__rt_gbco_done_x86");
    emitter.instruction("add rsp, 48");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
}
