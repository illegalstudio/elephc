//! Purpose:
//! Owns the runtime's record of when the response headers were sent and where output started.
//!
//! Called from:
//! - `super::stdout_write` at the terminal sink and `super::http_response::emit_flush()`.
//! - `header()`, `header_remove()`, `http_response_code()` and `headers_sent()`, which read it.
//! - The web request resets, through `emit_reset()`.
//!
//! Key details:
//! - The first nonempty terminal write sends the headers, on every SAPI, as in php-src. Buffered
//!   output does not count until a flush lets it out.
//! - The start location is the last published diagnostic site. `flush()` sends the headers without
//!   any output, so it records no location and the warnings name none.
//! - A `--emit phpext` module leaves headers to its host PHP and never records anything.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Nonzero once the headers of the current request are sent.
pub(crate) const HEADERS_SENT: &str = "_rt_headers_sent";
/// Three words: file pointer, file length and line of the first output. A zero length means no
/// location is known. The mbstring bridge reads this layout as `ResponseStartV1`.
pub(crate) const OUTPUT_START: &str = "_rt_output_start";
/// Bytes of `OUTPUT_START`.
pub(crate) const OUTPUT_START_BYTES: usize = 24;
/// The status `http_response_code()` answers without a web response; zero until one is set.
pub(crate) const CLI_STATUS: &str = "_rt_cli_response_status";

/// The text fragments of both late-edit warnings, as `(symbol, bytes)`.
pub(crate) const FRAGMENTS: &[(&str, &str)] = &[
    ("_diag_headers_sent", "Warning: Cannot modify header information - headers already sent"),
    ("_diag_headers_sent_by", " by (output started at "),
    ("_diag_status_sent", "Warning: http_response_code(): Cannot set response code - headers already sent"),
    ("_diag_status_sent_by", " (output started at "),
    ("_diag_output_line", ":"),
    ("_diag_output_end", ")"),
    ("_diag_output_newline", "\n"),
];

/// The three words naming the published diagnostic site.
const SITE_SYMBOLS: [&str; 3] = ["_php_diagnostic_file", "_php_diagnostic_file_len", "_php_diagnostic_line"];

/// Returns two registers that hold no method receiver, function pointer or result.
fn site_scratch_regs(emitter: &Emitter) -> (&'static str, &'static str) {
    match emitter.target.arch {
        Arch::AArch64 => ("x11", "x12"),
        Arch::X86_64 => ("r11", "r9"),
    }
}

/// Saves the published site on the stack ahead of an implicit `__toString()` call.
pub(crate) fn emit_push_site(emitter: &mut Emitter) {
    let (first, second) = site_scratch_regs(emitter);
    abi::emit_load_symbol_to_reg(emitter, first, SITE_SYMBOLS[0], 0);
    abi::emit_load_symbol_to_reg(emitter, second, SITE_SYMBOLS[1], 0);
    abi::emit_push_reg_pair(emitter, first, second);
    abi::emit_load_symbol_to_reg(emitter, first, SITE_SYMBOLS[2], 0);
    abi::emit_push_reg(emitter, first);
}

/// Restores the site saved by `emit_push_site()` once the method has returned, so output that
/// follows the conversion is reported where PHP reports it: at the statement that writes it.
/// The method result registers are preserved.
pub(crate) fn emit_pop_site(emitter: &mut Emitter) {
    let (first, second) = site_scratch_regs(emitter);
    abi::emit_pop_reg(emitter, first);
    abi::emit_store_reg_to_symbol(emitter, first, SITE_SYMBOLS[2], 0);
    abi::emit_pop_reg_pair(emitter, first, second);
    abi::emit_store_reg_to_symbol(emitter, first, SITE_SYMBOLS[0], 0);
    abi::emit_store_reg_to_symbol(emitter, second, SITE_SYMBOLS[1], 0);
}

