//! Purpose:
//! Registers `memory_reset_peak_usage()` against the shared native heap counters.
//!
//! Called from:
//! - The builtin registry through `crate::system`.
//!
//! Key details:
//! - Uses a typed, target-aware runtime operation shared with eval.

builtin! {
    contract: "memory_reset_peak_usage",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::MemoryResetPeakUsage,
    ),
}
