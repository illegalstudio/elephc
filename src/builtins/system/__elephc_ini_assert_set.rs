//! Purpose:
//! Home of the internal `__elephc_ini_assert_set` builtin: moves `zend.assertions` or an
//! `assert.*` directive for the injected `ini_set()`, `ini_alter()` and `ini_restore()`
//! wrappers.
//!
//! Called from:
//! - The shared ini prelude (`crate::shared_ini_prelude`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - The directive index is `__elephc_ini_assert_get`'s; adding 8 restores the startup value
//!   instead, and only when the program changed the directive, as `ini_restore()` does.
//! - Runs php-src's handlers: the `assert.*` deprecations (`ini_set(): assert.active INI
//!   setting is deprecated`), the quantity diagnostic of `zend.assertions`, and its refusal to
//!   move to or from a negative value, which answers false and keeps the directive.

builtin! {
    contract: "__elephc_ini_assert_set",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcIniAssertSet,
    ),
}
