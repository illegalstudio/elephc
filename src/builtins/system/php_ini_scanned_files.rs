//! Purpose:
//! Home of the PHP `php_ini_scanned_files` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - A compiled program scans no additional ini directory, so it answers `false`, as PHP
//!   does when no scan directory is configured.

builtin! {
    contract: "php_ini_scanned_files",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::PhpIniScannedFiles),
}
