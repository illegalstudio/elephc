//! Purpose:
//! Defines the stack layout constants for EIR exception-handler slots.
//! Keeps try/catch frame offsets available to codegen and runtime emitters.
//!
//! Called from:
//! - `crate::codegen::frame` when reserving handler slots.
//! - `crate::codegen::lower_inst` when writing handler metadata.
//!
//! Key details:
//! - Offsets must stay synchronized with the runtime exception handler ABI.
//! - Every internal boundary pairs `_setjmp` with `_longjmp`, without saving signal masks.

use crate::codegen_support::emit::Emitter;

/// Size of the pre-allocated try handler slot.
///
/// The `jmp_buf` runs from [`TRY_HANDLER_JMP_BUF_OFFSET`] to 224 — glibc's is 200 bytes and Apple
/// AArch64's 192, so 24 + 200 is exactly the old size — and the filter counters are appended
/// ABOVE it. Growing the slot upwards is deliberate: the four PDO callback firewalls build a
/// record of this shape BY HAND and assert `next@0, survivor@8, diag@16, jmp_buf@24` at compile
/// time, so moving the `jmp_buf` to make room lower down would have rewritten four hand-rolled
/// frames to buy nothing. They simply do not save the fields past the `jmp_buf`.
pub(crate) const TRY_HANDLER_SLOT_SIZE: usize = 256;

/// Bytes of the record the unwinder itself reads: `next`, the survivor frame, the diagnostic
/// depth and the `jmp_buf` — everything below the filter counters.
///
/// A record built BY HAND (the PDO firewalls, the protected native callbacks) needs only this
/// prefix and may keep its own spills directly above it; the counters past it are saved and
/// republished by the owner of each record, never by the unwinder.
pub(crate) const TRY_HANDLER_NATIVE_RECORD_SIZE: usize = 224;

/// Offset within the try handler slot for the diagnostic depth field.
pub(crate) const TRY_HANDLER_DIAG_DEPTH_OFFSET: usize = 16;

/// Offset within the try handler slot for the `jmp_buf` field.
pub(crate) const TRY_HANDLER_JMP_BUF_OFFSET: usize = 24;

/// Offset within the try handler slot for the `php://filter` suppression depth.
pub(crate) const TRY_HANDLER_FILTER_SUPPRESSION_OFFSET: usize = 224;

/// Offset within the try handler slot for the filtered-open depth.
pub(crate) const TRY_HANDLER_FILTER_OPEN_DEPTH_OFFSET: usize = 232;

/// Offset within the try handler slot for the parked-hand-off depth.
pub(crate) const TRY_HANDLER_FILTER_PENDING_DEPTH_OFFSET: usize = 240;

/// The runtime depth counters a try handler saves on entry and republishes when it is left.
///
/// Every one of these is a counter some construct raises on the way in and gives back on the way
/// out, through a pop the `longjmp` out of a `throw` never reaches. `_rt_diag_suppression` has
/// been parked here since `@` learned to nest; the three filter counters leak by exactly the same
/// mechanism and were not, so an exception thrown out of a user wrapper's `stream_open` spent one
/// filtered-open frame and one parked hand-off per throw. Ten throws exhausted the eight-frame
/// bound, and past it `__rt_php_filter_suppress_begin` parks nothing and so opens no suppression
/// scope: the next FAILED filtered open let its inner opener speak, printing
/// `fopen(absent.txt): ... No such file or directory` where php prints one line naming the whole
/// `php://filter/...` URL.
///
/// Kept as a TABLE because four call sites save and restore this set — the compiled `try`, the
/// two eval helper boundaries and the runtime callable invoker — and a counter added to the set
/// at three of them would be this defect again, silent at the fourth.
pub(crate) const TRY_HANDLER_SAVED_DEPTHS: [(&str, usize); 4] = [
    ("_rt_diag_suppression", TRY_HANDLER_DIAG_DEPTH_OFFSET),
    ("_php_filter_suppression", TRY_HANDLER_FILTER_SUPPRESSION_OFFSET),
    ("_php_filter_open_depth", TRY_HANDLER_FILTER_OPEN_DEPTH_OFFSET),
    ("_php_filter_pending_depth", TRY_HANDLER_FILTER_PENDING_DEPTH_OFFSET),
];

/// Bytes in an owned-value cleanup activation, including its standard three-word prefix.
pub(crate) const EXCEPTION_GUARD_SLOT_SIZE: usize = 32;

/// Offset of the pure owner visitor in extended PHP and call-operand activation records.
pub(crate) const ACTIVATION_OWNER_VISITOR_OFFSET: usize = 40;

/// Offset of the transferred heap owner after the cleanup activation prefix.
pub(crate) const EXCEPTION_GUARD_OWNER_OFFSET: usize = 24;

impl Emitter {
    /// Saves an internal exception boundary without reading the signal mask.
    ///
    /// The caller supplies the jump-buffer pointer in C argument zero. All supported
    /// libcs expose `_setjmp` and its matching `_longjmp`; `bl_c` handles symbol spelling.
    /// PCNTL dispatch restores its own mask before the runtime resumes a handler.
    pub(crate) fn save_exception_handler(&mut self) {
        self.bl_c("_setjmp");
    }

    /// Resumes an internal boundary without overwriting deliberate signal-mask changes.
    ///
    /// The caller supplies the jump-buffer pointer and nonzero result in C arguments
    /// zero and one, after restoring PCNTL dispatch state and unwinding owned values.
    pub(crate) fn resume_exception_handler(&mut self) {
        self.bl_c("_longjmp");
    }
}
