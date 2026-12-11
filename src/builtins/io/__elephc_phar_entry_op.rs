//! Purpose:
//! Home of the internal `__elephc_phar_entry_op` PHAR intrinsic: its declaration, checker
//! contract, and semantic target. Compiler-synthesized; not PHP-visible.
//!
//! Called from:
//! - The synthetic `Phar`/`PharData` `offsetGet()`, `offsetSet()`, `addFromString()`,
//!   `offsetUnset()` and `delete()` bodies, through `crate::builtins::registry`.
//!
//! Key details:
//! - The request packs an op byte, the archive path, the raw entry name and any contents; the
//!   answer is `.` plus a payload, `!` plus an exception class letter and php's message, or
//!   empty (see `elephc_phar::entry_op`).
//! - The bridge links `elephc_phar` because the manifest loader and writers live in that crate.

builtin! {
    contract: "__elephc_phar_entry_op",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcPharEntryOp,
    ),
}
