//! Purpose:
//! Emits `__rt_uncaught_finish`, the tail of the uncaught-exception report: it closes the
//! message the report writers captured, records it for `error_get_last()`, and hands it to
//! `__rt_php_error_emit` so the report follows `display_errors`, `html_errors` and
//! `log_errors` like every other php error.
//!
//! Called from:
//! - `__rt_report_uncaught_exception` (`uncaught_report.rs`) on both architectures, after the
//!   exception chain was rendered into the capture route.
//! - `__rt_debuginfo_fatal` and the `__debugInfo()` flavour of the uncaught report, for
//!   `__rt_debuginfo_fatal_text`.
//!
//! Key details:
//! - php-src reports an uncaught exception through `zend_exception_error()`, whose message is
//!   `Uncaught <the chain with its traces>\n  thrown`, at the thrown exception's file and line,
//!   with type `E_ERROR` (or `E_WARNING` for the `__debugInfo()` and `assert.bail` flavours,
//!   `_uncaught_report_mode` != 0). The report writers produce that message into
//!   `_rt_error_capture_*` while `_rt_fatal_route` is 4; this helper appends `\n  thrown`,
//!   restores route 0 and emits.
//! - Under html_errors the emitter escapes the fatal (`E_ERROR`) report like php_error_cb; the
//!   `Warning: Uncaught` flavours are `E_WARNING` and stay unescaped, as in php.
//! - A throwable without a known origin keeps elephc's report shape: no `thrown` line and no
//!   location suffix (a null file pointer), rather than a fabricated `:0`. A known origin with
//!   an empty file is php's `thrown in Unknown on line N`; line 0 is printed as given.
//! - `__rt_debuginfo_fatal_text` is the `E_ERROR` php raises after the `Warning: Uncaught`
//!   report of an exception escaping `__debugInfo()` (and for a non-array result); it shares
//!   the same record-then-emit path.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::runtime::data::DEBUGINFO_FATAL_MSG;
use crate::codegen_support::{abi, emit::Emitter};

/// The file name php_error_cb prints for a site without one (`_resource_type_unknown`).
const UNKNOWN_FILE: &str = "Unknown";

/// Byte length of `"\n  thrown"`, the head of the fixed `"\n  thrown in "` text.
const THROWN_LEN: i64 = 9;

const S_TYPE: usize = 8;
const S_FILE: usize = 16;
const S_FLEN: usize = 24;
const S_LINE: usize = 32;
const FRAME: usize = 48;

