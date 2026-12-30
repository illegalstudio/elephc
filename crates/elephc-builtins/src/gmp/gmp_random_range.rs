//! Purpose:
//! Home of the PHP `gmp_random_range` builtin: shared-contract binding and AOT semantics.
//!
//! Called from:
//! - `crate::registry` through the inventory submission below.
//!
//! Key details:
//! - Operand coercion and php-src diagnostics live in the injected GMP prelude helper.

builtin! {
    contract: "gmp_random_range",
    semantics: crate::gmp::object_semantics(),
}
