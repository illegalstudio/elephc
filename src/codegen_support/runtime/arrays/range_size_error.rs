//! Purpose:
//! Emits the runtime helpers that build and throw `range()`'s oversized-range `ValueError`:
//! `__rt_range_size_value_error` (integer form) and `__rt_range_size_value_error_float`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `arrays::range::emit_range()`.
//! - Generated code: the static `range()` size guard and `__rt_range_mixed` branch here.
//!
//! Key details:
//! - php-src has two wordings (`RANGE_CHECK_LONG_INIT_ARRAY` / `RANGE_CHECK_DOUBLE_INIT_ARRAY`).
//!   Both name the endpoints smallest-first and `abs($step)`, but they count differently: the
//!   integer form reports `span / step` against `HT_MAX_SIZE - 1` with unsigned arithmetic, the
//!   float form reports `span / step + 1` against `HT_MAX_SIZE`, without rounding the quotient.
//! - The whole message is formatted by one `snprintf` into a stack buffer and then persisted, so
//!   there is no intermediate heap string to release.
//! - Variadic arguments are staged both in registers (AAPCS64) and on the stack (Apple ARM64).

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::exceptions::static_throw::emit_throw_dynamic_message_exception;

/// Bytes reserved for the formatted message. The longest one is a float form whose excess has
/// 309 integral digits (a denormal-sized step), which stays below 490 bytes.
const MESSAGE_BUFFER_BYTES: usize = 512;

/// Emits both oversized-range throw helpers for the current target.
///
/// Integer form input: low, high, `|step|` as int64 in the first three argument registers.
/// Float form input: low, high as int64 and the bits of the double `|step|` in the same
/// registers. Neither helper returns.
pub(super) fn emit_range_size_value_errors(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_int_form_aarch64(emitter);
            emit_float_form_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_int_form_x86_64(emitter);
            emit_float_form_x86_64(emitter);
        }
    }
}

/// Emits the AArch64 integer form: `x0` = low, `x1` = high, `x2` = `|step|`.
fn emit_int_form_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: range_size_value_error ---");
    emitter.label_global("__rt_range_size_value_error");
    emit_frame_open_aarch64(emitter);
    // -- stage excess, start, end, step, calculated size as the variadic arguments --
    emitter.instruction("sub x9, x1, x0");                                      // span = high - low as an unsigned width
    emitter.instruction("udiv x7, x9, x2");                                     // calculated size = span / |step|
    emitter.instruction("movz x9, #0xffff");                                    // low halfword of HT_MAX_SIZE - 1 = 2^30 - 1
    emitter.instruction("movk x9, #0x3fff, lsl #16");                           // x9 = 1073741823, php-src's refusal threshold
    emitter.instruction("sub x3, x7, x9");                                      // excess = calculated size - (HT_MAX_SIZE - 1)
    emitter.instruction("mov x4, x0");                                          // start = the smaller endpoint
    emitter.instruction("mov x5, x1");                                          // end = the larger endpoint
    emitter.instruction("mov x6, x2");                                          // step = its magnitude
    emitter.instruction("stp x3, x4, [sp, #0]");                                // Apple ARM64 variadic slots: excess and start
    emitter.instruction("stp x5, x6, [sp, #16]");                               // Apple ARM64 variadic slots: end and step
    emitter.instruction("str x7, [sp, #32]");                                   // Apple ARM64 variadic slot: calculated size
    emit_format_and_throw_aarch64(emitter, "_range_size_int_fmt");
}

/// Emits the AArch64 float form: `x0` = low, `x1` = high, `x2` = bits of the double `|step|`.
fn emit_float_form_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: range_size_value_error_float ---");
    emitter.label_global("__rt_range_size_value_error_float");
    emit_frame_open_aarch64(emitter);
    // -- stage excess, start, end, step as the variadic arguments --
    emitter.instruction("scvtf d1, x0");                                        // start = the smaller endpoint as a double
    emitter.instruction("scvtf d2, x1");                                        // end = the larger endpoint as a double
    emitter.instruction("fmov d3, x2");                                         // step = its magnitude
    emitter.instruction("fsub d0, d2, d1");                                     // span = end - start
    emitter.instruction("fdiv d0, d0, d3");                                     // unrounded step count, like php-src
    emitter.instruction("fmov d4, #1.0");                                       // the inclusive first element
    emitter.instruction("fadd d0, d0, d4");                                     // calculated size = span / step + 1
    emitter.instruction("movz x9, #0x41d0, lsl #48");                           // HT_MAX_SIZE = 2^30 as IEEE-754 bits
    emitter.instruction("fmov d4, x9");                                         // move the maximum size into an FP register
    emitter.instruction("fsub d0, d0, d4");                                     // excess = calculated size - HT_MAX_SIZE
    emitter.instruction("stp d0, d1, [sp, #0]");                                // Apple ARM64 variadic slots: excess and start
    emitter.instruction("stp d2, d3, [sp, #16]");                               // Apple ARM64 variadic slots: end and step
    emit_format_and_throw_aarch64(emitter, "_range_size_float_fmt");
}

/// Opens the AArch64 helper frame: 48 bytes of variadic slots, the message buffer, then the
/// saved frame pointer and link register.
fn emit_frame_open_aarch64(emitter: &mut Emitter) {
    let saved = 48 + MESSAGE_BUFFER_BYTES;
    emitter.instruction(&format!("sub sp, sp, #{}", saved + 16));               // reserve variadic slots, message buffer, and saved registers
    emitter.instruction(&format!("add x9, sp, #{}", saved));                    // address the saved-register area, past stp's reach
    emitter.instruction("stp x29, x30, [x9]");                                  // save frame pointer and return address
    emitter.instruction("mov x29, x9");                                         // establish the helper frame pointer
}

