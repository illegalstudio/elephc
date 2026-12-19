//! Purpose:
//! Emits `__rt_runtime_fatal_report`, the shared report of a fatal error the runtime raises
//! itself (call-stack exhaustion, an output buffer started inside an output handler, the
//! `printf` family's controlled fatals): php-src's `php_error_cb()` for an `E_ERROR` at the
//! current site.
//!
//! Called from:
//! - `__rt_stack_overflow` (`runtime/system/stack_guard.rs`), `__rt_ob_handler_fatal`
//!   (`runtime/io/ob_handler_fatal.rs`) and the `__rt_sprintf` fatal exits (`runtime/strings/sprintf*.rs`).
//!
//! Key details:
//! - Arguments: the message pointer and length (no `Fatal error: ` label, no newline). The
//!   location is the last diagnostic site compiled code published (`_php_diagnostic_file` /
//!   `_php_diagnostic_line`, the entry file when no file was published); it is omitted when
//!   no site was ever published rather than invented.
//! - The message is recorded for `error_get_last()` (type `E_ERROR`) and handed to
//!   `__rt_php_error_emit`, so it follows `error_reporting`, `display_errors` (stdout,
//!   stderr or nothing), `html_errors` and `log_errors` / `error_log`.
//! - Returns to the caller, which then ends the program through `__rt_runtime_fatal_exit`
//!   (shutdown functions, output flush, extension shutdown, status 255). The display and log
//!   lines are built in libc memory; the `error_get_last()` copy goes to the elephc heap through
//!   `__rt_last_error_record_fatal`, which lifts `memory_limit` around the copy so a fatal raised
//!   near the limit is not replaced by an `Allowed memory size` fatal.
//! - `__rt_runtime_fatal_exit` is its own global routine rather than a branch into
//!   `__rt_uncaught_exit`: that label is local to the uncaught report, and a branch to it from
//!   another helper is resolved by the assembler, so dead stripping the helpers in between
//!   would leave it pointing into the wrong code on Mach-O.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

use super::UNCAUGHT_EXIT_STATUS;

const S_MSG: usize = 8;
const S_LEN: usize = 16;
const S_FILE: usize = 24;
const S_FLEN: usize = 32;
const S_LINE: usize = 40;
const S_HANDLER_TOP: usize = 48;
const S_CALL_FRAME_TOP: usize = 56;
const FRAME: usize = 80;

/// The `_ob_flags` bit of a disabled output handler, whose buffer then passes through raw.
const OB_HANDLER_DISABLED: i64 = 8192;

/// php's `E_ERROR` type number.
const E_ERROR: i64 = 1;

