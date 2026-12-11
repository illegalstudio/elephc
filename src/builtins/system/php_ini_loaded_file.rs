//! Purpose:
//! Home of the PHP `php_ini_loaded_file` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - A compiled program loads no php.ini (`--ini` and `elephc.toml` are build-time settings),
//!   so it answers `false`, as PHP does when it runs without a configuration file.

builtin! {
    contract: "php_ini_loaded_file",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PhpIniLoadedFile),
}
