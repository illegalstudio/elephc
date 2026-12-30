//! Purpose:
//! Emits the `__rt_iterable_unsupported_kind` runtime helper assembly for iterable unsupported kind.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()` via `crate::runtime::arrays`.
//!
//! Key details:
//! - Iterable helpers dispatch on runtime kind tags and must report unsupported shapes without corrupting iteration state.
//! - This helper is NOT the `foreach` non-iterable path. PHP warns and skips the loop for
//!   `foreach (false as $x)`, so those sites call `__rt_warn_foreach_non_iterable`
//!   (`crate::runtime::arrays::foreach_non_iterable_warning`) instead.
//!   What remains here are genuine elephc limitations — SPL iterator helpers and
//!   `IteratorIterator::__construct` receiving a shape the backend cannot lower — where
//!   aborting is the honest outcome.

use elephc_abi::abi;
use elephc_abi::emit::Emitter;
use elephc_core::platform::Arch;

/// Emits the `__rt_iterable_unsupported_kind` runtime helper.
///
/// Dispatches to the target-specific implementation. Currently only Linux x86_64
/// is distinguished; all other targets fall through to the ARM64 path.
///
/// # Behavior
/// Writes a fixed diagnostic message to stderr and exits the process with
/// status 70 (EX_SOFTWARE) to indicate a fatal runtime error.
///
/// # ABI
/// Input: `x0` is unused (caller does not preserve any payload in this register).
/// Output: never returns (process terminates).
pub fn emit_iterable_unsupported_kind(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_iterable_unsupported_kind_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: iterable_unsupported_kind ---");
    emitter.label_global("__rt_iterable_unsupported_kind");
    abi::emit_symbol_address(emitter, "x1", "_iterable_unsupported_kind_msg");  // load the page that contains the iterable runtime fatal message
    emitter.instruction("mov x2, #57");                                         // pass the fixed iterable runtime fatal message length to write()
    emitter.instruction("mov x0, #2");                                          // write diagnostics to stderr
    emitter.syscall(4);
    emitter.instruction("mov x0, #70");                                         // use EX_SOFTWARE as the process exit status
    emitter.syscall(1);
}

/// Linux x86_64 implementation of `__rt_iterable_unsupported_kind`.
///
/// Writes `_iterable_unsupported_kind_msg` to stderr (fd 2) via Linux `write()`
/// syscall, then exits with status 70 via Linux `exit()` syscall. Both the message
/// length (57 bytes) and exit status (70) are hardcoded constants.
fn emit_iterable_unsupported_kind_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: iterable_unsupported_kind ---");
    emitter.label_global("__rt_iterable_unsupported_kind");
    emitter.instruction("mov edi, 2");                                          // write diagnostics to the Linux stderr file descriptor
    abi::emit_symbol_address(emitter, "rsi", "_iterable_unsupported_kind_msg"); // point the Linux write() buffer register at the iterable fatal message
    emitter.instruction("mov edx, 57");                                         // pass the fixed iterable runtime fatal message length to write()
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // emit the iterable runtime fatal message before terminating
    emitter.instruction("mov edi, 70");                                         // use EX_SOFTWARE as the process exit status for consistency with the AArch64 path
    emitter.instruction("mov eax, 231");                                        // Linux x86_64 syscall 231 = exit_group
    emitter.instruction("syscall");                                             // terminate the process immediately after the iterable runtime fatal diagnostic
}
