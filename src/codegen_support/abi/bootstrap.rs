//! Purpose:
//! Emits process bootstrap snippets that move OS-provided values into compiler-managed locations.
//! Provides small target-aware helpers for heap debug setup, frame copying, and process exit.
//!
//! Called from:
//! - `crate::codegen::block_emit`, top-level prologues, and runtime fatal emitters.
//!
//! Key details:
//! - Register choices must match the platform entry convention before normal PHP frame setup begins.
//! - Process exits first escape an active cdylib boundary so embedding hosts survive fatal paths.

use crate::codegen_support::{emit::Emitter, platform::Arch};

use super::{
    emit_load_int_immediate, emit_store_reg_to_symbol, process_argc_reg, process_argv_reg,
    temp_int_reg,
};

/// Store OS-provided argc and argv into global symbols.
///
/// `envp`, the third `main` argument, is deliberately NOT captured. It was, and
/// it was wrong: libc may reallocate the entry vector when `putenv` adds a
/// variable, so the startup pointer becomes a stale snapshot of an environment
/// the program has since changed. `getenv()` reads the live `environ` instead —
/// see `runtime::system::getenv_all`.
pub fn emit_store_process_args_to_globals(emitter: &mut Emitter) {
    emit_store_reg_to_symbol(emitter, process_argc_reg(emitter.target), "_global_argc", 0);
    emit_store_reg_to_symbol(emitter, process_argv_reg(emitter.target), "_global_argv", 0);
}

/// Set the heap debug flag to 1 in global symbol storage.
pub fn emit_enable_heap_debug_flag(emitter: &mut Emitter) {
    let scratch = temp_int_reg(emitter.target);
    emit_load_int_immediate(emitter, scratch, 1);
    emit_store_reg_to_symbol(emitter, scratch, "_heap_debug_enabled", 0);
}

/// Set the web heap-guard flag to 1 in global symbol storage.
///
/// Enables the cheap small-bin double-free detection in `--web` builds without the
/// expensive per-allocation free-list validation that `--heap-debug` also turns on.
/// A detected double free routes to `__rt_heap_debug_fail`, which writes the diagnostic
/// and `_exit(1)`s the worker so the prefork master respawns it, containing the
/// corruption to a single request rather than aborting the whole server.
pub fn emit_enable_web_heap_guard_flag(emitter: &mut Emitter) {
    let scratch = temp_int_reg(emitter.target);
    emit_load_int_immediate(emitter, scratch, 1);
    emit_store_reg_to_symbol(emitter, scratch, "_web_heap_guard_enabled", 0);
}

/// Copy the current frame pointer into the destination scratch register.
#[cfg(test)]
pub fn emit_copy_frame_pointer(emitter: &mut Emitter, dest: &str) {
    emitter.instruction(&format!(                                               // copy the current frame pointer into the requested scratch register
        "mov {}, {}",
        dest,
        super::registers::frame_pointer_reg(emitter)
    ));
}

