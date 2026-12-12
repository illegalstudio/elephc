//! Purpose:
//! Emits `__rt_memory_fatal_report`, the report written when the allocator runs out of
//! `memory_limit`: php's `Allowed memory size of N bytes exhausted (tried to allocate M bytes)`
//! fatal with its source location, `Stack trace:` block and exit status 255.
//!
//! Called from:
//! - `__rt_heap_exhausted` (`runtime/arrays/heap_alloc.rs`) by tail branch, with the tried size in
//!   `x0` (AArch64) or `rax` (x86_64), after it has checked the re-entry guard.
//!
//! Key details:
//! - Reference PHP 8.5, measured with `php -n -d memory_limit=16M file.php`:
//!
//!   ```text
//!   (blank line)
//!   Fatal error: Allowed memory size of 16777216 bytes exhausted (tried to allocate 100000032 bytes) in /path/f.php on line 3
//!   Stack trace:
//!   #0 /path/f.php(3): str_repeat('x', 100000000)
//!   #1 {main}
//!   ```
//!
//!   Open output buffers are DISCARDED (not flushed, unlike an uncaught exception): php writes the
//!   report after dropping them. Destructors do not run and a user error handler is not called.
//! - This routine only prepares the state and composes the message in its own frame; the report
//!   itself (display_errors routing, location, trace, `error_get_last()` record, shutdown
//!   functions, flush, exit hook, exit 255) is the shared `__rt_fatal_report_message`.
//! - php restores the limit once the report is written. The shared report does the same: after
//!   recording the error it restores `_heap_limit` from `_heap_fail_limit` and clears
//!   `_heap_fatal_active`, so an allocation past the limit inside a shutdown function raises a
//!   second full report (php 8.5 prints one too); that report's exit tail finds the shutdown run
//!   in progress, skips the remaining callbacks and exits 255. Only an exhaustion while the
//!   report itself runs (`_heap_fatal_active` still set) takes the minimal stderr fallback.
//! - The location is the last diagnostic site published by compiled code (`_php_diagnostic_file` /
//!   `_php_diagnostic_line`, the same slots a `Warning: ... on line N` reads). It is omitted when no
//!   site was ever published rather than invented. Calls publish a site, and so do the allocating
//!   operations that are not calls (concatenation, interpolation, integer-to-string, array append):
//!   `publish_allocation_site` in `codegen/lower_inst/core_builtins/backtrace.rs` stores the line
//!   alone in a single-file module and skips a repeat of the same line within a basic block.
//!   Measured against the previous compiler: +0.5% to +0.95% instructions on a concat-heavy loop,
//!   +0.6% on an append loop, 0% on a call-heavy one.
//! - php lifts the limit while it reports; the equivalent here raises `_heap_limit` to `_heap_max`
//!   before anything is written. The configured limit is kept in `_heap_fail_limit` for the text
//!   and for the restore; it is `_heap_limit + _bridge_live`, because bridge charges lower the
//!   live ceiling (the restore installs it net of `_bridge_live` again). The routine itself
//!   allocates nothing (the recorder in the shared report does, which is why the limit is lifted
//!   first). The caller sets `_heap_fatal_active` first.
//! - Never returns. The trace walker reads `_exc_call_frame_top`, so frames only appear in modules
//!   that publish frame readers (the same condition as an uncaught exception's trace).

use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::{HEAP_FATAL_CLOSE, HEAP_FATAL_MIDDLE, HEAP_FATAL_PREFIX};
use crate::codegen_support::runtime::portable::Asm;
use crate::codegen_support::{abi, emit::Emitter};

/// Frame slot holding the exceeded limit.
const LIMIT: usize = 8;
/// Frame slot holding the tried allocation size.
const REQUEST: usize = 16;
/// Offset below the frame pointer of the 128-byte message buffer.
const BUFFER: usize = 160;
/// Frame size: the buffer, the two slots above it and the linkage.
const FRAME: usize = 176;
/// Bytes of `Fatal error: ` that the shared report prints itself.
const LABEL_LEN: u32 = 13;

/// Emits `__rt_memory_fatal_report` for the target architecture.
pub fn emit_memory_fatal_report(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: memory_fatal_report ---");
    emitter.label_global("__rt_memory_fatal_report");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("and rsp, -16");                                    // realign: this helper never returns
        emitter.instruction("sub rsp, 8");                                      // mimic the return address a call would have pushed
    }
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_memory_fatal_report");
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let scratch = [t4, t5, t0];
    let ret = a.ret;
    a.note("-- lift the limit and capture the facts the text needs; nothing below allocates --");
    abi::emit_store_reg_to_symbol(a.e, ret, "_heap_fail_request", 0);
    a.store(ret, REQUEST);
    abi::emit_load_symbol_to_reg(a.e, t2, "_heap_limit", 0);
    // The live ceiling is net of bridge charges: add them back to get the configured limit.
    abi::emit_load_symbol_to_reg(a.e, t3, "_bridge_live", 0);
    a.add(t2, t3);
    abi::emit_store_reg_to_symbol(a.e, t2, "_heap_fail_limit", 0);
    a.store(t2, LIMIT);
    abi::emit_load_symbol_to_reg(a.e, t2, "_heap_max", 0);
    abi::emit_store_reg_to_symbol(a.e, t2, "_heap_limit", 0);
    a.li(t2, 0);
    abi::emit_store_reg_to_symbol(a.e, t2, "_ob_level", 0);

    a.note("-- compose `Allowed memory size of N bytes exhausted (tried to allocate M bytes)` --");
    a.area(t1, BUFFER);
    a.li(t2, 0);
    a.symbol(t3, "_heap_fatal_prefix");
    a.addi(t3, LABEL_LEN);
    a.li(t4, (HEAP_FATAL_PREFIX.len() as u32 - LABEL_LEN) as i64);
    a.append_bytes(t1, t2, t3, t4, [t5, t0]);
    a.load(t3, LIMIT);
    a.append_decimal(t1, t2, t3, scratch);
    a.append_symbol(t1, t2, "_heap_fatal_middle", HEAP_FATAL_MIDDLE.len(), scratch);
    a.load(t3, REQUEST);
    a.append_decimal(t1, t2, t3, scratch);
    a.append_symbol(t1, t2, "_heap_fatal_close", HEAP_FATAL_CLOSE.len(), scratch);

    a.note("-- hand the message to the shared report (never returns) --");
    let (arg0, arg1) = (a.arg(0), a.arg(1));
    a.mov(arg1, t2);
    a.area(arg0, BUFFER);
    a.call("__rt_fatal_report_message");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};

    /// Every supported target lifts the limit before it composes or reports, drops the buffers,
    /// never allocates itself and hands the message to the shared report.
    #[test]
    fn memory_fatal_report_lifts_limit_then_reports_on_every_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_memory_fatal_report(&mut emitter);
            let asm = emitter.output();
            let lift = asm.find("_heap_max").expect("the arena size is read");
            let report = asm.find("__rt_fatal_report_message").expect("the shared report runs");
            assert!(lift < report, "{target:?}: the limit is lifted before the report");
            for needle in ["_heap_fail_limit", "_heap_fatal_close", "_ob_level"] {
                assert!(asm.contains(needle), "{target:?}: missing {needle}");
            }
            assert!(!asm.contains("__rt_heap_alloc"), "{target:?}: the routine must not allocate");
            assert!(!asm.contains("__rt_ob_flush_all"), "{target:?}: buffers are discarded, not flushed");
        }
    }
}
