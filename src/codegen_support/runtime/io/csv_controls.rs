//! Purpose:
//! Emits `__rt_csv_controls`, which validates the `$separator`, `$enclosure`, and `$escape`
//! arguments shared by `str_getcsv()`, `fgetcsv()`, and `fputcsv()` and packs them into one
//! control word, plus `__rt_csv_throw_value_error`, the shared `ValueError` raiser.
//!
//! Called from:
//! - `crate::codegen_support::runtime::io::fgetcsv::emit_fgetcsv()`, which owns the CSV runtime family.
//! - The EIR lowering of the three CSV builtins, before their main runtime helper runs.
//!
//! Key details:
//! - The packed word is `separator | enclosure << 8 | escape << 16`, where escape `256`
//!   means PHP's empty escape (RFC 4180 mode): no byte ever compares equal to it.
//! - The selector (`0` str_getcsv, `1` fgetcsv, `2` fputcsv) picks the php-src message, whose
//!   argument numbers differ per builtin; the texts live in `CSV_VALUE_ERROR_MESSAGES`.
//! - Validation order matches php-src: separator, then enclosure, then escape.

use crate::codegen_support::abi;
use crate::codegen_support::runtime::data::CSV_VALUE_ERROR_MESSAGES;
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Escape byte stored in the packed control word when PHP's `$escape` is the empty string.
pub(crate) const CSV_NO_ESCAPE: i64 = 256;

/// Returns the byte length of one CSV `ValueError` message by its data symbol.
pub(crate) fn csv_message_len(symbol: &str) -> usize {
    CSV_VALUE_ERROR_MESSAGES
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, message)| message.len())
        .expect("CSV ValueError message symbol must be declared")
}

/// Emits `__rt_csv_controls` and `__rt_csv_throw_value_error` for the current target.
///
/// AArch64 input: `x0` = selector, `x1`/`x2` separator, `x3`/`x4` enclosure, `x5`/`x6` escape.
/// x86_64 input: `rdi` = selector, `rsi`/`rdx` separator, `rcx`/`r8` enclosure, `r9`/`r10` escape.
/// Output: `x0` / `rax` = packed control word. Invalid controls throw and never return.
pub fn emit_csv_controls(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_csv_controls_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: csv_controls ---");
    emitter.label_global("__rt_csv_controls");

    // -- php-src checks the separator, then the enclosure, then the escape --
    emitter.instruction("cmp x2, #1");                                          // the separator must be exactly one byte
    emitter.instruction("b.ne __rt_csv_controls_bad_sep");                      // report the separator ValueError
    emitter.instruction("cmp x4, #1");                                          // the enclosure must be exactly one byte
    emitter.instruction("b.ne __rt_csv_controls_bad_enc");                      // report the enclosure ValueError
    emitter.instruction("cmp x6, #1");                                          // the escape may be empty or one byte
    emitter.instruction("b.hi __rt_csv_controls_bad_esc");                      // report the escape ValueError

    // -- pack separator | enclosure << 8 | escape << 16 --
    emitter.instruction("ldrb w9, [x1]");                                       // load the separator byte
    emitter.instruction("ldrb w10, [x3]");                                      // load the enclosure byte
    emitter.instruction(&format!("mov x11, #{}", CSV_NO_ESCAPE));               // an empty escape disables escaping
    emitter.instruction("cbz x6, __rt_csv_controls_pack");                      // keep the no-escape marker for ""
    emitter.instruction("ldrb w11, [x5]");                                      // load the escape byte
    emitter.label("__rt_csv_controls_pack");
    emitter.instruction("orr x0, x9, x10, lsl #8");                             // combine separator and enclosure
    emitter.instruction("orr x0, x0, x11, lsl #16");                            // add the escape byte or marker
    emitter.instruction("ret");                                                 // return the packed control word

    // -- invalid control: x9 = control index, x0 = builtin selector --
    emitter.label("__rt_csv_controls_bad_sep");
    emitter.instruction("mov x9, #0");                                          // the separator is control 0
    emitter.instruction("b __rt_csv_controls_select");                          // pick the message for this builtin
    emitter.label("__rt_csv_controls_bad_enc");
    emitter.instruction("mov x9, #1");                                          // the enclosure is control 1
    emitter.instruction("b __rt_csv_controls_select");                          // pick the message for this builtin
    emitter.label("__rt_csv_controls_bad_esc");
    emitter.instruction("mov x9, #2");                                          // the escape is control 2
    emitter.label("__rt_csv_controls_select");
    for selector in 0..3 {
        emitter.instruction(&format!("cmp x0, #{}", selector));                 // is this the builtin selector?
        emitter.instruction(&format!("b.eq __rt_csv_controls_sel{}", selector)); // dispatch on the builtin selector
    }
    emitter.instruction("b __rt_csv_controls_sel0");                            // unknown selectors fall back to str_getcsv
    for selector in 0..3 {
        emitter.label(&format!("__rt_csv_controls_sel{}", selector));
        for control in 0..3 {
            emitter.instruction(&format!("cmp x9, #{}", control));              // is this the failing control?
            emitter.instruction(&format!("b.eq __rt_csv_controls_msg{}{}", selector, control)); // raise its message
        }
    }
    for selector in 0..3 {
        for control in 0..3 {
            let symbol = format!("_csv_value_error_{}_{}", selector, control);
            emitter.label(&format!("__rt_csv_controls_msg{}{}", selector, control));
            abi::emit_symbol_address(emitter, "x0", &symbol);
            emitter.instruction(&format!("mov x1, #{}", csv_message_len(&symbol))); // message length
            emitter.instruction("b __rt_csv_throw_value_error");                // raise the ValueError
        }
    }

    emit_throw_aarch64(emitter);
}