/// Clears the record so the next request starts with unsent headers and no output.
pub(crate) fn emit_reset(emitter: &mut Emitter) {
    abi::emit_store_zero_to_symbol(emitter, HEADERS_SENT, 0);
    for offset in (0..OUTPUT_START_BYTES).step_by(8) {
        abi::emit_store_zero_to_symbol(emitter, OUTPUT_START, offset);
    }
    abi::emit_store_zero_to_symbol(emitter, CLI_STATUS, 0);
}

/// Records the first nonempty terminal write, inline in `__rt_stdout_write`.
///
/// The byte pointer and length are in the first two argument registers and are preserved, like
/// every argument register: only the two scratch registers change.
pub(super) fn emit_mark_output(emitter: &mut Emitter) {
    if emitter.phpext_output {
        return;
    }
    let ready = "__rt_stdout_write_headers_sent";
    let entry_file = "__rt_stdout_write_start_entry_file";
    let line = "__rt_stdout_write_start_line";
    let arm = emitter.target.arch == Arch::AArch64;
    let scratch = abi::secondary_scratch_reg(emitter);
    // -- only the first nonempty write sends the headers --
    if arm {
        emitter.instruction(&format!("cbz x1, {ready}"));                       // an empty write sends nothing
    } else {
        emitter.instruction("test rsi, rsi");                                   // does this write hold any byte?
        emitter.instruction(&format!("jz {ready}"));                            // an empty write sends nothing
    }
    abi::emit_load_symbol_to_reg(emitter, scratch, HEADERS_SENT, 0);
    branch_if_nonzero(emitter, scratch, ready);
    abi::emit_load_int_immediate(emitter, scratch, 1);
    abi::emit_store_reg_to_symbol(emitter, scratch, HEADERS_SENT, 0);
    // -- record where output started, when a source line is known --
    abi::emit_load_symbol_to_reg(emitter, scratch, "_php_diagnostic_line", 0);
    branch_if_zero(emitter, scratch, ready);
    abi::emit_store_reg_to_symbol(emitter, scratch, OUTPUT_START, 16);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_php_diagnostic_file", 0);
    branch_if_zero(emitter, scratch, entry_file);
    abi::emit_store_reg_to_symbol(emitter, scratch, OUTPUT_START, 0);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_php_diagnostic_file_len", 0);
    abi::emit_jump(emitter, line);
    emitter.label(entry_file);
    abi::emit_symbol_address(emitter, scratch, "_script_source_file");
    abi::emit_store_reg_to_symbol(emitter, scratch, OUTPUT_START, 0);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_script_source_file_len", 0);
    emitter.label(line);
    abi::emit_store_reg_to_symbol(emitter, scratch, OUTPUT_START, 8);
    emitter.label(ready);
}

/// Branches to `label` when `register` holds zero.
pub(super) fn branch_if_zero(emitter: &mut Emitter, register: &str, label: &str) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("cbz {register}, {label}"));               // take the zero path
    } else {
        emitter.instruction(&format!("test {register}, {register}"));           // compare the word with zero
        emitter.instruction(&format!("jz {label}"));                            // take the zero path
    }
}

/// Branches to `label` when `register` holds a nonzero word.
pub(super) fn branch_if_nonzero(emitter: &mut Emitter, register: &str, label: &str) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("cbnz {register}, {label}"));              // take the nonzero path
    } else {
        emitter.instruction(&format!("test {register}, {register}"));           // compare the word with zero
        emitter.instruction(&format!("jnz {label}"));                           // take the nonzero path
    }
}

