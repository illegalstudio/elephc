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

/// Ignore SIGPIPE for the whole process, the way the PHP CLI does.
///
/// Without this, writing to a socket whose peer has closed kills the program
/// with signal 13 before any output is flushed: `fwrite()` on a half-closed
/// connection terminated the process instead of returning a byte count.
///
/// `signal(2)` is called through libc so the platform picks its own sigaction
/// shim; SIGPIPE is 13 and SIG_IGN is 1 on both supported targets.
///
/// THE CALL GOES THROUGH `bl_c`, WHICH IS PLATFORM-AWARE. Writing the mnemonic by
/// hand once emitted `bl _signal` on the whole AArch64 arm — right on macOS, where C
/// symbols carry a leading underscore, and wrong on Linux, where the symbol is
/// `signal`. Every `--web` program then failed to link with
/// `undefined reference to '_signal'`, and a program with enough objects linked in
/// resolved it elsewhere and crashed at run time instead. The arch match now decides
/// only the ARGUMENT registers; the symbol name is never spelled per-arch.
pub fn emit_ignore_sigpipe(emitter: &mut Emitter) {
    emitter.comment("ignore SIGPIPE so a closed peer cannot kill the process");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x0, #13");                                 // SIGPIPE
            emitter.instruction("mov x1, #1");                                  // SIG_IGN
        }
        Arch::X86_64 => {
            emitter.instruction("mov edi, 13");                                 // SIGPIPE
            emitter.instruction("mov esi, 1");                                  // SIG_IGN
        }
    }
    emitter.bl_c("signal");
}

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
    emit_cdylib_exit_escape(emitter);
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
            emitter.instruction("mov x19, x0");                                 // stash the exit code in a callee-saved register (this path never returns)
            emitter.instruction("bl __rt_ob_flush_all");                        // drain still-active output buffers to stdout before terminating
            if emitter.exit_hook.is_some() {
                emitter.instruction("mov x0, x19");                             // the exit hook is told the exit status (review: it was told whatever the flush left)
            }
            emit_exit_hook(emitter);
            emitter.instruction("mov x0, x19");                                 // restore the exit code into the syscall argument register
            emitter.syscall(1);
        }
        (super::super::platform::Platform::Linux, Arch::X86_64) => {
            emitter.instruction("mov rbx, rax");                                // stash the exit code in a callee-saved register (this path never returns)
            emitter.instruction("and rsp, -16");                                // realign the stack for the flush call (this path never returns)
            emitter.instruction("call __rt_ob_flush_all");                      // drain still-active output buffers to stdout before terminating
            if emitter.exit_hook.is_some() {
                emitter.instruction("mov edi, ebx");                            // the exit hook is told the exit status (review: it was told whatever the flush left)
            }
            emit_exit_hook(emitter);
            emitter.instruction("mov edi, ebx");                                // move the stashed return value into the SysV exit argument register
            emitter.instruction("mov eax, 231");                                // Linux x86_64 syscall 231 = exit_group
            emitter.instruction("syscall");                                     // terminate the process with the bridge return code
        }
        (super::super::platform::Platform::MacOS, Arch::X86_64) => {
            panic!("process exit emission is not implemented yet for target macos-x86_64");
        }
        (super::super::platform::Platform::Windows, _) => {
            panic!("Windows target is not yet supported (see issue #379)");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Pins the SIGPIPE bootstrap call to the C symbol each PLATFORM actually exports.
    ///
    /// macOS prefixes C symbols with an underscore and Linux does not, so the mnemonic
    /// cannot be written per-ARCH. It was: the AArch64 arm emitted `bl _signal` for both
    /// platforms, which linked on macOS and broke every Linux program —
    /// `undefined reference to '_signal'` for a `--web` build, and a run-time crash once
    /// enough objects were linked for the name to resolve to something else. The local
    /// suite is macOS-only, so only CI could see it.
    #[test]
    fn the_sigpipe_call_uses_each_platforms_c_symbol() {
        for (target, expected) in [
            (Target::new(Platform::MacOS, Arch::AArch64), "bl _signal"),
            (Target::new(Platform::Linux, Arch::AArch64), "bl signal"),
            (Target::new(Platform::Linux, Arch::X86_64), "call signal"),
        ] {
            let mut emitter = Emitter::new(target);
            emit_ignore_sigpipe(&mut emitter);
            let asm = emitter.output();
            assert!(
                asm.contains(expected),
                "{target:?} must call the C symbol as `{expected}`:\n{asm}"
            );
            assert!(
                !asm.contains("_signal\n") || expected.contains("_signal"),
                "{target:?} must not emit the macOS-mangled name:\n{asm}"
            );
        }
    }
}