/// Emits `__rt_uncaught_finish` for the target architecture.
pub(crate) fn emit_uncaught_finish(emitter: &mut Emitter) {
    let x86 = emitter.target.arch == Arch::X86_64;
    emitter.blank();
    emitter.comment("--- runtime: uncaught_finish (route the captured report through php_error_cb) ---");
    emitter.label_global("__rt_uncaught_finish");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_uncaught_finish");
    let [t0, ..] = a.t;
    let ret = a.ret;

    a.note("-- the thrown exception's effective location, the one its getters report --");
    abi::emit_load_symbol_to_reg(a.e, ret, "_exc_value", 0);
    a.call("__rt_throwable_location_borrowed");
    let (file, file_len, line, known) = if x86 { ("rax", "rdx", "rcx", "r8") } else { ("x1", "x2", "x0", "x3") };
    a.store(file, S_FILE);
    a.store(file_len, S_FLEN);
    a.store(line, S_LINE);
    a.bri(Cond::Ne, known, 0, "known");
    a.note("-- no known origin: a null file tells the emitter there is no site to name --");
    a.li(t0, 0);
    a.store(t0, S_FILE);
    a.store(t0, S_FLEN);
    a.store(t0, S_LINE);
    a.jmp("captured");
    a.label("known");
    a.note("-- zend_exception_error passes an empty file as NULL, which php_error_cb names Unknown --");
    a.bri(Cond::Ne, file_len, 0, "named");
    a.symbol(t0, "_resource_type_unknown");
    a.store(t0, S_FILE);
    a.li(t0, UNKNOWN_FILE.len() as i64);
    a.store(t0, S_FLEN);
    a.label("named");
    a.note("-- close the message with php's `\\n  thrown` while the capture route is still on --");
    let (first, second) = (a.arg(0), a.arg(1));
    a.symbol(first, "_uncaught_exc_thrown_in");
    a.li(second, THROWN_LEN);
    a.call("__rt_stdout_write");
    a.label("captured");
    abi::emit_store_zero_to_symbol(a.e, "_rt_fatal_route", 0);

    a.note("-- E_ERROR for the fatal report, E_WARNING for the `Warning: Uncaught` flavours --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_uncaught_report_mode", 0);
    a.li(ret, 1);
    a.bri(Cond::Eq, t0, 0, "typed");
    a.li(ret, 2);
    a.label("typed");
    a.store(ret, S_TYPE);
    for callee in ["__rt_last_error_record_fatal", "__rt_php_error_emit"] {
        let args: Vec<&str> = (0..6).map(|index| a.arg(index)).collect();
        abi::emit_load_symbol_to_reg(a.e, args[1], "_rt_error_capture_ptr", 0);
        abi::emit_load_symbol_to_reg(a.e, args[2], "_rt_error_capture_len", 0);
        a.load(args[0], S_TYPE);
        a.load(args[3], S_FILE);
        a.load(args[4], S_FLEN);
        a.load(args[5], S_LINE);
        a.call(callee);
    }
    abi::emit_store_zero_to_symbol(a.e, "_rt_error_capture_len", 0);
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Byte length of the `\nFatal error: ` head of the legacy `_debuginfo_fatal_msg` text.
const DEBUGINFO_LABEL_LEN: usize = "\nFatal error: ".len();

/// Emits `__rt_debuginfo_fatal_text`, php's `__debuginfo() must return an array` `E_ERROR`
/// at the dump call: recorded for `error_get_last()` and handed to `__rt_php_error_emit`, so it
/// follows display_errors, html_errors and log_errors. Returns to the caller, which runs the
/// shutdown sequence.
pub(crate) fn emit_debuginfo_fatal_text(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: debuginfo_fatal_text (an E_ERROR at the dump call) ---");
    emitter.label_global("__rt_debuginfo_fatal_text");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_debuginfo_fatal_text");
    let [t0, ..] = a.t;
    a.note("-- the dump call's line and the entry file; no recorded call means no location --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_debuginfo_call_line", 0);
    a.store(t0, S_LINE);
    a.li(t0, 0);
    a.store(t0, S_FILE);
    a.store(t0, S_FLEN);
    abi::emit_load_symbol_to_reg(a.e, t0, "_debuginfo_call_line", 0);
    a.bri(Cond::Eq, t0, 0, "located");
    abi::emit_load_symbol_to_reg(a.e, t0, "_script_source_file_len", 0);
    a.store(t0, S_FLEN);
    a.symbol(t0, "_script_source_file");
    a.store(t0, S_FILE);
    a.label("located");
    abi::emit_store_zero_to_symbol(a.e, "_rt_fatal_route", 0);
    for callee in ["__rt_last_error_record_fatal", "__rt_php_error_emit"] {
        let args: Vec<&str> = (0..6).map(|index| a.arg(index)).collect();
        a.li(args[0], 1);
        a.symbol(args[1], "_debuginfo_fatal_msg");
        a.addi(args[1], DEBUGINFO_LABEL_LEN as u32);
        a.li(args[2], (DEBUGINFO_FATAL_MSG.len() - DEBUGINFO_LABEL_LEN) as i64);
        a.load(args[3], S_FILE);
        a.load(args[4], S_FLEN);
        a.load(args[5], S_LINE);
        a.call(callee);
    }
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every supported architecture records the report and routes it through the emitter.
    #[test]
    fn uncaught_finish_records_and_emits_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_uncaught_finish(&mut emitter);
            let asm = emitter.output();
            for symbol in [
                "__rt_uncaught_finish:",
                "__rt_last_error_record",
                "__rt_php_error_emit",
                "_rt_error_capture_ptr",
                "_uncaught_exc_thrown_in",
                "__rt_throwable_location_borrowed",
            ] {
                assert!(asm.contains(symbol), "{target:?}: {symbol}");
            }
        }
    }
}
