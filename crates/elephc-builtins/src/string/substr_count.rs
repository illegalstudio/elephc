//! Purpose:
//! Home of the PHP `substr_count` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Matches php-src's signature `substr_count(string $haystack, string $needle,
//!   int $offset = 0, ?int $length = null): int`, so `$length` is declared `Mixed` to
//!   carry the nullable default while `$offset` stays a plain `int`.
//! - The typed runtime target carries `MAY_THROW`: an empty `$needle` and an `$offset`
//!   or `$length` that escapes the subject each raise a catchable `ValueError`, so the
//!   call must not be removable by dead-code elimination.


builtin! {
    contract: "substr_count",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::SubstrCount,
    ),
}
