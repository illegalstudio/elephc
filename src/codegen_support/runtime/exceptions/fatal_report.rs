//! Purpose:
//! Emits `__rt_fatal_report_message`, the shared php-shaped report for a runtime fatal that is
//! not an exception: `Fatal error: <message> in <file> on line <n>`, a `Stack trace:` block, the
//! recorded `error_get_last()` entry and the shared exit tail. It never returns.
//!
//! Called from:
//! - `__rt_memory_fatal_report` (`memory_fatal.rs`) with the composed `Allowed memory size` text.
//! - `__rt_ob_start_ex` (`runtime/io/ob_buffer.rs`) for `ob_start()` inside an output handler.
//! - The `sprintf()` family fatal exits (`runtime/strings/sprintf*.rs`).
//!
//! Key details:
//! - Entry: message pointer and byte length in the first two C argument registers. The message
//!   carries neither the `Fatal error: ` label nor a trailing newline; the bytes must stay valid
//!   (a static symbol or the caller's frame) because the caller never regains control.
//! - Reference PHP 8.5, measured with `php -n -d display_errors=1|0|stderr`: a blank line, the
//!   label, the message, ` in <file> on line <n>`, then `Stack trace:` with its frames and the
//!   closing `#k {main}`. `display_errors=0` prints nothing and `stderr` writes the same text to
//!   fd 2: `__rt_fatal_route_enable` publishes that decision for `__rt_stdout_write`.
//! - The location is the last diagnostic site compiled code published (`_php_diagnostic_file` /
//!   `_php_diagnostic_line`; the entry file stands in when only a line is known). With no site
//!   the location is omitted rather than invented and the error is recorded as `Unknown`, line 0.
//!   php also lists the failing builtin as frame `#0`; there is no equivalent frame here.
//! - The error is recorded as `E_ERROR` (1) through `__rt_last_error_record`, then control
//!   passes to `__rt_uncaught_exit`: route reset, shutdown functions (their output is ordinary
//!   output), buffer flush, exit hook, status 255.
//! - After a memory exhaustion (`_heap_fatal_active` set) the configured limit kept in
//!   `_heap_fail_limit` is restored and the guard cleared once the error is recorded, so the
//!   shutdown functions run under the real limit as in php. A second exhaustion inside one
//!   prints a full report again and its `__rt_uncaught_exit` skips the remaining callbacks
//!   (the run in progress makes the hook return at once).
//! - Output captured by `print_r(..., true)` and the "inside an output handler" discard flag are
//!   cleared first, so the report text is never swallowed. Callers that php answers by dropping
//!   the open buffers (memory exhaustion, `ob_start()` in a handler) zero `_ob_level` themselves.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// Frame slot holding the message pointer.
const MESSAGE: usize = 8;
/// Frame slot holding the message length.
const MESSAGE_LEN: usize = 16;
/// Frame slot holding the site file pointer.
const FILE: usize = 24;
/// Frame slot holding the site file length.
const FILE_LEN: usize = 32;
/// Frame slot holding the site line.
const LINE: usize = 40;
/// Frame slot holding the frame count the trace writer returned.
const COUNT: usize = 48;
/// Frame slot holding the pass: 1 while the log copy renders, 0 for the display copy.
const PASS: usize = 56;
/// Frame size: the slots above plus the linkage.
const FRAME: usize = 80;
/// Bytes of the `PHP Fatal error:  ` label the log copy starts with.
const LOG_LABEL_LEN: usize = 18;
/// Bytes of the `Fatal error: ` label at the start of `_heap_fatal_prefix`.
const LABEL_LEN: usize = 13;
/// php's `E_ERROR`.
const E_ERROR: i64 = 1;