/// Emits `__rt_runtime_fatal_report` for the target architecture.
pub(crate) fn emit_runtime_fatal_report(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: runtime_fatal_report (an E_ERROR raised by the runtime) ---");
    emitter.label_global("__rt_runtime_fatal_report");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_runtime_fatal_report");
    let [t0, t1, ..] = a.t;
    let (msg, len) = (a.arg(0), a.arg(1));
    a.store(msg, S_MSG);
    a.store(len, S_LEN);
    a.note("-- the fatal abandons a print_r(..., true) capture: the report must reach stdout --");
    abi::emit_store_zero_to_symbol(a.e, "_print_r_mode", 0);
    a.note("-- a fatal inside an ob_start() handler fails that handler: like php, its buffer --");
    a.note("-- passes through raw (followed by the report) instead of calling it again --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_ob_in_handler", 0);
    a.bri(Cond::Eq, t0, 0, "handler_done");
    abi::emit_store_zero_to_symbol(a.e, "_ob_in_handler", 0);
    abi::emit_load_symbol_to_reg(a.e, t0, "_ob_level", 0);
    a.bri(Cond::Eq, t0, 0, "handler_done");
    a.subi(t0, 1);
    a.shl(t0, 3);
    a.symbol(t1, "_ob_flags");
    a.add(t1, t0);
    a.load_word(t0, t1, 0);
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction(&format!("or {t0}, {OB_HANDLER_DISABLED}"));            // disable the failed handler
    } else {
        a.e.instruction(&format!("orr {t0}, {t0}, #{OB_HANDLER_DISABLED}"));    // disable the failed handler
    }
    a.store_word(t0, t1, 0);
    a.label("handler_done");

    a.note("-- the last published diagnostic site; no site (a null file) means no location --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_diagnostic_line", 0);
    a.store(t0, S_LINE);
    a.li(t1, 0);
    a.store(t1, S_FILE);
    a.store(t1, S_FLEN);
    a.bri(Cond::Eq, t0, 0, "located");
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_diagnostic_file", 0);
    a.bri(Cond::Eq, t0, 0, "entry_file");
    a.store(t0, S_FILE);
    abi::emit_load_symbol_to_reg(a.e, t0, "_php_diagnostic_file_len", 0);
    a.store(t0, S_FLEN);
    a.jmp("located");
    a.label("entry_file");
    a.symbol(t0, "_script_source_file");
    a.store(t0, S_FILE);
    abi::emit_load_symbol_to_reg(a.e, t0, "_script_source_file_len", 0);
    a.store(t0, S_FLEN);
    a.label("located");

    a.note("-- the report is ordinary php error output: no raw fatal route --");
    abi::emit_store_zero_to_symbol(a.e, "_rt_fatal_route", 0);
    a.note("-- bailout: a chunked output handler the report runs must not resume a try block --");
    let [_, _, t2, ..] = a.t;
    for (symbol, slot) in [("_exc_handler_top", S_HANDLER_TOP), ("_exc_call_frame_top", S_CALL_FRAME_TOP)] {
        abi::emit_load_symbol_to_reg(a.e, t2, symbol, 0);
        a.store(t2, slot);
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    for callee in ["__rt_last_error_record_fatal", "__rt_php_error_emit"] {
        let args: Vec<&str> = (0..6).map(|index| a.arg(index)).collect();
        a.li(args[0], E_ERROR);
        a.load(args[1], S_MSG);
        a.load(args[2], S_LEN);
        a.load(args[3], S_FILE);
        a.load(args[4], S_FLEN);
        a.load(args[5], S_LINE);
        a.call(callee);
    }
    a.note("-- back to the caller: an active cdylib boundary still escapes through its handler --");
    for (symbol, slot) in [("_exc_handler_top", S_HANDLER_TOP), ("_exc_call_frame_top", S_CALL_FRAME_TOP)] {
        a.load(t2, slot);
        abi::emit_store_reg_to_symbol(a.e, t2, symbol, 0);
    }
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
    emit_runtime_fatal_exit_routine(emitter);
}

/// Emits `__rt_runtime_fatal_exit`: the shutdown sequence after a runtime fatal, the same one
/// an uncaught exception takes (shutdown functions, output flush, extension shutdown, 255).
fn emit_runtime_fatal_exit_routine(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: runtime_fatal_exit (shutdown sequence after a runtime fatal) ---");
    emitter.label_global("__rt_runtime_fatal_exit");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x9, sp");                                  // the fatal may be taken mid-helper
            emitter.instruction("and x9, x9, #-16");                            // round down to the 16-byte call alignment
            emitter.instruction("mov sp, x9");                                  // this path never returns, so sp is not restored
        }
        Arch::X86_64 => {
            emitter.instruction("and rsp, -16");                                // align the stack for the runtime calls (this path never returns)
        }
    }
    abi::emit_store_zero_to_symbol(emitter, "_rt_fatal_route", 0);
    // A fatal error bails out past every try block (php's zend_bailout): a shutdown function
    // or an output handler that throws must not resume a catch active at the fatal, whose
    // frames may sit on a stack this path abandoned. Their activations are dropped with it.
    abi::emit_store_zero_to_symbol(emitter, "_exc_handler_top", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_call_frame_top", 0);
    abi::emit_shutdown_functions_call(emitter, false);
    abi::emit_call_label(emitter, "__rt_ob_flush_all");
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), UNCAUGHT_EXIT_STATUS as i64);
    abi::emit_call_label(emitter, "__rt_run_exit_hook");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x0, #{UNCAUGHT_EXIT_STATUS}"));   // PHP exits 255 on a fatal error
            emitter.syscall(1);
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov edi, {UNCAUGHT_EXIT_STATUS}"));   // PHP exits 255 on a fatal error
            emitter.instruction("mov eax, 60");                                 // Linux x86_64 syscall 60 = exit
            emitter.instruction("syscall");                                     // exit the process after the fatal report
            emitter.instruction("ud2");                                         // keep the terminal syscall from falling through
        }
    }
}

