//! Purpose:
//! Emits `__rt_ob_conflict`, which refuses an output handler that cannot run inside the active ones.
//!
//! Called from:
//! - `ob_gzhandler()` through `__rt_ob_compression_started`, once it compresses.
//! - `super::ob_buffer`'s `__rt_ob_start_ex`, before it pushes a buffer.
//! - `crate::codegen_support::runtime::data::fixed`, which lays out `FRAGMENTS`.
//!
//! Key details:
//! - Follows php-src's `php_zlib_output_conflict_check()`: only `ob_gzhandler` is checked, against
//!   the names of the buffers already on the stack.
//! - The warning goes through the ordinary dispatcher, so it is complete before a user handler runs.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// The handler whose start is checked.
const GZHANDLER: (&str, &str) = ("_ob_gzhandler_name", "ob_gzhandler");
/// The other handler it refuses to nest in.
const MB_HANDLER: (&str, &str) = ("_ob_mb_handler_name", "mb_output_handler");
/// The warning for a second `ob_gzhandler`.
const TWICE: (&str, &str) = (
    "_diag_ob_gzhandler_twice",
    "Warning: ob_start(): Output handler 'ob_gzhandler' cannot be used twice\n",
);
/// The warning for `ob_gzhandler` inside `mb_output_handler`.
const CONFLICT: (&str, &str) = (
    "_diag_ob_gzhandler_conflict",
    "Warning: ob_start(): Output handler 'ob_gzhandler' conflicts with 'mb_output_handler'\n",
);

/// The static names and warnings, as `(symbol, bytes)`.
pub(crate) const FRAGMENTS: &[(&str, &str)] = &[GZHANDLER, MB_HANDLER, TWICE, CONFLICT];

/// Emits `__rt_ob_conflict(name pointer, name length)`.
///
/// Input: `x1`/`x2` on AArch64, `rdi`/`rsi` on x86_64. Returns 1 in the integer result register
/// after warning when the handler is refused, else 0. Clobbers every caller-saved register.
pub(crate) fn emit_ob_conflict(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_conflict ---");
    emitter.label_global("__rt_ob_conflict");
    abi::emit_frame_prologue(emitter, 32);
    let result = abi::int_result_reg(emitter);
    compare_name(emitter, GZHANDLER);
    super::headers_sent::branch_if_zero(emitter, result, "__rt_ob_conflict_none");
    for (index, (set, warning)) in [(GZHANDLER, TWICE), (MB_HANDLER, CONFLICT)].into_iter().enumerate() {
        let next = format!("__rt_ob_conflict_next_{index}");
        let done = format!("__rt_ob_conflict_done_{index}");
        // -- look for the conflicting name from the top buffer down --
        let slot = abi::secondary_scratch_reg(emitter);
        abi::emit_load_symbol_to_reg(emitter, slot, "_ob_level", 0);
        abi::emit_store_to_sp(emitter, slot, 0);
        emitter.label(&next);
        abi::emit_load_temporary_stack_slot(emitter, slot, 0);
        super::headers_sent::branch_if_zero(emitter, slot, &done);
        load_active_name(emitter, slot);
        compare_name(emitter, set);
        super::headers_sent::branch_if_zero(emitter, result, &next);
        // -- report the conflict and refuse the new buffer --
        let (pointer, length) = name_registers(emitter);
        abi::emit_symbol_address(emitter, pointer, warning.0);
        abi::emit_load_int_immediate(emitter, length, warning.1.len() as i64);
        abi::emit_call_label(emitter, "__rt_diag_warning");
        abi::emit_load_int_immediate(emitter, result, 1);
        abi::emit_jump(emitter, "__rt_ob_conflict_return");
        emitter.label(&done);
    }
    emitter.label("__rt_ob_conflict_none");
    abi::emit_load_int_immediate(emitter, result, 0);
    emitter.label("__rt_ob_conflict_return");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Emits `__rt_ob_compression_started`: when the top buffer's handler is `ob_gzhandler`, drops
/// its cleanable and removable flags, as php-src's `PHP_OUTPUT_HANDLER_HOOK_IMMUTABLE` does.
/// Returns 1 in the integer result register.
pub(crate) fn emit_ob_compression_started(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_compression_started ---");
    emitter.label_global("__rt_ob_compression_started");
    abi::emit_frame_prologue(emitter, 32);
    let result = abi::int_result_reg(emitter);
    let slot = abi::secondary_scratch_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, slot, "_ob_level", 0);
    super::headers_sent::branch_if_zero(emitter, slot, "__rt_ob_compression_done");
    // -- only the buffer the engine drives through ob_gzhandler itself is immutable --
    load_active_name(emitter, slot);
    compare_name(emitter, GZHANDLER);
    super::headers_sent::branch_if_zero(emitter, result, "__rt_ob_compression_done");
    abi::emit_load_temporary_stack_slot(emitter, slot, 0);
    let (base, _) = name_registers(emitter);
    abi::emit_symbol_address(emitter, base, "_ob_flags");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("ldr {result}, [{base}, {slot}, lsl #3]")); // read this buffer's flags
        emitter.instruction("mov x3, #80");                                     // cleanable and removable
        emitter.instruction(&format!("bic {result}, {result}, x3"));            // drop both
        emitter.instruction(&format!("str {result}, [{base}, {slot}, lsl #3]")); // write them back
    } else {
        emitter.instruction(&format!("and QWORD PTR [{base} + {slot}*8], -81")); // drop cleanable and removable
    }
    emitter.label("__rt_ob_compression_done");
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Returns the registers that carry the left name into `__rt_str_eq` and the message into
/// `__rt_diag_warning`.
fn name_registers(emitter: &Emitter) -> (&'static str, &'static str) {
    if emitter.target.arch == Arch::AArch64 { ("x1", "x2") } else { ("rdi", "rsi") }
}

/// Steps `slot` down one buffer, saves it, and loads that buffer's name into the name registers.
fn load_active_name(emitter: &mut Emitter, slot: &str) {
    let (pointer, length) = name_registers(emitter);
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("sub {slot}, {slot}, #1"));                // step down to the next buffer
    } else {
        emitter.instruction(&format!("sub {slot}, 1"));                         // step down to the next buffer
    }
    abi::emit_store_to_sp(emitter, slot, 0);
    for (register, symbol) in [(pointer, "_ob_name_ptrs"), (length, "_ob_name_lens")] {
        abi::emit_symbol_address(emitter, register, symbol);
        if emitter.target.arch == Arch::AArch64 {
            emitter.instruction(&format!("ldr {register}, [{register}, {slot}, lsl #3]")); // read this buffer's name word
        } else {
            emitter.instruction(&format!("mov {register}, QWORD PTR [{register} + {slot}*8]")); // read this buffer's name word
        }
    }
}

/// Compares the name registers with a static name; the integer result is nonzero when equal.
fn compare_name(emitter: &mut Emitter, name: (&str, &str)) {
    let (pointer, length) = if emitter.target.arch == Arch::AArch64 { ("x3", "x4") } else { ("rdx", "rcx") };
    abi::emit_symbol_address(emitter, pointer, name.0);
    abi::emit_load_int_immediate(emitter, length, name.1.len() as i64);
    abi::emit_call_label(emitter, "__rt_str_eq");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target compares the active names and can report both conflicts.
    #[test]
    fn conflicts_are_checked_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_ob_conflict(&mut emitter);
            let output = emitter.output();
            for (symbol, _) in FRAGMENTS {
                assert!(output.contains(symbol), "{name}: {symbol}");
            }
            assert!(output.contains("_ob_name_ptrs"), "{name}");
        }
    }
}
