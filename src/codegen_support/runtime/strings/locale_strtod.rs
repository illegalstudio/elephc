//! Purpose:
//! Emits `__rt_locale_strtod`, a locale-independent wrapper around libc `strtod`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::strings::str_to_number`,
//!   `str_to_int`, `numeric_value`, `str_smart_cmp`, `str_inc_dec`, `json_ftoa`,
//!   and the unserialize decoders.
//!
//! Key details:
//! - PHP numeric strings always spell the decimal point as `.`, but libc `strtod`
//!   follows `LC_NUMERIC`; after `setlocale(LC_ALL, "de_DE")` it would read `1234.56`
//!   as `1234`.
//! - The wrapper parses through `strtod_l` with a process-wide `"C"` locale, so it
//!   never rewrites the caller's buffer and keeps the caller's read-only strings valid.
//! - The locale handle is created lazily and kept for the process lifetime; races can
//!   at worst create and leak one redundant handle.
//! - The input pointer and optional end pointer survive the `newlocale` call in the
//!   helper's frame, so callers keep libc's end-pointer contract.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::{Arch, Platform};

/// Emits the `__rt_locale_strtod` wrapper for the active target.
///
/// # Input
/// - ARM64: `x0` = NUL-terminated numeric spelling, `x1` = optional end pointer.
/// - x86_64: `rdi` = NUL-terminated numeric spelling, `rsi` = optional end pointer.
///
/// # Output
/// - ARM64: `d0` = parsed value, `x1` = libc end pointer.
/// - x86_64: `xmm0` = parsed value, `rsi` = libc end pointer.
pub fn emit_locale_strtod(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_locale_strtod_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: locale_strtod (PHP numeric spellings ignore LC_NUMERIC) ---");
    emitter.label_global("__rt_locale_strtod");
    emitter.instruction("sub sp, sp, #32");                                     // reserve slots for the input and end pointers
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish a stable helper frame
    emitter.instruction("str x0, [sp, #0]");                                    // keep the caller's numeric spelling
    emitter.instruction("str x1, [sp, #8]");                                    // keep the caller's end-pointer slot
    abi::emit_load_symbol_to_reg(emitter, "x9", "_elephc_c_locale", 0);
    emitter.instruction("cbnz x9, __rt_locale_strtod_have_locale");             // reuse the process-wide C locale once it exists
    abi::emit_load_int_immediate(emitter, "x0", numeric_mask(emitter.target.platform));
    abi::emit_symbol_address(emitter, "x1", "_elephc_c_locale_name");
    abi::emit_load_int_immediate(emitter, "x2", 0);
    emitter.bl_c("newlocale");                                                  // create the numeric-only C locale
    abi::emit_store_reg_to_symbol(emitter, "x0", "_elephc_c_locale", 0);
    emitter.instruction("mov x9, x0");                                          // publish the new handle to the parse path
    emitter.label("__rt_locale_strtod_have_locale");
    emitter.instruction("cbz x9, __rt_locale_strtod_fallback");                 // defensive: parse with the process locale if allocation failed
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the numeric spelling
    emitter.instruction("ldr x1, [sp, #8]");                                    // restore the caller's end-pointer slot
    emitter.instruction("mov x2, x9");                                          // pass the C locale to strtod_l
    emitter.bl_c("strtod_l");                                                   // parse without consulting LC_NUMERIC
    emitter.instruction("b __rt_locale_strtod_done");                           // return the parsed value and libc's end pointer
    emitter.label("__rt_locale_strtod_fallback");
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the numeric spelling
    emitter.instruction("ldr x1, [sp, #8]");                                    // restore the caller's end-pointer slot
    emitter.bl_c("strtod");                                                     // last-resort parse through the process locale
    emitter.label("__rt_locale_strtod_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the parsed double
}

/// Returns the target's `LC_NUMERIC_MASK` value for `newlocale`.
///
/// Darwin numbers its locale categories from `LC_CTYPE = 0` to `LC_NUMERIC = 4`;
/// glibc starts at `LC_CTYPE = 0` with `LC_NUMERIC = 1`.
fn numeric_mask(platform: Platform) -> i64 {
    match platform {
        Platform::MacOS => 1 << 4,
        Platform::Linux => 1 << 1,
        Platform::Windows => 1 << 1,
    }
}

/// Emits the x86_64 Linux variant of `__rt_locale_strtod`.
fn emit_locale_strtod_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: locale_strtod (PHP numeric spellings ignore LC_NUMERIC) ---");
    emitter.label_global("__rt_locale_strtod");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame
    emitter.instruction("sub rsp, 32");                                         // reserve slots for the input and end pointers
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the caller's numeric spelling
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the caller's end-pointer slot
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_c_locale", 0);
    emitter.instruction("test r9, r9");                                         // has the process-wide C locale been created?
    emitter.instruction("jnz __rt_locale_strtod_have_locale_x");                // reuse it for every later conversion
    abi::emit_load_int_immediate(emitter, "rdi", numeric_mask(emitter.target.platform));
    abi::emit_symbol_address(emitter, "rsi", "_elephc_c_locale_name");
    abi::emit_load_int_immediate(emitter, "rdx", 0);
    emitter.bl_c("newlocale");                                                  // create the numeric-only C locale
    abi::emit_store_reg_to_symbol(emitter, "rax", "_elephc_c_locale", 0);
    emitter.instruction("mov r9, rax");                                         // publish the new handle to the parse path
    emitter.label("__rt_locale_strtod_have_locale_x");
    emitter.instruction("test r9, r9");                                         // did locale creation succeed?
    emitter.instruction("jz __rt_locale_strtod_fallback_x");                    // defensive fallback for an allocation failure
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // restore the numeric spelling
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // restore the caller's end-pointer slot
    emitter.instruction("mov rdx, r9");                                         // pass the C locale to strtod_l
    emitter.bl_c("strtod_l");                                                   // parse without consulting LC_NUMERIC
    emitter.instruction("jmp __rt_locale_strtod_done_x");                       // return the parsed value and libc's end pointer
    emitter.label("__rt_locale_strtod_fallback_x");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // restore the numeric spelling
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // restore the caller's end-pointer slot
    emitter.bl_c("strtod");                                                     // last-resort parse through the process locale
    emitter.label("__rt_locale_strtod_done_x");
    emitter.instruction("leave");                                               // release the helper frame and restore rbp
    emitter.instruction("ret");                                                 // return the parsed double
}

