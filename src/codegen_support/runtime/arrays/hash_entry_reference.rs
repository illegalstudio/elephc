//! Purpose:
//! Emits the hash-entry reference-cell helpers that back PHP reference sets stored in
//! associative-array entries: `__rt_hash_entry_make_reference`, `__rt_hash_entry_deref`,
//! `__rt_hash_iter_next_value`, `__rt_hash_iter_resync` and `__rt_hash_iter_resync_successor`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Memoir owns entry promotion, borrowed views and cursor recovery after relocation.
//! - A hash entry that joins a PHP reference set stores runtime value tag 11 with `value_lo`
//!   pointing at a managed reference cell (`REFERENCE_CELL_HEAP_KIND`) whose single payload word owns exactly
//!   one boxed Mixed value. `value_hi` is cleared; no interior table address ever escapes.
//! - `__rt_hash_entry_deref` is the borrowed value view of that layout and never allocates.
//! - `__rt_hash_iter_resync` re-derives an insertion-order cursor after the table was
//!   reallocated by growth or copy-on-write, using the last yielded key as the anchor.
//! - `__rt_hash_iter_resync_successor` resumes from the entry AFTER a named key, which is how a
//!   by-reference walk that already yielded the tail reaches an element appended afterwards.

use crate::codegen_support::callable_invoker_args::INVOKER_ARG_REF_CELL_TAG;
use crate::codegen_support::emit::Emitter;

#[cfg(test)]
use elephc_memoir::hash_entry_references::REFERENCE_CELL_VALUE_TAG;

/// Emits every hash-entry reference helper for the current target.
pub fn emit_hash_entry_reference(emitter: &mut Emitter) {
    elephc_memoir::hash_entry_references::emit(emitter);
    elephc_memoir::values::hash_iter::emit_value_and_resume_iterators(emitter);
}

/// Emits an inline borrowed hash payload view using the caller's live registers.
pub(super) fn emit_inline_entry_deref(
    emitter: &mut Emitter,
    done_label: &str,
    tag: &str,
    lo: &str,
    hi: &str,
) {
    elephc_memoir::hash_entry_references::emit_inline_entry_deref(emitter, done_label, tag, lo, hi);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::Target;

    /// Every supported target name, so a helper cannot regress to a single-architecture port.
    const SUPPORTED_TARGETS: [&str; 5] = [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ];

    /// Emits the hash-entry reference helpers for one target and returns the assembly text.
    fn emit_for(name: &str) -> String {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_hash_entry_reference(&mut emitter);
        emitter.output()
    }

    /// Pins that every supported target defines all managed entry-reference symbols.
    #[test]
    fn hash_entry_reference_defines_every_symbol_on_every_target() {
        for name in SUPPORTED_TARGETS {
            let asm = emit_for(name);
            for symbol in [
                "__rt_hash_entry_make_reference",
                "__rt_hash_entry_bind_reference",
                "__rt_hash_entry_deref",
                "__rt_hash_iter_next_value",
                "__rt_hash_iter_resync",
                "__rt_hash_iter_resync_successor",
            ] {
                assert!(asm.contains(symbol), "{name}: {symbol} missing");
            }
        }
    }

    /// Pins that promotion allocates a managed reference cell and stamps runtime value tag 11.
    #[test]
    fn make_reference_allocates_a_managed_cell_and_stamps_tag_eleven() {
        for name in SUPPORTED_TARGETS {
            let asm = emit_for(name);
            assert!(asm.contains("__rt_reference_cell_new"), "{name}");
            assert!(
                asm.contains(&format!("{REFERENCE_CELL_VALUE_TAG}")),
                "{name}: reference value tag missing"
            );
            assert!(
                asm.contains("__rt_hash_entry_make_reference_existing"),
                "{name}: promotion is not idempotent"
            );
        }
    }

    /// Pins that the dereferencing iterator layers the raw walk and the borrowed value view.
    #[test]
    fn hash_iter_next_value_chains_the_raw_walk_and_the_deref_helper() {
        for name in SUPPORTED_TARGETS {
            let asm = emit_for(name);
            let body = asm
                .split_once("__rt_hash_iter_next_value:")
                .unwrap()
                .1
                .split_once("__rt_hash_iter_resync")
                .unwrap()
                .0;
            assert!(body.contains("__rt_hash_iter_next"), "{name}");
            assert!(body.contains("__rt_hash_entry_deref"), "{name}");
        }
    }

    /// Pins that a resync reports done for a missing anchor and for an absent successor.
    #[test]
    fn hash_iter_resync_reports_done_for_a_missing_anchor_key() {
        for name in SUPPORTED_TARGETS {
            let asm = emit_for(name);
            assert!(asm.contains("__rt_hash_iter_resync_missing"), "{name}");
            assert!(asm.contains("__rt_hash_iter_resync_done"), "{name}");
            assert!(asm.contains("__rt_hash_get"), "{name}");
        }
    }

    /// Pins that the tail-successor resync probes the anchor and reports done when it vanished or
    /// stayed the tail, on every supported target.
    #[test]
    fn hash_iter_resync_successor_reports_done_for_a_vanished_or_final_anchor() {
        for name in SUPPORTED_TARGETS {
            let asm = emit_for(name);
            assert!(
                asm.contains("__rt_hash_iter_resync_successor_missing"),
                "{name}: missing-anchor arm absent"
            );
            let body = asm
                .split_once("__rt_hash_iter_resync_successor:")
                .unwrap()
                .1
                .split_once("__rt_hash_iter_resync_successor_missing:")
                .unwrap()
                .0;
            assert!(body.contains("__rt_hash_get"), "{name}: anchor probe absent");
            // The anchor's own successor is at entry offset 56, the same word the raw walk reads.
            let successor_load = if name == "linux-x86_64" {
                "QWORD PTR [r8 + 56]"
            } else {
                "[x4, #56]"
            };
            assert!(body.contains(successor_load), "{name}: successor load absent");
        }
    }
}
