//! Purpose:
//! Home of the internal `__elephc_phar_has_entry` PHAR intrinsic: its declaration, checker
//! contract, and semantic target. Compiler-synthesized; not PHP-visible.
//!
//! Called from:
//! - The synthetic `Phar::offsetExists()` body, through `crate::registry`.
//!
//! Key details:
//! - The bridge answers as php's `offsetExists()` does: an exact manifest name (never one
//!   under `.phar`) or a virtual directory, without folding the name as a `phar://` open does.
//! - The bridge links `elephc_phar` because the manifest loader lives in that crate.

builtin! {
    contract: "__elephc_phar_has_entry",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ElephcPharHasEntry,
    ),
}