/// Emit a process-exit sequence, or escape through an active cdylib boundary.
///
/// # Arguments
/// - `code`: the exit code visible to the OS; must fit in the target's exit register.
///
/// # Platform behavior
/// - **macOS ARM64**: loads `code` into `x0` and invokes syscall 1 (`sys_exit`).
/// - **Linux ARM64**: loads `code` into `x0` and invokes syscall 94 (`exit_group`).
/// - **Linux x86_64**: loads `code` into `edi` and invokes syscall 231 (`exit_group`).
/// - **macOS x86_64**: panics — not yet implemented.
///
/// Executable mode never returns. An active cdylib boundary records
/// `ELEPHC_STATUS_RUNTIME_FAILURE` and unwinds through `__rt_throw_current` instead.
///
/// Functions queued by `register_shutdown_function()` run first, before the output buffers are
/// flushed, as php-src runs them for `exit()` and fatal errors; a run already in progress makes
/// that call return at once, so `exit()` inside a shutdown function skips the rest.
pub fn emit_exit(emitter: &mut Emitter, code: u32) {
    if emitter.cdylib_boundary {
        emit_cdylib_exit_escape(emitter);
        emit_inline_process_exit(emitter, code);
        return;
    }
    match (emitter.target.platform, emitter.target.arch) {
        (super::super::platform::Platform::MacOS, Arch::AArch64)
        | (super::super::platform::Platform::Linux, Arch::AArch64) => {
            emitter.instruction(&format!("mov x0, #{}", code));                 // load the requested process exit code into the helper's argument register
            emitter.instruction(&format!("b {}", EXIT_CODE_HELPER));            // tail into the shared flush-and-exit tail (this path never returns)
        }
        (super::super::platform::Platform::Linux, Arch::X86_64) => {
            emitter.instruction(&format!("mov edi, {}", code));                 // load the requested process exit code into the helper's argument register
            emitter.instruction(&format!("jmp {}", EXIT_CODE_HELPER));          // tail into the shared flush-and-exit tail (this path never returns)
        }
        (super::super::platform::Platform::MacOS, Arch::X86_64) => {
            panic!("process exit emission is not implemented yet for target macos-x86_64");
        }
        (super::super::platform::Platform::Windows, _) => {
            panic!("Windows target is not yet supported (see issue #379)");
        }
    }
}

/// Which part of a fatal diagnostic a call to `__rt_fatal_write` carries.
#[derive(Clone, Copy)]
pub enum FatalPiece {
    /// The whole message, with or without php's leading framing newline.
    Whole = 0,
    /// The first piece of a diagnostic written in several parts; it carries its own newline.
    Head = 1,
    /// A later piece, written as it is.
    Tail = 2,
}

/// Calls `__rt_fatal_write` for the text already in the first two argument registers
/// (pointer, length), declaring which `piece` of a diagnostic it is.
pub fn emit_fatal_write_call(emitter: &mut Emitter, piece: FatalPiece) {
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("mov x2, #{}", piece as u8)), // the piece kind
        Arch::X86_64 => emitter.instruction(&format!("mov edx, {}", piece as u8)),  // the piece kind
    }
    super::emit_call_label(emitter, "__rt_fatal_write");
}

/// Displays the fatal diagnostic literal at `label` (`len` bytes) the way php's `display_errors`
/// says, through the shared `__rt_fatal_write` routine: stdout by default, stderr for
/// `display_errors=stderr`, nowhere for `0`. Every fatal site uses this instead of a raw
/// `write(2, ...)`. Control returns; the site ends with [`emit_exit`], which also drains the
/// output buffers the stdout form may still sit in.
pub fn emit_fatal_write(emitter: &mut Emitter, label: &str, len: usize) {
    emit_fatal_write_piece(emitter, label, len, FatalPiece::Whole);
}

/// [`emit_fatal_write`] for one piece of a diagnostic written in several parts.
pub fn emit_fatal_write_piece(emitter: &mut Emitter, label: &str, len: usize, piece: FatalPiece) {
    match emitter.target.arch {
        Arch::AArch64 => {
            super::emit_symbol_address(emitter, "x0", label);
            emitter.instruction(&format!("mov x1, #{}", len));                  // pass the fatal diagnostic byte length
        }
        Arch::X86_64 => {
            super::emit_symbol_address(emitter, "rdi", label);
            emitter.instruction(&format!("mov esi, {}", len));                  // pass the fatal diagnostic byte length
        }
    }
    emit_fatal_write_call(emitter, piece);
}

