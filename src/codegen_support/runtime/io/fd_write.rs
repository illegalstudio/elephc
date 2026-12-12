//! Purpose:
//! Emits `__rt_fd_write`, the "write these bytes to a stream descriptor" entry used by
//! descriptor-writing builtins that emit their output in segments (e.g. `fputcsv`).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `__rt_fputcsv`'s field/separator/quote/newline write sites.
//!
//! Key details:
//! - Same ABI as `__rt_fwrite(fd, buf, len)`: fd/buf/len in x0/x1/x2 (AArch64) or
//!   rdi/rsi/rdx (x86_64); returns the byte count in x0/rax.
//! - Tail-calls `__rt_fwrite`, so every segment takes the same dispatch as `fwrite()`:
//!   phar:// write buffers, userspace wrappers, write filters, TLS sessions, and the
//!   logical position of a filtered read-ahead buffer (`__rt_ra_before_write`).
//! - Clobbers caller-saved registers; callers reload their state from the stack.

use crate::codegen_support::{abi, emit::Emitter};

/// Emits `__rt_fd_write(fd, buf, len) -> bytes_written` as a tail call into `__rt_fwrite`.
pub fn emit_fd_write(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fd_write ---");
    emitter.label_global("__rt_fd_write");
    // Cross-entry jumps must be unconditional so Mach-O keeps the separate atoms linked.
    abi::emit_jump(emitter, "__rt_fwrite");
}