/// Emits the AArch64 `__rt_csv_throw_value_error` (x0 = message ptr, x1 = message len).
///
/// Builds the standard Throwable payload with a static message and enters the unwinder.
fn emit_throw_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_csv_throw_value_error");
    emitter.instruction("sub sp, sp, #32");                                     // reserve message spills and frame linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the throw-helper frame
    emitter.instruction("stp x0, x1, [sp, #0]");                                // keep the message across the allocation
    emitter.instruction("mov x0, #56");                                         // request the Throwable payload size
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the ValueError payload
    emitter.instruction("mov x9, #6");                                          // heap kind 6 = object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp the allocation as an object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the object to its PHP handle
    abi::emit_symbol_address(emitter, "x9", "_spl_value_error_class_id");
    emitter.instruction("ldr x9, [x9]");                                        // load ValueError's runtime class id
    emitter.instruction("str x9, [x0]");                                        // store the class id in the header
    emitter.instruction("ldp x10, x11, [sp, #0]");                              // reload the static message
    emitter.instruction("stp x10, x11, [x0, #8]");                              // store message pointer and length
    emitter.instruction("str xzr, [x0, #24]");                                  // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(emitter, "x0");
    emitter.instruction("str xzr, [x0, #40]");                                  // previous defaults to null
    abi::emit_symbol_address(emitter, "x9", "_exc_value");
    emitter.instruction("str x0, [x9]");                                        // publish the active exception
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame
    emitter.instruction("add sp, sp, #32");                                     // release the throw-helper frame
    emitter.instruction("b __rt_throw_current");                                // enter the exception unwinder
}

