//! Purpose:
//! Emits `__rt_ignore_sigpipe`, which sets the process `SIGPIPE` disposition to
//! `SIG_IGN` the way the PHP CLI does at startup, so a write to a closed pipe or
//! socket fails with `EPIPE` instead of killing the program.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//! - `crate::codegen::frame::emit_main_prologue()` (executables only) at process entry.
//!
//! Key details:
//! - `SIGPIPE` is 13 and `SIG_IGN` is 1 on every supported target (Darwin and Linux).
//! - Libraries (`cdylib`, `staticlib`, `phpext`) never call it: the host keeps its own
//!   disposition. `--web` servers ignore `SIGPIPE` inside the bridge crate.
//! - An ignored disposition survives `exec`, so `popen`/`proc_open`/`exec` children
//!   inherit it exactly as they inherit it from the PHP CLI.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Signal number of `SIGPIPE` on every supported target.
const SIGPIPE: u32 = 13;

/// `SIG_IGN` handler value on every supported target.
const SIG_IGN: u32 = 1;

/// Emits `__rt_ignore_sigpipe`: `signal(SIGPIPE, SIG_IGN)`. No arguments, no result;
/// clobbers only the caller-saved registers a libc call may clobber.
pub fn emit_ignore_sigpipe(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ignore_sigpipe (PHP CLI ignores SIGPIPE) ---");
    emitter.label_global("__rt_ignore_sigpipe");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the caller frame pointer and return address around the libc call
            emitter.instruction("mov x29, sp");                                 // establish this helper's frame pointer
            emitter.instruction(&format!("mov x0, #{}", SIGPIPE));              // signal number = SIGPIPE
            emitter.instruction(&format!("mov x1, #{}", SIG_IGN));              // handler = SIG_IGN, so broken-pipe writes report EPIPE
            emitter.bl_c("signal");                                             // install the ignored disposition for the whole process
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the caller frame pointer and return address
            emitter.instruction("ret");                                         // return to the process entry prologue
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer and realign rsp for the libc call
            emitter.instruction("mov rbp, rsp");                                // establish this helper's frame pointer
            emitter.instruction(&format!("mov edi, {}", SIGPIPE));              // signal number = SIGPIPE
            emitter.instruction(&format!("mov esi, {}", SIG_IGN));              // handler = SIG_IGN, so broken-pipe writes report EPIPE
            emitter.bl_c("signal");                                             // install the ignored disposition for the whole process
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return to the process entry prologue
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every supported target emits the helper and reaches libc `signal` with the
    /// platform C-symbol spelling and the SIGPIPE/SIG_IGN constants.
    #[test]
    fn test_ignore_sigpipe_emits_for_every_supported_target() {
        for (target, call, signo, handler) in [
            (Target::new(Platform::MacOS, Arch::AArch64), "bl _signal", "mov x0, #13", "mov x1, #1"),
            (Target::new(Platform::Linux, Arch::AArch64), "bl signal", "mov x0, #13", "mov x1, #1"),
            (Target::new(Platform::Linux, Arch::X86_64), "call signal", "mov edi, 13", "mov esi, 1"),
        ] {
            let mut emitter = Emitter::new(target);
            emit_ignore_sigpipe(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_ignore_sigpipe:"), "{target:?}: {asm}");
            assert!(asm.contains(call), "{target:?}: {asm}");
            assert!(asm.contains(signo), "{target:?}: {asm}");
            assert!(asm.contains(handler), "{target:?}: {asm}");
        }
    }
}
