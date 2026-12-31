//! Purpose:
//! Home of the PHP `getlastmod` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - php-src describes the running script file; a compiled program's script is its
//!   executable, so `getlastmod()` answers the last modification time of the running program's executable (`st_mtime`).
//! - `__rt_script_identity` stats the executable once per process, as php-src's
//!   `php_statpage()` stats the script once per request, and boxes the field, or `false`
//!   when it is negative (a failed stat leaves the inode and the time at -1).

builtin! {
    contract: "getlastmod",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Getlastmod),
}
