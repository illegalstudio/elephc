//! Purpose:
//! Home of the internal `__elephc_phar_archive_valid` PHAR intrinsic: its declaration,
//! checker contract, and semantic target. Compiler-synthesized; not PHP-visible.
//!
//! Called from:
//! - The synthetic `Phar::unlinkArchive()` method body, which must verify the archive
//!   at a path is still a valid phar before attempting to delete it.
//!
//! Key details:
//! - Returns true when the path is missing (a new archive may be created) or the existing
//!   archive passes the current `phar.require_hash` policy; false when an existing archive
//!   fails signature validation.
//! - The bridge links `elephc_phar` because the validity probe lives in that crate.

builtin! {
    contract: "__elephc_phar_archive_valid",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcPharArchiveValid,
    ),
}