/// Emits a call to `__rt_runtime_fatal_report` for the message inside the legacy
/// `Fatal error: <message>\n` text stored at `symbol`; the call returns.
///
/// The caller must have a 16-byte aligned stack; caller-saved registers are clobbered.
pub(crate) fn emit_runtime_fatal_call(emitter: &mut Emitter, symbol: &str, text: &str) {
    let (offset, len) = legacy_fatal_message(text);
    let x86 = emitter.target.arch == Arch::X86_64;
    let (msg, msg_len) = if x86 { ("rdi", "rsi") } else { ("x0", "x1") };
    abi::emit_symbol_address(emitter, msg, symbol);
    if offset != 0 {
        if x86 {
            emitter.instruction(&format!("add {msg}, {offset}"));               // skip the legacy `Fatal error: ` label
        } else {
            emitter.instruction(&format!("add {msg}, {msg}, #{offset}"));       // skip the legacy `Fatal error: ` label
        }
    }
    abi::emit_load_int_immediate(emitter, msg_len, len as i64);
    abi::emit_call_label(emitter, "__rt_runtime_fatal_report");
}

/// Emits [`emit_runtime_fatal_call`], then ends the program through `__rt_runtime_fatal_exit`
/// (shutdown functions, output flush, extension shutdown, status 255); never returns.
pub(crate) fn emit_runtime_fatal_exit(emitter: &mut Emitter, symbol: &str, text: &str) {
    emit_runtime_fatal_call(emitter, symbol, text);
    abi::emit_jump(emitter, "__rt_runtime_fatal_exit");
}

/// Byte offset and length of the bare message inside a legacy `Fatal error: <message>\n` text.
fn legacy_fatal_message(text: &str) -> (usize, usize) {
    const LABEL: &str = "Fatal error: ";
    let offset = if text.starts_with(LABEL) { LABEL.len() } else { 0 };
    let end = text.strip_suffix('\n').map_or(text.len(), str::len);
    (offset, end - offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every supported architecture records the fatal and routes it through the emitter.
    #[test]
    fn runtime_fatal_report_records_and_emits_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_runtime_fatal_report(&mut emitter);
            emit_runtime_fatal_exit(&mut emitter, "_stack_err_msg", "Fatal error: boom\n");
            let asm = emitter.output();
            for needle in [
                "__rt_runtime_fatal_report:",
                "__rt_last_error_record",
                "__rt_php_error_emit",
                "_php_diagnostic_line",
                "__rt_runtime_fatal_exit:",
                "__rt_shutdown_hook",
                "__rt_ob_flush_all",
            ] {
                assert!(asm.contains(needle), "{target:?}: {needle}");
            }
            let report = &asm[..asm.find("__rt_runtime_fatal_exit:").unwrap()];
            let cleared = report.find("_exc_handler_top").expect("the report clears the handler stack");
            assert!(cleared < report.find("__rt_php_error_emit").unwrap(), "{target:?}: cleared before the display copy");
            let exit = &asm[asm.find("__rt_runtime_fatal_exit:").unwrap()..];
            let cleared = exit.find("_exc_handler_top").expect("the handler stack is cleared");
            assert!(cleared < exit.find("__rt_shutdown_hook").unwrap(), "{target:?}: cleared before shutdown");
            let status = if target.arch == Arch::X86_64 { "mov edi, 255" } else { "mov x0, #255" };
            assert!(asm.contains(status), "{target:?}: php exits 255 after a fatal");
        }
    }

    /// The legacy label and trailing newline are cut from the message span.
    #[test]
    fn legacy_fatal_message_strips_label_and_newline() {
        assert_eq!(legacy_fatal_message("Fatal error: boom\n"), (13, 4));
        assert_eq!(legacy_fatal_message("boom"), (0, 4));
    }
}
