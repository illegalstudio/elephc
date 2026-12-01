//! Purpose:
//! Emits the `__rt_match_unhandled` runtime helper assembly for match unhandled.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - System helpers must preserve PHP-visible behavior while crossing libc, syscall, JSON, regex, and date formatter boundaries.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits the `__rt_match_unhandled` runtime helper for both AArch64 and x86_64.
///
/// This fatal handler writes a hardcoded error message to stderr and terminates the
/// process with exit code 70 (EX_SOFTWARE). It is invoked by generated code when a
/// match expression has no corresponding arm for a given discriminant value.
///
/// AArch64 path: uses syscall 4 (write), then `sys_exit` on macOS or `exit_group` on Linux.
/// x86_64 path: uses syscall 1 (write), then syscall 231 (`exit_group`).
pub fn emit_match_unhandled(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: match_unhandled ---");
    emitter.label_global("__rt_match_unhandled");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_fatal_write_and_exit(emitter, "_match_unhandled_msg", 34, 70);
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 8");                                  // keep the display call on the System V call boundary
            abi::emit_fatal_write_and_exit(emitter, "_match_unhandled_msg", 34, 70);
        }
    }
}