/// Emits `__rt_fatal_report_message` for the target architecture.
pub fn emit_fatal_report_message(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fatal_report_message ---");
    emitter.label_global("__rt_fatal_report_message");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_fatal_report_message");
    let [t0, t1, t2, t3, ..] = a.t;
    let [arg0, arg1, arg2, arg3, arg4, arg5] = [0, 1, 2, 3, 4, 5].map(|index| a.arg(index));
    a.store(arg0, MESSAGE);
    a.store(arg1, MESSAGE_LEN);

    a.note("-- the report is complete output: stop a print_r capture and the handler discard --");
    a.li(t2, 0);
    abi::emit_store_reg_to_symbol(a.e, t2, "_print_r_mode", 0);
    abi::emit_store_reg_to_symbol(a.e, t2, "_ob_in_handler", 0);
    a.call("__rt_fatal_route_enable");

    a.note("-- the last published site: file (entry file when only a line is known) and line --");
    abi::emit_load_symbol_to_reg(a.e, t1, "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(a.e, t2, "_php_diagnostic_file_len", 0);
    abi::emit_load_symbol_to_reg(a.e, t3, "_php_diagnostic_line", 0);
    a.bri(Cond::Ne, t3, 0, "site_known");
    a.li(t1, 0);
    a.li(t2, 0);
    a.jmp("site_ready");
    a.label("site_known");
    a.bri(Cond::Ne, t1, 0, "site_ready");
    a.symbol(t1, "_script_source_file");
    abi::emit_load_symbol_to_reg(a.e, t2, "_script_source_file_len", 0);
    a.label("site_ready");
    a.store(t1, FILE);
    a.store(t2, FILE_LEN);
    a.store(t3, LINE);

    a.note("-- log_errors: the report is rendered twice, first into the log buffer, then as the display copy --");
    a.li(t0, 0);
    a.store(t0, PASS);
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_log_errors", 0);
    a.bri(Cond::Eq, t0, 0, "pass");
    a.li(t0, 1);
    a.store(t0, PASS);
    a.call("__rt_log_pass_begin");

    a.label("pass");
    a.note("-- display copy: blank line and `Fatal error: `; log copy: `PHP Fatal error:  ` --");
    a.load(t0, PASS);
    a.bri(Cond::Ne, t0, 0, "log_label");
    write_symbol(&mut a, "_uncaught_exc_nl", 1);
    write_symbol(&mut a, "_heap_fatal_prefix", LABEL_LEN);
    a.jmp("message");
    a.label("log_label");
    write_symbol(&mut a, "_rt_log_fatal_prefix", LOG_LABEL_LEN);
    a.label("message");
    a.load(arg0, MESSAGE);
    a.load(arg1, MESSAGE_LEN);
    a.call("__rt_stdout_write");

    a.note("-- ` in <file> on line <n>` when a site is known --");
    a.load(t0, FILE_LEN);
    a.bri(Cond::Eq, t0, 0, "trace");
    a.load(t0, LINE);
    a.bri(Cond::Eq, t0, 0, "trace");
    write_symbol(&mut a, "_uncaught_exc_in", 4);
    a.load(arg0, FILE);
    a.load(arg1, FILE_LEN);
    a.call("__rt_stdout_write");
    write_symbol(&mut a, "_uncaught_exc_on_line", 9);
    write_number(&mut a, LINE);

    a.note("-- the trace block: live frames, then the closing {main} line --");
    a.label("trace");
    write_symbol(&mut a, "_uncaught_exc_stack_trace", 14);
    let ret = a.ret;
    a.li(ret, 0);
    a.call("__rt_uncaught_write_trace");
    a.store(ret, COUNT);
    write_symbol(&mut a, "_uncaught_exc_hash", 1);
    write_number(&mut a, COUNT);
    write_symbol(&mut a, "_uncaught_exc_main", 7);
    a.load(t0, PASS);
    a.bri(Cond::Ne, t0, 0, "log_done");
    write_symbol(&mut a, "_uncaught_exc_nl", 1);
    a.jmp("record");
    a.note("-- log copy complete (the sink adds its own newline): deliver it, then run the display pass --");
    a.label("log_done");
    a.call("__rt_log_pass_end");
    a.li(t0, 0);
    a.store(t0, PASS);
    a.jmp("pass");

    a.label("record");
    a.note("-- error_get_last(): __rt_last_error_record(E_ERROR, message, length, file, file_length, line) --");
    a.load(arg5, LINE);
    a.load(arg4, FILE_LEN);
    a.load(arg3, FILE);
    a.load(arg2, MESSAGE_LEN);
    a.load(arg1, MESSAGE);
    a.li(arg0, E_ERROR);
    a.call("__rt_last_error_record");

    a.note("-- memory exhaustion only: php restores the configured limit before the shutdown functions --");
    abi::emit_load_symbol_to_reg(a.e, t2, "_heap_fatal_active", 0);
    a.bri(Cond::Eq, t2, 0, "limit_kept");
    abi::emit_load_symbol_to_reg(a.e, t2, "_heap_fail_limit", 0);
    // `_heap_limit` is the ceiling net of bridge charges: the configured limit minus the bytes
    // bridges still hold (`_heap_fail_limit` was captured as their sum, so this cannot wrap).
    abi::emit_load_symbol_to_reg(a.e, t3, "_bridge_live", 0);
    a.sub(t2, t3);
    abi::emit_store_reg_to_symbol(a.e, t2, "_heap_limit", 0);
    a.li(t2, 0);
    abi::emit_store_reg_to_symbol(a.e, t2, "_heap_fatal_active", 0);
    a.label("limit_kept");
    abi::emit_jump(a.e, "__rt_uncaught_exit_shared");
}

/// Writes `len` bytes of the data symbol through `__rt_stdout_write`.
fn write_symbol(a: &mut Asm<'_>, symbol: &str, len: usize) {
    let (arg0, arg1) = (a.arg(0), a.arg(1));
    a.symbol(arg0, symbol);
    a.li(arg1, len as i64);
    a.call("__rt_stdout_write");
}

/// Writes the decimal digits of the frame slot `slot` through `__rt_stdout_write`.
fn write_number(a: &mut Asm<'_>, slot: usize) {
    let ret = a.ret;
    let [pointer, length] = a.text;
    let (arg0, arg1) = (a.arg(0), a.arg(1));
    a.load(ret, slot);
    a.call("__rt_itoa");
    a.mov(arg0, pointer);
    a.mov(arg1, length);
    a.call("__rt_stdout_write");
}

/// Emits the sequence a fatal exit uses to enter `__rt_fatal_report_message` with the bytes of
/// `symbol` between its `Fatal error: ` label and its trailing newline.
///
/// `total_len` is the full length of the data symbol. The helper never returns, so the stack
/// is realigned first on x86_64, where callers may arrive with any alignment.
pub(crate) fn emit_enter_fatal_report(emitter: &mut Emitter, symbol: &str, total_len: usize) {
    let message_len = total_len - LABEL_LEN - 1;
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x0", symbol);
            emitter.instruction(&format!("add x0, x0, #{}", LABEL_LEN));        // skip the `Fatal error: ` label
            emitter.instruction(&format!("mov x1, #{}", message_len));          // the message without label or newline
            emitter.instruction("bl __rt_fatal_report_message");                // php-shaped report, last error, shutdown functions, exit 255
        }
        Arch::X86_64 => {
            emitter.instruction("and rsp, -16");                                // realign the stack: this path never returns
            abi::emit_symbol_address(emitter, "rdi", symbol);
            emitter.instruction(&format!("add rdi, {}", LABEL_LEN));            // skip the `Fatal error: ` label
            emitter.instruction(&format!("mov esi, {}", message_len));          // the message without label or newline
            emitter.instruction("call __rt_fatal_report_message");              // php-shaped report, last error, shutdown functions, exit 255
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Every supported target routes the text, records `E_ERROR` and leaves through the shared tail.
    #[test]
    fn fatal_report_message_routes_records_and_exits_through_the_shared_tail() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_fatal_report_message(&mut emitter);
            let asm = emitter.output();
            let route = asm.find("__rt_fatal_route_enable").expect("display_errors routing");
            let first_write = asm.find("__rt_stdout_write").expect("the report is written");
            assert!(route < first_write, "{target:?}: routed before the first write");
            for needle in [
                "__rt_uncaught_write_trace", "__rt_last_error_record", "_php_diagnostic_line",
                "_print_r_mode", "_ob_in_handler",
            ] {
                assert!(asm.contains(needle), "{target:?}: missing {needle}");
            }
            let record = asm.find("__rt_last_error_record").unwrap();
            let tail = asm.rfind("__rt_uncaught_exit").expect("shared exit tail");
            assert!(record < tail, "{target:?}: the error is recorded before the tail runs");
            assert!(!asm.contains("__rt_ob_flush_all"), "{target:?}: the tail owns the flush");
        }
    }

    /// The entry sequence skips the label and the newline on every architecture.
    #[test]
    fn enter_fatal_report_skips_the_label_and_newline() {
        for (target, needle) in [
            (Target::new(Platform::Linux, Arch::AArch64), "mov x1, #5"),
            (Target::new(Platform::Linux, Arch::X86_64), "mov esi, 5"),
        ] {
            let mut emitter = Emitter::new(target);
            emit_enter_fatal_report(&mut emitter, "_sym", LABEL_LEN + 5 + 1);
            let asm = emitter.output();
            assert!(asm.contains(needle), "{target:?}: {asm}");
            assert!(asm.contains("__rt_fatal_report_message"), "{target:?}: {asm}");
        }
    }
}
