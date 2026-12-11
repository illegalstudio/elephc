//! Purpose:
//! Home of the internal `__elephc_ini_assert_get` builtin: reads `zend.assertions` or an
//! `assert.*` directive for the injected `ini_get()` and `ini_get_all()` wrappers.
//!
//! Called from:
//! - The shared ini prelude (`crate::shared_ini_prelude`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - The directive is an index: 0 `zend.assertions`, 1 `assert.active`, 2 `assert.bail`,
//!   3 `assert.warning`, 4 `assert.callback`, 5 `assert.exception`.
//! - Answers the text last stored by `ini_set()` or the startup text from `--ini` /
//!   `elephc.toml`, and null for an `assert.callback` that was never configured.

builtin! {
    contract: "__elephc_ini_assert_get",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcIniAssertGet,
    ),
}
