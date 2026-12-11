//! Purpose:
//! Emits `__rt_csv_controls`, which validates the `$separator`, `$enclosure`, and `$escape`
//! arguments shared by `str_getcsv()`, `fgetcsv()`, and `fputcsv()` and packs them into one
//! control word.
//!
//! Called from:
//! - `crate::codegen_support::runtime::io::fgetcsv::emit_fgetcsv()`, which owns the CSV runtime family.
//! - The EIR lowering of the three CSV builtins, before their main runtime helper runs.
//!
//! Key details:
//! - The packed word is `separator | enclosure << 8 | escape << 16`, where escape `256`
//!   means PHP's empty escape (RFC 4180 mode): no byte ever compares equal to it.
//! - An invalid control returns a negative code instead of throwing: `-1` separator, `-2`
//!   enclosure, `-3` escape. The call-site lowering raises the `ValueError`, so the error
//!   carries the caller's file and line and names the calling builtin's own argument number.
//! - Validation order matches php-src: separator, then enclosure, then escape.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Escape byte stored in the packed control word when PHP's `$escape` is the empty string.
pub(crate) const CSV_NO_ESCAPE: i64 = 256;

/// Emits `__rt_csv_controls` for the current target.
///
/// AArch64 input: `x1`/`x2` separator, `x3`/`x4` enclosure, `x5`/`x6` escape.
/// x86_64 input: `rsi`/`rdx` separator, `rcx`/`r8` enclosure, `r9`/`r10` escape.
/// Output: `x0` / `rax` = packed control word, or `-1`/`-2`/`-3` for the first invalid control.
pub fn emit_csv_controls(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_csv_controls_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: csv_controls ---");
    emitter.label_global("__rt_csv_controls");

    // -- php-src checks the separator, then the enclosure, then the escape --
    emitter.instruction("mov x0, #-1");                                         // code -1: the separator is invalid
    emitter.instruction("cmp x2, #1");                                          // the separator must be exactly one byte
    emitter.instruction("b.ne __rt_csv_controls_bad");                          // report the separator to the call site
    emitter.instruction("mov x0, #-2");                                         // code -2: the enclosure is invalid
    emitter.instruction("cmp x4, #1");                                          // the enclosure must be exactly one byte
    emitter.instruction("b.ne __rt_csv_controls_bad");                          // report the enclosure to the call site
    emitter.instruction("mov x0, #-3");                                         // code -3: the escape is invalid
    emitter.instruction("cmp x6, #1");                                          // the escape may be empty or one byte
    emitter.instruction("b.hi __rt_csv_controls_bad");                          // report the escape to the call site

    // -- pack separator | enclosure << 8 | escape << 16 --
    emitter.instruction("ldrb w9, [x1]");                                       // load the separator byte
    emitter.instruction("ldrb w10, [x3]");                                      // load the enclosure byte
    emitter.instruction(&format!("mov x11, #{}", CSV_NO_ESCAPE));               // an empty escape disables escaping
    emitter.instruction("cbz x6, __rt_csv_controls_pack");                      // keep the no-escape marker for ""
    emitter.instruction("ldrb w11, [x5]");                                      // load the escape byte
    emitter.label("__rt_csv_controls_pack");
    emitter.instruction("orr x0, x9, x10, lsl #8");                             // combine separator and enclosure
    emitter.instruction("orr x0, x0, x11, lsl #16");                            // add the escape byte or marker
    emitter.label("__rt_csv_controls_bad");
    emitter.instruction("ret");                                                 // return the packed word or the negative error code
}

/// x86_64 variant of [`emit_csv_controls`] using the custom register contract documented there.
fn emit_csv_controls_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: csv_controls ---");
    emitter.label_global("__rt_csv_controls");

    // -- php-src checks the separator, then the enclosure, then the escape --
    emitter.instruction("mov rax, -1");                                         // code -1: the separator is invalid
    emitter.instruction("cmp rdx, 1");                                          // the separator must be exactly one byte
    emitter.instruction("jne __rt_csv_controls_bad_x86");                       // report the separator to the call site
    emitter.instruction("mov rax, -2");                                         // code -2: the enclosure is invalid
    emitter.instruction("cmp r8, 1");                                           // the enclosure must be exactly one byte
    emitter.instruction("jne __rt_csv_controls_bad_x86");                       // report the enclosure to the call site
    emitter.instruction("mov rax, -3");                                         // code -3: the escape is invalid
    emitter.instruction("cmp r10, 1");                                          // the escape may be empty or one byte
    emitter.instruction("ja __rt_csv_controls_bad_x86");                        // report the escape to the call site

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
    emitter.label("__rt_csv_controls_bad_x86");
    emitter.instruction("ret");                                                 // return the packed word or the negative error code
}