/// Emits the two late-edit warnings: `__rt_headers_sent_warning` for a header edit and
/// `__rt_status_sent_warning` for `http_response_code()`.
///
/// Neither takes an argument nor returns a value. Each names the place output started when one is
/// recorded. The message is complete before the dispatcher runs, so a user error handler may throw.
pub(crate) fn emit_headers_sent_warnings(emitter: &mut Emitter) {
    for (label, message, joint) in [
        ("__rt_headers_sent_warning", "_diag_headers_sent", "_diag_headers_sent_by"),
        ("__rt_status_sent_warning", "_diag_status_sent", "_diag_status_sent_by"),
    ] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {} ---", label.trim_start_matches("__rt_")));
        emitter.label_global(label);
        abi::emit_frame_prologue(emitter, 32);
        let (pointer, length) = message_registers(emitter);
        let finish = format!("{label}_finish");
        fragment(emitter, message);
        // -- name the first output when its location is known --
        abi::emit_load_symbol_to_reg(emitter, length, OUTPUT_START, 8);
        branch_if_zero(emitter, length, &finish);
        fragment(emitter, joint);
        abi::emit_load_symbol_to_reg(emitter, pointer, OUTPUT_START, 0);
        abi::emit_load_symbol_to_reg(emitter, length, OUTPUT_START, 8);
        abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
        fragment(emitter, "_diag_output_line");
        // -- format the line in concat scratch and give the scratch back --
        let result = abi::int_result_reg(emitter);
        let cursor = abi::secondary_scratch_reg(emitter);
        abi::emit_load_symbol_to_reg(emitter, cursor, "_concat_off", 0);
        abi::emit_store_to_sp(emitter, cursor, 0);
        abi::emit_load_symbol_to_reg(emitter, result, OUTPUT_START, 16);
        abi::emit_call_label(emitter, "__rt_itoa");
        if emitter.target.arch == Arch::X86_64 {
            emitter.instruction("mov rdi, rax");                                // pass the digits pointer to the dispatcher
            emitter.instruction("mov rsi, rdx");                                // pass the digit count to the dispatcher
        }
        abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
        abi::emit_load_temporary_stack_slot(emitter, cursor, 0);
        abi::emit_store_reg_to_symbol(emitter, cursor, "_concat_off", 0);
        fragment(emitter, "_diag_output_end");
        // -- dispatch the complete message --
        emitter.label(&finish);
        load_fragment(emitter, "_diag_output_newline");
        abi::emit_call_label(emitter, "__rt_diag_warning");
        abi::emit_frame_restore(emitter, 32);
        abi::emit_return(emitter);
    }
}

/// Returns the pointer and length registers the warning dispatcher reads.
fn message_registers(emitter: &Emitter) -> (&'static str, &'static str) {
    if emitter.target.arch == Arch::AArch64 { ("x1", "x2") } else { ("rdi", "rsi") }
}

/// Loads one static fragment into the dispatcher's registers.
fn load_fragment(emitter: &mut Emitter, symbol: &str) {
    let text = FRAGMENTS.iter().find(|(name, _)| *name == symbol).expect("known fragment").1;
    let (pointer, length) = message_registers(emitter);
    abi::emit_symbol_address(emitter, pointer, symbol);
    abi::emit_load_int_immediate(emitter, length, text.len() as i64);
}

/// Appends one static fragment to the pending warning.
fn fragment(emitter: &mut Emitter, symbol: &str) {
    load_fragment(emitter, symbol);
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target records the first output and names it in both warnings; a hosted extension
    /// module records nothing.
    #[test]
    fn first_output_is_recorded_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_mark_output(&mut emitter);
            emit_headers_sent_warnings(&mut emitter);
            let output = emitter.output();
            for symbol in [HEADERS_SENT, OUTPUT_START, "__rt_headers_sent_warning:", "__rt_status_sent_warning:"] {
                assert!(output.contains(symbol), "{name}: {symbol}");
            }
            for (symbol, _) in FRAGMENTS {
                assert!(output.contains(symbol), "{name}: {symbol}");
            }
            let mut hosted = Emitter::new(Target::parse(name).unwrap());
            hosted.phpext_output = true;
            emit_mark_output(&mut hosted);
            assert!(!hosted.output().contains(HEADERS_SENT), "{name}");
        }
    }
}
