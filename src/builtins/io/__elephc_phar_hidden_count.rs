//! Purpose:
//! Home of the internal `__elephc_phar_hidden_count` PHAR intrinsic: its declaration,
//! checker contract, and semantic target. Compiler-synthesized; not PHP-visible.
//!
//! Called from:
//! - The synthetic `Phar`/`PharData` `count()` body, which adds php's hidden `.phar/*`
//!   control entries of a tar or zip phar to the number of visible entries.
//!
//! Key details:
//! - Native phars and missing archives report 0.
//! - The bridge links `elephc_phar` because the count is derived from the parsed archive.

builtin! {
    contract: "__elephc_phar_hidden_count",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcPharHiddenCount,
    ),
}