/// Formats the staged variadic arguments through `format_symbol`, persists the text, closes the
/// frame, and throws it as a `ValueError`. Control never returns.
fn emit_format_and_throw_aarch64(emitter: &mut Emitter, format_symbol: &str) {
    emitter.instruction("add x0, sp, #48");                                     // snprintf destination = stack message buffer
    emitter.instruction(&format!("mov x1, #{}", MESSAGE_BUFFER_BYTES));         // bound the message buffer
    abi::emit_symbol_address(emitter, "x2", format_symbol);
    emitter.bl_c("snprintf");                                                   // render php-src's exact wording
    emitter.instruction("sxtw x2, w0");                                         // message length from snprintf's signed 32-bit count
    emitter.instruction("add x1, sp, #48");                                     // message pointer = stack buffer
    emitter.instruction("bl __rt_str_persist");                                 // x1/x2 = heap copy the exception will own
    emitter.instruction("mov x9, x29");                                         // address the saved-register area
    emitter.instruction("ldp x29, x30, [x9]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, x9, #16");                                     // release the helper frame
    emit_throw_dynamic_message_exception(emitter, "_spl_value_error_class_id");
}

/// Emits the x86_64 integer form: `rdi` = low, `rsi` = high, `rdx` = `|step|`.
fn emit_int_form_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: range_size_value_error ---");
    emitter.label_global("__rt_range_size_value_error");
    emit_frame_open_x86_64(emitter);
    // -- stage excess, start, end in registers; step and calculated size spill to the stack --
    emitter.instruction("mov r8, rdi");                                         // start = the smaller endpoint
    emitter.instruction("mov r9, rsi");                                         // end = the larger endpoint
    emitter.instruction("mov r10, rdx");                                        // preserve |step| across the divide
    emitter.instruction("mov rax, rsi");                                        // stage the larger endpoint
    emitter.instruction("sub rax, rdi");                                        // span = high - low as an unsigned width
    emitter.instruction("xor edx, edx");                                        // clear the dividend high word
    emitter.instruction("div r10");                                             // rax = calculated size = span / |step|
    emitter.instruction("mov QWORD PTR [rsp], r10");                            // seventh argument: the step magnitude
    emitter.instruction("mov QWORD PTR [rsp + 8], rax");                        // eighth argument: the calculated size
    emitter.instruction("lea rcx, [rax - 0x3fffffff]");                         // excess = calculated size - (HT_MAX_SIZE - 1)
    emitter.instruction("xor eax, eax");                                        // SysV variadic ABI: no SIMD register is live
    emit_format_and_throw_x86_64(emitter, "_range_size_int_fmt");
}

/// Emits the x86_64 float form: `rdi` = low, `rsi` = high, `rdx` = bits of the double `|step|`.
fn emit_float_form_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: range_size_value_error_float ---");
    emitter.label_global("__rt_range_size_value_error_float");
    emit_frame_open_x86_64(emitter);
    // -- stage excess, start, end, step as the variadic arguments --
    emitter.instruction("cvtsi2sd xmm1, rdi");                                  // start = the smaller endpoint as a double
    emitter.instruction("cvtsi2sd xmm2, rsi");                                  // end = the larger endpoint as a double
    emitter.instruction("movq xmm3, rdx");                                      // step = its magnitude
    emitter.instruction("movapd xmm0, xmm2");                                   // stage the larger endpoint
    emitter.instruction("subsd xmm0, xmm1");                                    // span = end - start
    emitter.instruction("divsd xmm0, xmm3");                                    // unrounded step count, like php-src
    emitter.instruction("mov rax, 0x3ff0000000000000");                         // 1.0 as IEEE-754 bits
    emitter.instruction("movq xmm4, rax");                                      // the inclusive first element
    emitter.instruction("addsd xmm0, xmm4");                                    // calculated size = span / step + 1
    emitter.instruction("mov rax, 0x41d0000000000000");                         // HT_MAX_SIZE = 2^30 as IEEE-754 bits
    emitter.instruction("movq xmm4, rax");                                      // move the maximum size into an XMM register
    emitter.instruction("subsd xmm0, xmm4");                                    // excess = calculated size - HT_MAX_SIZE
    emitter.instruction("mov eax, 4");                                          // SysV variadic ABI: four SIMD registers are live
    emit_format_and_throw_x86_64(emitter, "_range_size_float_fmt");
}

/// Opens the x86_64 helper frame: 16 bytes of outgoing stack arguments below the message buffer.
/// Both helpers are entered like a called function, so the frame keeps calls 16-byte aligned.
fn emit_frame_open_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction(&format!("sub rsp, {}", 16 + MESSAGE_BUFFER_BYTES));    // reserve stack arguments and the message buffer
}

/// Formats the staged variadic arguments through `format_symbol`, persists the text, closes the
/// frame, and throws it as a `ValueError`. `al` must already hold the live SIMD register count.
fn emit_format_and_throw_x86_64(emitter: &mut Emitter, format_symbol: &str) {
    emitter.instruction("lea rdi, [rsp + 16]");                                 // snprintf destination = stack message buffer
    emitter.instruction(&format!("mov esi, {}", MESSAGE_BUFFER_BYTES));         // bound the message buffer
    abi::emit_symbol_address(emitter, "rdx", format_symbol);
    emitter.bl_c("snprintf");                                                   // render php-src's exact wording
    emitter.instruction("movsxd rdx, eax");                                     // message length from snprintf's signed 32-bit count
    emitter.instruction("lea rax, [rsp + 16]");                                 // message pointer = stack buffer
    emitter.instruction("call __rt_str_persist");                               // rax/rdx = heap copy the exception will own
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_dynamic_message_exception(emitter, "_spl_value_error_class_id");
}
