//! Purpose:
//! Emits `__rt_ob_handler_fatal(name, name_len)`, php's fatal for an output buffer started
//! while an output handler runs: `Fatal error: <name>(): Cannot use output buffering in output
//! buffering display handlers in <file> on line <n>`, its `Stack trace:` block, the shutdown
//! functions and exit status 255.
//!
//! Called from:
//! - `__rt_ob_start_ex` (`super::ob_buffer`), naming `ob_start`.
//! - `__rt_highlight` (`crate::codegen_support::runtime::system::highlight`), naming the
//!   highlight builtin whose return mode, or strip, would start its internal buffer.
//!
//! Key details:
//! - Reference PHP 8.5 (`php_output_lock_error()`): `php_output_deactivate()` drops every open
//!   buffer without flushing it, then the error is reported and the request shuts down, so
//!   the shutdown functions run with no buffer open.
//! - The message and the trace are assembled through the capture route, then reported by
//!   `__rt_runtime_fatal_report`, so they follow `display_errors`, `html_errors` and
//!   `log_errors`. `error_get_last()` keeps the message alone; the trace is handed to
//!   `__rt_php_error_emit` separately, because php prints it after the location and leaves it
//!   out under `html_errors`.
//! - Leaves through `__rt_runtime_fatal_exit`. Never returns.

use crate::codegen_support::runtime::data::OB_FATAL_IN_HANDLER;
use crate::codegen_support::runtime::portable::Asm;
use crate::codegen_support::{abi, emit::Emitter};

/// The fatal's symbol.
pub(crate) const OB_HANDLER_FATAL: &str = "__rt_ob_handler_fatal";

/// The words a fatal clears before it writes: a print_r() capture, the handler guard that
/// discards output, the open buffers, a flush in progress, and a highlight body's held exception.
const CLEARED: [&str; 6] =
    ["_print_r_mode", "_ob_in_handler", "_ob_level", "_ob_flushing", "_ob_hold", "_ob_held_exc"];

/// The `_rt_fatal_route` value that sends report writes to the capture buffer.
const ROUTE_CAPTURE: i64 = 4;

const S_NAME: usize = 8;
const S_NAME_LEN: usize = 16;
const S_MESSAGE_LEN: usize = 24;
const FRAME: usize = 48;

/// Emits `__rt_ob_handler_fatal` for the target architecture; the builtin's name arrives in the
/// first two C argument registers.
pub fn emit_ob_handler_fatal(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_handler_fatal ---");
    emitter.label_global(OB_HANDLER_FATAL);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, OB_HANDLER_FATAL);
    let [t0, t1, ..] = a.t;
    let (first, second) = (a.arg(0), a.arg(1));
    a.store(first, S_NAME);
    a.store(second, S_NAME_LEN);
    a.note("-- php_output_deactivate(): the open buffers are dropped, not flushed --");
    for word in CLEARED {
        abi::emit_store_zero_to_symbol(a.e, word, 0);
    }
    a.note("-- assemble the message, then the trace, in the capture buffer --");
    a.li(t0, ROUTE_CAPTURE);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_fatal_route", 0);
    abi::emit_store_zero_to_symbol(a.e, "_rt_error_capture_len", 0);
    a.load(first, S_NAME);
    a.load(second, S_NAME_LEN);
    a.call("__rt_stdout_write");
    a.symbol(first, "_ob_fatal_in_handler");
    a.li(second, OB_FATAL_IN_HANDLER.len() as i64);
    a.call("__rt_stdout_write");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_capture_len", 0);
    a.store(t0, S_MESSAGE_LEN);
    a.call("__rt_fatal_trace");
    abi::emit_store_zero_to_symbol(a.e, "_rt_fatal_route", 0);
    a.note("-- the bytes after the message are the trace the emitter prints after the location --");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_capture_len", 0);
    a.load(t1, S_MESSAGE_LEN);
    a.sub(t0, t1);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_error_emit_trace_len", 0);
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_error_capture_ptr", 0);
    a.load(t1, S_MESSAGE_LEN);
    a.add(t0, t1);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_error_emit_trace_ptr", 0);
    abi::emit_load_symbol_to_reg(a.e, first, "_rt_error_capture_ptr", 0);
    a.load(second, S_MESSAGE_LEN);
    a.call("__rt_runtime_fatal_report");
    abi::emit_store_zero_to_symbol(a.e, "_rt_error_capture_len", 0);
    abi::emit_jump(emitter, "__rt_runtime_fatal_exit");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target drops the buffers before it writes, captures the message before
    /// the trace, and reports and exits through the shared runtime-fatal path.
    #[test]
    fn ob_handler_fatal_drops_buffers_then_reports_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("a supported target");
            let mut emitter = Emitter::new(target);
            emit_ob_handler_fatal(&mut emitter);
            let asm = emitter.output();
            let at = |needle: &str| asm.find(needle).unwrap_or_else(|| panic!("{name}: missing {needle}"));
            let order = [
                "_ob_level", "__rt_stdout_write", "_ob_fatal_in_handler", "__rt_fatal_trace",
                "_rt_error_emit_trace_ptr", "__rt_runtime_fatal_report", "__rt_runtime_fatal_exit",
            ];
            for pair in order.windows(2) {
                assert!(at(pair[0]) < at(pair[1]), "{name}: {} comes before {}", pair[0], pair[1]);
            }
            assert!(!asm.contains("__rt_ob_flush_all"), "{name}: buffers are discarded, not flushed");
        }
    }
}
