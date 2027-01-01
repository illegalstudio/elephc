//! Purpose:
//! Emits the runtime side of `exit()`/`die()` for executables: the marker that unwinds every
//! active PHP frame, and the state the main program's landing needs to finish like a normal end.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through
//!   `crate::codegen_support::runtime::system`.
//! - The `exit` lowering stores `_exit_status` and calls `__rt_exit_unwind`; an `exit()` in an
//!   eval fragment throws the marker of `__rt_exit_marker` itself; `finally` handlers
//!   call `__rt_exit_skip_finally`; the landing in `{main}` calls `__rt_exit_land`.
//!
//! Key details:
//! - php-src ends a script with an exception object no `catch` matches and no `finally` runs for.
//!   The marker here is an object whose class word is [`EXIT_MARKER_CLASS`]. It travels like any
//!   exception, so native callback boundaries, fibers and frame cleanup callbacks all release
//!   what they own, and the locals of the abandoned frames run their destructors.
//! - With no handler left, `__rt_throw_current` resumes `_exit_landing`, which the prologue of
//!   `{main}` armed (its first word is non-zero). A program without that landing ends here.
//!   An exception nothing catches takes the same way, so its frames release what they own
//!   before `super::uncaught_settle` reports it or calls the user's handler.
//! - `_exit_status` starts at zero and keeps the last status given to `exit()`.
//! - `_exit_phase` is [`EXIT_PHASE_DESTRUCTORS`] while `{main}` releases its variables. php-src
//!   abandons the remaining destructors when one of them calls `exit()`, so from then on
//!   `_exit_no_destructors` makes `__rt_call_object_destructor` return at once.

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::sentinels::x86_64_heap_kind_word;
use crate::codegen_support::{abi, emit::Emitter};

/// Class word of the exit marker; `-3` is the forced unwind of a coroutine, and both are outside
/// every emitted class table.
pub(super) const EXIT_MARKER_CLASS: i64 = -4;

/// The handler record `{main}` arms for an `exit()` or an exception nothing catches.
pub(crate) const EXIT_LANDING: &str = "_exit_landing";

/// `_exit_phase` value while `{main}` releases the script's variables.
pub(crate) const EXIT_PHASE_DESTRUCTORS: i64 = 1;

/// `_exit_phase` value while one of those releases runs a destructor.
pub(super) const EXIT_PHASE_IN_DESTRUCTOR: i64 = 2;

/// Status word meaning "leave the exit status as it is", as a string status does in PHP.
const EXIT_STATUS_UNCHANGED: i64 = i64::MIN;

/// The eight-byte data words of an `exit()` in progress.
pub(crate) const EXIT_WORDS: [&str; 3] = ["_exit_status", "_exit_phase", "_exit_no_destructors"];

const FRAME: usize = 16;

/// Emits `__rt_exit_marker`, `__rt_exit_unwind`, `__rt_exit_skip_finally`,
/// `__rt_exit_note_caught` and `__rt_exit_land`.
pub fn emit_exit_unwind(emitter: &mut Emitter) {
    emit_marker(emitter);
    emit_unwind(emitter);
    emit_skip_finally(emitter);
    emit_note_caught(emitter);
    emit_land(emitter);
}

/// Branches to `label` when `_exc_value` holds the marker of an `exit()`; changes only `scratch`.
pub(crate) fn emit_branch_if_exit_marker(emitter: &mut Emitter, scratch: &str, label: &str) {
    let mut a = Asm::new(emitter, label);
    let other = format!("{label}_not_exit");
    abi::emit_load_symbol_to_reg(a.e, scratch, "_exc_value", 0);
    a.branch_const(Cond::Eq, scratch, 0, &other);
    a.load_word(scratch, scratch, 0);
    a.branch_const(Cond::Eq, scratch, EXIT_MARKER_CLASS, label);
    a.bind(&other);
}

