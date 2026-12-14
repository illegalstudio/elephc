//! Purpose:
//! Home of the PHP `assert_options` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Deprecated since PHP 8.3; the registry emits the function deprecation.
//! - `ASSERT_ACTIVE`, `ASSERT_BAIL`, `ASSERT_WARNING` and `ASSERT_EXCEPTION` answer the
//!   directive's previous value as an int and, given a value, set the directive from its string
//!   form, as `ini_set()` does but without the INI deprecation. `ASSERT_CALLBACK` answers the
//!   stored callback (or the startup `assert.callback` text, or null) and replaces it without
//!   touching the directive's text; `ir_lower::expr::assert_callback` binds the new callback
//!   after a direct call. Any other option throws `ValueError`.
//! - The lowering passes whether `$value` was given, since php tells an omitted value from an
//!   explicit null.

builtin! {
    contract: "assert_options",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::AssertOptions),
}
