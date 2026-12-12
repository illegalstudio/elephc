//! Purpose:
//! Home of the internal `__elephc_ini_set_include_path` builtin: moves the `include_path`
//! directive for the injected `ini_set()`, `ini_alter()` and `ini_restore()` wrappers.
//!
//! Called from:
//! - The shared ini prelude arms (`crate::shared_ini_prelude::directive`).
//!
//! Key details:
//! - `internal: true`: never PHP-visible, so `function_exists()` does not report it.
//! - It shares `set_include_path()`'s runtime helper with one difference: php-src's
//!   `ini_set()` stores a value holding a NUL byte, while `set_include_path()` refuses it with
//!   a `ValueError`, so this entry skips the NUL check.
//! - Returns the previous value, or `false` for an empty path, which
//!   `OnUpdateStringUnempty` refuses.

builtin! {
    contract: "__elephc_ini_set_include_path",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcIniSetIncludePath,
    ),
}
