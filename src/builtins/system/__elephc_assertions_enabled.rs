//! Purpose:
//! Home of the internal `__elephc_assertions_enabled` builtin: the run-time `zend.assertions`
//! guard of a compiled `assert()` call.
//!
//! Called from:
//! - `crate::assertions`, which rewrites `assert(...)` into
//!   `__elephc_assertions_enabled() ? assert(...) : true`.
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - Answers whether the live `zend.assertions` is above 0, so a program that sets it to 0
//!   skips its assertions and their arguments, as php-src's `ZEND_ASSERT_CHECK` does.

builtin! {
    contract: "__elephc_assertions_enabled",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcAssertionsEnabled,
    ),
}