/// [`emit_fatal_write`] for a fatal that may strike with almost no stack or memory left
/// (stack overflow, array size limits): the leaf `__rt_fatal_write_raw` writes straight to the
/// descriptor the display mode names, without a frame, an allocation or the echo layer.
pub fn emit_fatal_write_raw(emitter: &mut Emitter, label: &str, len: usize) {
    match emitter.target.arch {
        Arch::AArch64 => {
            super::emit_symbol_address(emitter, "x0", label);
            emitter.instruction(&format!("mov x1, #{}", len));                  // pass the fatal diagnostic byte length
            emitter.instruction("mov x2, #0");                                  // a whole message
        }
        Arch::X86_64 => {
            super::emit_symbol_address(emitter, "rdi", label);
            emitter.instruction(&format!("mov esi, {}", len));                  // pass the fatal diagnostic byte length
            emitter.instruction("xor edx, edx");                                // a whole message
        }
    }
    super::emit_call_label(emitter, "__rt_fatal_write_raw");
}

/// [`emit_fatal_write`] followed by the process exit with `code`.
pub fn emit_fatal_write_and_exit(emitter: &mut Emitter, label: &str, len: usize, code: u32) {
    emit_fatal_write(emitter, label, len);
    emit_exit(emitter, code);
}

/// The shared flush-and-exit tail every process-exit site branches to.
///
/// Not a mangled runtime symbol: it is reached by `b`/`jmp` from compiled code in the same object,
/// like the other `__rt_*` helpers.
pub(crate) const EXIT_CODE_HELPER: &str = "__rt_exit_code";

/// Emits the process-exit sequence in line, for the one caller that cannot share the helper.
///
/// A cdylib boundary prefixes the exit with [`emit_cdylib_exit_escape`], whose test-and-unwind
/// depends on the emitter's own boundary flag, so those sites are not the shared sequence.
fn emit_inline_process_exit(emitter: &mut Emitter, code: u32) {
    match (emitter.target.platform, emitter.target.arch) {
        (super::super::platform::Platform::MacOS, Arch::AArch64)
        | (super::super::platform::Platform::Linux, Arch::AArch64) => {
            emit_shutdown_functions_call(emitter, false);
            emitter.instruction("bl __rt_ob_flush_all");                        // drain still-active output buffers to stdout before terminating
            if emitter.exit_hook.is_some() {
                emitter.instruction(&format!("mov x0, #{}", code));             // the exit hook is told the exit status
            }
            emit_exit_hook(emitter);
            emitter.instruction(&format!("mov x0, #{}", code));                 // load the requested process exit code into the ABI return register
            emitter.syscall(1);
        }
        (super::super::platform::Platform::Linux, Arch::X86_64) => {
            emitter.instruction("and rsp, -16");                                // realign the stack for the flush call (this path never returns)
            emit_shutdown_functions_call(emitter, false);
            emitter.instruction("call __rt_ob_flush_all");                      // drain still-active output buffers to stdout before terminating
            if emitter.exit_hook.is_some() {
                emitter.instruction(&format!("mov edi, {}", code));             // the exit hook is told the exit status
            }
            emit_exit_hook(emitter);
            emitter.instruction(&format!("mov edi, {}", code));                 // load the requested process exit code into the SysV first-argument register
            emitter.instruction("mov eax, 231");                                // Linux x86_64 syscall 231 = exit_group
            emitter.instruction("syscall");                                     // terminate the process through the Linux x86_64 syscall ABI
        }
        (super::super::platform::Platform::MacOS, Arch::X86_64) => {
            panic!("process exit emission is not implemented yet for target macos-x86_64");
        }
        (super::super::platform::Platform::Windows, _) => {
            panic!("Windows target is not yet supported (see issue #379)");
        }
    }
}

/// Runs the functions `register_shutdown_function()` queued, through `__rt_shutdown_hook`.
///
/// `force` keeps draining a run already in progress; only the uncaught-exception dispatcher sets
/// it, after the user's exception handler, so the callbacks after a throwing one still run. The
/// stack must be 16-byte aligned, as for any runtime call.
pub fn emit_shutdown_functions_call(emitter: &mut Emitter, force: bool) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x0, #{}", u8::from(force)));      // keep draining a run in progress only when forced
            emitter.instruction("bl __rt_shutdown_hook");                       // run the register_shutdown_function() callbacks
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov edi, {}", u8::from(force)));      // keep draining a run in progress only when forced
            emitter.instruction("call __rt_shutdown_hook");                     // run the register_shutdown_function() callbacks
        }
    }
}