/// Emits `__rt_exit_marker(status)`: records a status other than [`EXIT_STATUS_UNCHANGED`] and
/// returns a new exit marker, or zero, changing nothing, where no landing was armed.
fn emit_marker(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exit_marker ---");
    emitter.label_global("__rt_exit_marker");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_exit_marker");
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let status = a.arg(0);
    abi::emit_load_symbol_to_reg(a.e, t0, EXIT_LANDING, 0);
    a.bri(Cond::Eq, t0, 0, "unarmed");
    a.li(t0, EXIT_STATUS_UNCHANGED);
    a.br(Cond::Eq, status, t0, "allocate");
    abi::emit_store_reg_to_symbol(a.e, status, "_exit_status", 0);
    a.label("allocate");
    a.li(ret, 8);
    a.call("__rt_heap_alloc");
    let kind = if a.e.target.arch == Arch::X86_64 { x86_64_heap_kind_word(4) as i64 } else { 4 };
    a.li(t1, kind);
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction(&format!("mov QWORD PTR [{ret} - 8], {t1}"));           // stamp the marker as an internal object
    } else {
        a.e.instruction(&format!("str {t1}, [{ret}, #-8]"));                    // stamp the marker as an internal object
    }
    a.li(t1, EXIT_MARKER_CLASS);
    a.store_word(t1, ret, 0);
    a.jmp("done");
    a.label("unarmed");
    a.li(ret, 0);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_exit_unwind`, which ends the program with the status in `_exit_status` and never
/// returns.
fn emit_unwind(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exit_unwind ---");
    emitter.label_global("__rt_exit_unwind");
    let mut a = Asm::new(emitter, "__rt_exit_unwind");
    let ret = a.ret;
    let status = a.arg(0);
    if a.e.target.arch == Arch::X86_64 {
        a.e.instruction("and rsp, -16");                                        // realign the stack for the calls below (this path never returns)
    }
    a.note("-- the exit replaces an exception that is still in flight --");
    abi::emit_load_symbol_to_reg(a.e, ret, "_exc_value", 0);
    a.bri(Cond::Eq, ret, 0, "marker");
    abi::emit_store_zero_to_symbol(a.e, "_exc_value", 0);
    a.call("__rt_decref_any");
    a.label("marker");
    a.li(status, EXIT_STATUS_UNCHANGED);
    a.call("__rt_exit_marker");
    a.bri(Cond::Eq, ret, 0, "plain");
    abi::emit_store_reg_to_symbol(a.e, ret, "_exc_value", 0);
    abi::emit_jump(a.e, "__rt_throw_current");

    a.note("-- no landing was armed: end the process without releasing its frames --");
    a.label("plain");
    abi::emit_shutdown_functions_call(a.e, false);
    a.call("__rt_ob_flush_all");
    abi::emit_load_symbol_to_reg(a.e, status, "_exit_status", 0);
    a.call("__rt_run_exit_hook");
    abi::emit_load_symbol_to_reg(a.e, ret, "_exit_status", 0);
    abi::emit_exit_with_result_reg(a.e);
}

/// Emits `__rt_exit_skip_finally`: throws the exit marker on when it is in flight, and returns
/// for every other exception. PHP runs no `finally` block for `exit()`.
fn emit_skip_finally(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exit_skip_finally ---");
    emitter.label_global("__rt_exit_skip_finally");
    let mut a = Asm::new(emitter, "__rt_exit_skip_finally");
    let [t0, ..] = a.t;
    abi::emit_load_symbol_to_reg(a.e, t0, "_exc_value", 0);
    a.bri(Cond::Eq, t0, 0, "run");
    a.load_word(t0, t0, 0);
    a.bri(Cond::Ne, t0, EXIT_MARKER_CLASS, "run");
    abi::emit_jump(a.e, "__rt_throw_current");
    a.label("run");
    abi::emit_return(a.e);
}

/// Emits `__rt_exit_note_caught(exception)`, which a boundary around a destructor calls with what
/// it caught: an exit marker while `{main}` releases its variables stops the later destructors.
///
/// The argument is in the integer result register. A leaf that changes only scratch registers.
fn emit_note_caught(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exit_note_caught ---");
    emitter.label_global("__rt_exit_note_caught");
    let mut a = Asm::new(emitter, "__rt_exit_note_caught");
    let [t0, ..] = a.t;
    let ret = a.ret;
    a.bri(Cond::Eq, ret, 0, "done");
    a.load_word(t0, ret, 0);
    a.bri(Cond::Ne, t0, EXIT_MARKER_CLASS, "done");
    abi::emit_load_symbol_to_reg(a.e, t0, "_exit_phase", 0);
    a.bri(Cond::Eq, t0, 0, "done");
    abi::emit_store_reg_to_symbol(a.e, t0, "_exit_no_destructors", 0);
    a.label("done");
    abi::emit_return(a.e);
}

/// Emits `__rt_exit_land`, the first call of the landing in `{main}`: it resets the state the
/// abandoned frames left behind and settles the marker or the exception that was thrown.
///
/// `_ob_flushing` stays as it is: a drain in progress was ended by an output callback that called
/// `exit()`, and draining again would call it again.
fn emit_land(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: exit_land ---");
    emitter.label_global("__rt_exit_land");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_exit_land");
    let [t0, ..] = a.t;
    let ret = a.ret;
    abi::emit_load_symbol_to_reg(a.e, t0, EXIT_LANDING, 16);
    abi::emit_store_reg_to_symbol(a.e, t0, "_rt_diag_suppression", 0);
    for symbol in ["_exc_handler_top", "_debuginfo_guard", "_ob_in_handler", "_print_r_mode"] {
        abi::emit_store_zero_to_symbol(a.e, symbol, 0);
    }
    a.call("__rt_uncaught_settle");
    abi::emit_load_symbol_to_reg(a.e, t0, "_rt_shutdown_running", 0);
    a.bri(Cond::Eq, t0, 0, "landed");
    a.bri(Cond::Eq, ret, 0, "drop");
    abi::emit_load_symbol_to_reg(a.e, t0, "_exit_phase", 0);
    a.bri(Cond::Ne, t0, 0, "drop");
    a.note("-- the user's handler took what a shutdown function threw: the others still run --");
    abi::emit_shutdown_functions_call(a.e, true);
    a.jmp("landed");
    a.note("-- an exit() or a fatal report in a shutdown function drops the ones still queued --");
    a.label("drop");
    a.call("__rt_shutdown_release");
    a.label("landed");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Renders the helpers for one target.
    fn render(name: &str, pic: bool) -> String {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        emitter.pic_data_refs = pic;
        emit_exit_unwind(&mut emitter);
        emitter.output()
    }

    /// Every target publishes the marker before it throws, and only after the landing was checked.
    #[test]
    fn exit_checks_the_landing_before_throwing_its_marker_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for pic in [false, true] {
                let asm = render(name, pic);
                let landing = asm.find(EXIT_LANDING).unwrap();
                let marker = asm.find("__rt_heap_alloc").unwrap();
                let throw = asm.find("__rt_throw_current").unwrap();
                assert!(landing < marker && marker < throw, "{name}, PIC={pic}");
                for label in ["__rt_exit_unwind", "__rt_exit_skip_finally", "__rt_exit_note_caught", "__rt_exit_land"] {
                    assert!(asm.contains(&format!("{label}:")), "{name}, PIC={pic}: {label}");
                }
            }
        }
    }
}
