//! Purpose:
//! Emits `__rt_startup_locale`, which gives a compiled program PHP's startup `LC_CTYPE`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::system`.
//! - The CLI process entry (`crate::codegen::frame::emit_main_prologue`) and the `--web`
//!   process entry (`crate::codegen::frame::emit_web_entry_stub`) call it once.
//!
//! Key details:
//! - Mirrors php-src's `zend_reset_lc_ctype_locale()`, which `php_module_startup()` runs
//!   since PHP 8.2: `setlocale(LC_CTYPE, "C.UTF-8")`, falling back to `"C"` when the libc
//!   has no such locale. Every other category stays `"C"`, the libc default.
//! - Functions that classify bytes through libc `mblen()` (`escapeshellarg()`,
//!   `escapeshellcmd()`) keep valid UTF-8 sequences under this locale, like PHP's, and
//!   `setlocale(LC_CTYPE, 0)` reports the same name.
//! - glibc classifies every single byte identically under `"C"` and `"C.UTF-8"`, so the
//!   `ctype_*` functions and the PCRE2 character tables built from the current locale do not
//!   change on Linux. Darwin's `C.UTF-8` classifies 0x80-0xFF as Latin-1 characters, as PHP
//!   sees them there (php-src skips its `lc_ctype_inheritance` test on macOS 15).
//! - Library entries (cdylib, staticlib, PHP extension) never call it: the host process
//!   owns its locale.
//! - Clobbers every caller-saved register.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Runtime label of the startup locale routine.
pub(crate) const STARTUP_LOCALE: &str = "__rt_startup_locale";

/// Data symbol of the NUL-terminated `"C.UTF-8"` locale name.
pub(crate) const C_UTF8_LOCALE_NAME: &str = "_locale_utf8_name";

/// Data symbol of the NUL-terminated `"C"` locale name.
const C_LOCALE_NAME: &str = "_elephc_c_locale_name";

/// Emits a call to `__rt_startup_locale` from a process entry.
pub(crate) fn emit_startup_locale_call(emitter: &mut Emitter) {
    emitter.comment("start with PHP's LC_CTYPE: C.UTF-8, or C when the libc lacks it");
    abi::emit_call_label(emitter, STARTUP_LOCALE);
}

/// Emits `__rt_startup_locale` for the active target.
pub(crate) fn emit_startup_locale(emitter: &mut Emitter) {
    let category = emitter.platform.lc_ctype();
    emitter.blank();
    emitter.comment("--- runtime: startup_locale ---");
    emitter.label_global(STARTUP_LOCALE);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the frame pointer and return address
            emitter.instruction("mov x29, sp");                                 // establish the helper frame
            emitter.instruction(&format!("mov x0, #{category}"));               // LC_CTYPE of the target libc
            abi::emit_symbol_address(emitter, "x1", C_UTF8_LOCALE_NAME);
            emitter.bl_c("setlocale");                                          // select C.UTF-8 for the character type
            emitter.instruction("cbnz x0, __rt_startup_locale_done");           // the libc has C.UTF-8
            emitter.instruction(&format!("mov x0, #{category}"));               // LC_CTYPE of the target libc
            abi::emit_symbol_address(emitter, "x1", C_LOCALE_NAME);
            emitter.bl_c("setlocale");                                          // fall back to the C locale like php-src
            emitter.label("__rt_startup_locale_done");
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the frame pointer and return address
            emitter.instruction("ret");                                         // return to the process entry
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer and align the stack
            emitter.instruction("mov rbp, rsp");                                // establish the helper frame
            emitter.instruction(&format!("mov edi, {category}"));               // LC_CTYPE of the target libc
            abi::emit_symbol_address(emitter, "rsi", C_UTF8_LOCALE_NAME);
            emitter.bl_c("setlocale");                                          // select C.UTF-8 for the character type
            emitter.instruction("test rax, rax");                               // did the libc accept C.UTF-8?
            emitter.instruction("jnz __rt_startup_locale_done");                // yes
            emitter.instruction(&format!("mov edi, {category}"));               // LC_CTYPE of the target libc
            abi::emit_symbol_address(emitter, "rsi", C_LOCALE_NAME);
            emitter.bl_c("setlocale");                                          // fall back to the C locale like php-src
            emitter.label("__rt_startup_locale_done");
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return to the process entry
        }
    }
}

/// Emits `__rt_request_locale_reset`, which gives the next `--web` request the startup locale:
/// `"C"` in every category, then PHP's `LC_CTYPE`. Clobbers every caller-saved register.
pub(crate) fn emit_request_locale_reset(emitter: &mut Emitter) {
    let category = emitter.platform.lc_all();
    emitter.blank();
    emitter.comment("--- runtime: request_locale_reset ---");
    emitter.label_global("__rt_request_locale_reset");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the frame pointer and return address
            emitter.instruction("mov x29, sp");                                 // establish the helper frame
            emitter.instruction(&format!("mov x0, #{category}"));               // LC_ALL of the target libc
            abi::emit_symbol_address(emitter, "x1", C_LOCALE_NAME);
            emitter.bl_c("setlocale");                                          // every category goes back to C
            abi::emit_call_label(emitter, STARTUP_LOCALE);
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the frame pointer and return address
            emitter.instruction("ret");                                         // return to the request reset
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer and align the stack
            emitter.instruction("mov rbp, rsp");                                // establish the helper frame
            emitter.instruction(&format!("mov edi, {category}"));               // LC_ALL of the target libc
            abi::emit_symbol_address(emitter, "rsi", C_LOCALE_NAME);
            emitter.bl_c("setlocale");                                          // every category goes back to C
            abi::emit_call_label(emitter, STARTUP_LOCALE);
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return to the request reset
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target asks for C.UTF-8 first, falls back to C, and passes its own
    /// `LC_CTYPE` value.
    #[test]
    fn startup_locale_tries_c_utf8_then_c_with_the_target_lc_ctype() {
        for (name, category) in [
            ("macos-aarch64", "mov x0, #2"),
            ("linux-aarch64", "mov x0, #0"),
            ("linux-x86_64", "mov edi, 0"),
        ] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_startup_locale(&mut emitter);
            let assembly = emitter.output();
            let position = |needle: &str| assembly.find(needle).unwrap_or_else(|| panic!("{name}: {needle} missing in {assembly}"));
            assert!(position(C_UTF8_LOCALE_NAME) < position(C_LOCALE_NAME), "{name}: {assembly}");
            assert_eq!(assembly.matches("setlocale").count(), 2, "{name}: {assembly}");
            assert_eq!(assembly.matches(category).count(), 2, "{name}: {assembly}");
        }
    }
}