/// x86_64 variant of [`emit_csv_controls`] using the custom register contract documented there.
fn emit_csv_controls_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: csv_controls ---");
    emitter.label_global("__rt_csv_controls");

    // -- php-src checks the separator, then the enclosure, then the escape --
    emitter.instruction("cmp rdx, 1");                                          // the separator must be exactly one byte
    emitter.instruction("jne __rt_csv_controls_bad_sep_x86");                   // report the separator ValueError
    emitter.instruction("cmp r8, 1");                                           // the enclosure must be exactly one byte
    emitter.instruction("jne __rt_csv_controls_bad_enc_x86");                   // report the enclosure ValueError
    emitter.instruction("cmp r10, 1");                                          // the escape may be empty or one byte
    emitter.instruction("ja __rt_csv_controls_bad_esc_x86");                    // report the escape ValueError

    // -- pack separator | enclosure << 8 | escape << 16 --
    emitter.instruction("movzx eax, BYTE PTR [rsi]");                           // load the separator byte
    emitter.instruction("movzx r11d, BYTE PTR [rcx]");                          // load the enclosure byte
    emitter.instruction("shl r11, 8");                                          // move the enclosure into bits 8..15
    emitter.instruction("or rax, r11");                                         // combine separator and enclosure
    emitter.instruction(&format!("mov r11d, {}", CSV_NO_ESCAPE));               // an empty escape disables escaping
    emitter.instruction("test r10, r10");                                       // is the escape empty?
    emitter.instruction("jz __rt_csv_controls_pack_x86");                       // keep the no-escape marker for ""
    emitter.instruction("movzx r11d, BYTE PTR [r9]");                           // load the escape byte
    emitter.label("__rt_csv_controls_pack_x86");
    emitter.instruction("shl r11, 16");                                         // move the escape into bits 16..24
    emitter.instruction("or rax, r11");                                         // add the escape byte or marker
    emitter.instruction("ret");                                                 // return the packed control word

    // -- invalid control: eax = control index, rdi = builtin selector --
    emitter.label("__rt_csv_controls_bad_sep_x86");
    emitter.instruction("xor eax, eax");                                        // the separator is control 0
    emitter.instruction("jmp __rt_csv_controls_select_x86");                    // pick the message for this builtin
    emitter.label("__rt_csv_controls_bad_enc_x86");
    emitter.instruction("mov eax, 1");                                          // the enclosure is control 1
    emitter.instruction("jmp __rt_csv_controls_select_x86");                    // pick the message for this builtin
    emitter.label("__rt_csv_controls_bad_esc_x86");
    emitter.instruction("mov eax, 2");                                          // the escape is control 2
    emitter.label("__rt_csv_controls_select_x86");
    for selector in 0..3 {
        emitter.instruction(&format!("cmp rdi, {}", selector));                 // is this the builtin selector?
        emitter.instruction(&format!("je __rt_csv_controls_sel{}_x86", selector)); // dispatch on the builtin selector
    }
    emitter.instruction("jmp __rt_csv_controls_sel0_x86");                      // unknown selectors fall back to str_getcsv
    for selector in 0..3 {
        emitter.label(&format!("__rt_csv_controls_sel{}_x86", selector));
        for control in 0..3 {
            emitter.instruction(&format!("cmp eax, {}", control));              // is this the failing control?
            emitter.instruction(&format!("je __rt_csv_controls_msg{}{}_x86", selector, control)); // raise its message
        }
    }
    for selector in 0..3 {
        for control in 0..3 {
            let symbol = format!("_csv_value_error_{}_{}", selector, control);
            emitter.label(&format!("__rt_csv_controls_msg{}{}_x86", selector, control));
            abi::emit_symbol_address(emitter, "rax", &symbol);
            emitter.instruction(&format!("mov edx, {}", csv_message_len(&symbol))); // message length
            emitter.instruction("jmp __rt_csv_throw_value_error");              // raise the ValueError
        }
    }

    emit_throw_x86_64(emitter);
}

/// Emits the x86_64 `__rt_csv_throw_value_error` (rax = message ptr, rdx = message len).
///
/// Entered by `jmp` with the caller's call-entry stack, so one `push rbp` plus a 16-byte
/// frame keeps the nested allocation call aligned.
fn emit_throw_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_csv_throw_value_error");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the throw-helper frame
    emitter.instruction("sub rsp, 16");                                         // reserve aligned message spills
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the message pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the message length
    emitter.instruction("mov rax, 56");                                         // request the Throwable payload size
    emitter.instruction("call __rt_heap_alloc");                                // allocate the ValueError payload
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // object kind word
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the allocation as an object
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the object to its PHP handle
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_value_error_class_id", 0);
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store the class id in the header
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the message pointer
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // store the message pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the message length
    emitter.instruction("mov QWORD PTR [rax + 16], r10");                       // store the message length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(emitter, "rax");
    emitter.instruction("mov QWORD PTR [rax + 40], 0");                         // previous defaults to null
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);
    emitter.instruction("mov rsp, rbp");                                        // release the throw-helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_throw_current");                              // enter the exception unwinder
}
