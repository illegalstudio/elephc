//! Purpose:
//! Home of the PHP `gmp_rootrem` builtin: shared-contract binding and AOT semantics.
//!
//! Called from:
//! - `crate::registry` through the inventory submission below.
//!
//! Key details:
//! - Operand coercion and php-src diagnostics live in the injected GMP prelude helper.

builtin! {
    contract: "gmp_rootrem",
    semantics: crate::gmp::indexed_array_semantics(),
}