/// Calls the hosted-extension shutdown routine on a process-exit path, after output buffers are
/// flushed and before the exit syscall; emits nothing for a program that hosts no extension.
///
/// The routine is a C function that preserves the callee-saved registers the callers rely on
/// (`x19` / `rbx` carry the exit code across it), and the stack is already 16-byte aligned for
/// the flush call that precedes it.
pub fn emit_exit_hook(emitter: &mut Emitter) {
    let Some(symbol) = emitter.exit_hook.clone() else {
        return;
    };
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("bl {symbol}"));                       // run request and module shutdown of the hosted PHP extensions
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("call {symbol}"));                     // run request and module shutdown of the hosted PHP extensions
        }
    }
}

/// Emits [`EXIT_CODE_HELPER`]: drain the output buffers, then exit with the code in the argument
/// register.
///
/// One copy per module, branched to rather than called. Inlining this at every site that can
/// terminate cost 1,163,364 of the 29,113,610 lines the Symfony `--web` build emitted -- 4.0% of
/// the artifact for a sequence that differs only in the code.
///
/// The code has to survive the flush, so it is parked in a callee-saved register (x19 / rbx) the
/// helper is free to clobber: nothing returns through here.
pub fn emit_exit_code_helper(emitter: &mut Emitter) {
    // A target whose exit sequence is unimplemented emits no helper at all. `emit_exit` panics for
    // those, but only at a site that actually exits; this runs for EVERY module, so panicking here
    // would turn "unsupported target cannot exit" into "unsupported target cannot compile".
    if matches!(
        (emitter.target.platform, emitter.target.arch),
        (super::super::platform::Platform::MacOS, Arch::X86_64)
            | (super::super::platform::Platform::Windows, _)
    ) {
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: shared process-exit tail ---");
    emitter.label_global(EXIT_CODE_HELPER);
    match (emitter.target.platform, emitter.target.arch) {
        (super::super::platform::Platform::MacOS, Arch::AArch64)
        | (super::super::platform::Platform::Linux, Arch::AArch64) => {
            emitter.instruction("mov x19, x0");                                 // stash the exit code in a callee-saved register (this path never returns)
            emitter.instruction("bl __rt_ob_flush_all");                        // drain still-active output buffers to stdout before terminating
            emitter.instruction("mov x0, x19");                                 // the exit hook is told the exit status (review: it was told whatever the flush left)
            emitter.instruction("bl __rt_run_exit_hook");                       // the hook the program's entry published, if any: this helper lives in a runtime object shared by programs with and without hosted extensions
            emitter.instruction("mov x0, x19");                                 // restore the exit code into the syscall argument register
            emitter.syscall(1);
        }
        (super::super::platform::Platform::Linux, Arch::X86_64) => {
            emitter.instruction("mov rbx, rdi");                                // stash the exit code in a callee-saved register (this path never returns)
            emitter.instruction("and rsp, -16");                                // realign the stack for the flush call (this path never returns)
            emitter.instruction("call __rt_ob_flush_all");                      // drain still-active output buffers to stdout before terminating
            emitter.instruction("mov edi, ebx");                                // the exit hook is told the exit status (review: it was told whatever the flush left)
            emitter.instruction("call __rt_run_exit_hook");                     // the hook the program's entry published, if any: this helper lives in a runtime object shared by programs with and without hosted extensions
            emitter.instruction("mov edi, ebx");                                // move the stashed exit code into the SysV exit argument register
            emitter.instruction("mov eax, 231");                                // Linux x86_64 syscall 231 = exit_group
            emitter.instruction("syscall");                                     // terminate the process through the Linux x86_64 syscall ABI
        }
        (super::super::platform::Platform::MacOS, Arch::X86_64) => {
            panic!("process exit emission is not implemented yet for target macos-x86_64");
        }
        (super::super::platform::Platform::Windows, _) => {
            panic!("Windows target is not yet supported (see issue #379)");
        }
    }
}

/// Converts an otherwise process-fatal exit into a runtime boundary escape for cdylibs.
pub fn emit_cdylib_exit_escape(emitter: &mut Emitter) {
    if !emitter.cdylib_boundary {
        return;
    }
    match emitter.target.arch {
        Arch::AArch64 => {
            super::emit_load_symbol_to_reg(
                emitter,
                "x9",
                crate::codegen_support::cdylib::BOUNDARY_ACTIVE,
                0,
            );
            emitter.instruction("cbz x9, 991f");                                // preserve process exit when no host boundary is active
            super::emit_store_imm_to_symbol(
                emitter,
                crate::codegen_support::cdylib::BOUNDARY_STATUS,
                0,
                crate::codegen_support::cdylib::STATUS_RUNTIME_FAILURE as i64,
            );
            super::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
            emitter.instruction("b __rt_throw_current");                        // unwind the fatal path into the active host boundary
            emitter.label("991");
        }
        Arch::X86_64 => {
            super::emit_load_symbol_to_reg(
                emitter,
                "r10",
                crate::codegen_support::cdylib::BOUNDARY_ACTIVE,
                0,
            );
            emitter.instruction("test r10, r10");                               // distinguish an active host boundary from executable mode
            emitter.instruction("jz 991f");                                     // preserve process exit when no host boundary is active
            super::emit_store_imm_to_symbol(
                emitter,
                crate::codegen_support::cdylib::BOUNDARY_STATUS,
                0,
                crate::codegen_support::cdylib::STATUS_RUNTIME_FAILURE as i64,
            );
            super::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
            emitter.instruction("jmp __rt_throw_current");                      // unwind the fatal path into the active host boundary
            emitter.label("991");
        }
    }
}

/// Emit a process-exit sequence that uses the integer result register as the exit code.
///
/// Unlike `emit_exit`, which takes a constant, this routine exits with whatever
/// value a preceding call left in the target's integer result register (`x0` /
/// `rax`). Used by the `--web` process-entry stub to surface `elephc_web_run`'s
/// return value as the process exit code.
///
/// # Platform behavior
/// - **macOS ARM64 / Linux ARM64**: the return value already sits in `x0`; the
///   target invokes `sys_exit` on macOS or `exit_group` on Linux.
/// - **Linux x86_64**: moves `eax` (the C return value) into `edi` (the SysV exit
///   argument) and invokes syscall 231 (`exit_group`).
/// - **macOS x86_64**: panics — not in the supported target matrix.
///
/// This routine never returns to the calling code.
pub fn emit_exit_with_result_reg(emitter: &mut Emitter) {
    match (emitter.target.platform, emitter.target.arch) {
        (super::super::platform::Platform::MacOS, Arch::AArch64)
        | (super::super::platform::Platform::Linux, Arch::AArch64) => {
            emitter.instruction(&format!("b {}", EXIT_CODE_HELPER));            // the return value is already in x0, which is the helper's argument register
        }
        (super::super::platform::Platform::Linux, Arch::X86_64) => {
            emitter.instruction("mov edi, eax");                                // move the C return value into the helper's argument register
            emitter.instruction(&format!("jmp {}", EXIT_CODE_HELPER));          // tail into the shared flush-and-exit tail (this path never returns)
        }
        (super::super::platform::Platform::MacOS, Arch::X86_64) => {
            panic!("process exit emission is not implemented yet for target macos-x86_64");
        }
        (super::super::platform::Platform::Windows, _) => {
            panic!("Windows target is not yet supported (see issue #379)");
        }
    }
}