/// Emits `__rt_normalize_decimal_point`, which rewrites a NUL-terminated float spelling
/// to use PHP's `.` regardless of `LC_NUMERIC`.
///
/// # Input
/// - ARM64: `x0` = writable NUL-terminated spelling.
/// - x86_64: `rdi` = writable NUL-terminated spelling.
///
/// # Output
/// - The spelling is modified in place; every register except the callee-saved set is
///   caller-clobbered.
pub fn emit_normalize_decimal_point(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_normalize_decimal_point_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: normalize_decimal_point (PHP float spelling ignores LC_NUMERIC) ---");
    emitter.label_global("__rt_normalize_decimal_point");
    emitter.instruction("sub sp, sp, #32");                                     // reserve a slot for the spelling pointer
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish a stable helper frame
    emitter.instruction("str x0, [sp, #0]");                                    // keep the writable spelling
    emitter.bl_c("localeconv");                                                // inspect the process decimal separator
    emitter.instruction("ldr x9, [x0]");                                        // lconv.decimal_point
    emitter.instruction("ldrb w10, [x9]");                                      // first separator byte
    emitter.instruction("cmp w10, #46");                                        // already PHP's '.'?
    emitter.instruction("b.eq __rt_normalize_decimal_point_done");              // yes: nothing to rewrite
    emitter.instruction("ldrb w11, [x9, #1]");                                  // is the separator multi-byte?
    emitter.instruction("cbnz w11, __rt_normalize_decimal_point_done");         // yes: no room to expand it in place
    emitter.instruction("ldr x12, [sp, #0]");                                   // scan the spelling for the locale separator
    emitter.label("__rt_normalize_decimal_point_scan");
    emitter.instruction("ldrb w11, [x12]");                                     // next spelling byte
    emitter.instruction("cbz w11, __rt_normalize_decimal_point_done");          // end of the spelling
    emitter.instruction("cmp w11, w10");                                        // is this the locale decimal separator?
    emitter.instruction("b.eq __rt_normalize_decimal_point_replace");           // yes: substitute PHP's '.'
    emitter.instruction("add x12, x12, #1");                                    // advance to the next byte
    emitter.instruction("b __rt_normalize_decimal_point_scan");                 // keep scanning
    emitter.label("__rt_normalize_decimal_point_replace");
    emitter.instruction("mov w11, #46");                                        // ASCII '.'
    emitter.instruction("strb w11, [x12]");                                     // write PHP's decimal point in place
    emitter.label("__rt_normalize_decimal_point_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the formatter
}

/// Emits the x86_64 variant of `__rt_normalize_decimal_point`.
fn emit_normalize_decimal_point_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: normalize_decimal_point (PHP float spelling ignores LC_NUMERIC) ---");
    emitter.label_global("__rt_normalize_decimal_point");
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable helper frame
    emitter.instruction("sub rsp, 16");                                         // reserve a slot for the spelling pointer
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the writable spelling
    emitter.instruction("call localeconv");                                     // inspect the process decimal separator
    emitter.instruction("mov r9, QWORD PTR [rax]");                             // lconv.decimal_point
    emitter.instruction("movzx r10d, BYTE PTR [r9]");                           // first separator byte
    emitter.instruction("cmp r10b, 46");                                        // already PHP's '.'?
    emitter.instruction("je __rt_normalize_decimal_point_done_x");              // yes: nothing to rewrite
    emitter.instruction("cmp BYTE PTR [r9 + 1], 0");                            // is the separator multi-byte?
    emitter.instruction("jne __rt_normalize_decimal_point_done_x");             // yes: no room to expand it in place
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // scan the spelling for the locale separator
    emitter.label("__rt_normalize_decimal_point_scan_x");
    emitter.instruction("movzx eax, BYTE PTR [r11]");                           // next spelling byte
    emitter.instruction("test al, al");                                         // end of the spelling?
    emitter.instruction("je __rt_normalize_decimal_point_done_x");              // yes: done
    emitter.instruction("cmp al, r10b");                                        // is this the locale decimal separator?
    emitter.instruction("je __rt_normalize_decimal_point_replace_x");           // yes: substitute PHP's '.'
    emitter.instruction("inc r11");                                             // advance to the next byte
    emitter.instruction("jmp __rt_normalize_decimal_point_scan_x");             // keep scanning
    emitter.label("__rt_normalize_decimal_point_replace_x");
    emitter.instruction("mov BYTE PTR [r11], 46");                              // write PHP's decimal point in place
    emitter.label("__rt_normalize_decimal_point_done_x");
    emitter.instruction("add rsp, 16");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the formatter
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits both locale helpers and parses through the C locale.
    #[test]
    fn locale_float_helpers_cover_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_locale_strtod(&mut emitter);
            emit_normalize_decimal_point(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_locale_strtod:"), "{name}: {asm}");
            assert!(asm.contains("__rt_normalize_decimal_point:"), "{name}: {asm}");
            assert!(asm.contains("newlocale"), "{name}: {asm}");
            assert!(asm.contains("strtod_l"), "{name}: {asm}");
            assert!(asm.contains("localeconv"), "{name}: {asm}");
        }
    }
}
