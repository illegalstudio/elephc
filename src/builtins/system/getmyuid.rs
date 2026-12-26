//! Purpose:
//! Home of the PHP `getmyuid` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - php-src describes the running script file; a compiled program's script is its
//!   executable, so `getmyuid()` answers the user ID that owns the running program's executable (`st_uid`).
//! - `__rt_script_identity` stats the executable once per process, as php-src's
//!   `php_statpage()` stats the script once per request, and boxes the field, or `false`
//!   when it is negative (a failed stat leaves the inode and the time at -1).

builtin! {
    contract: "getmyuid",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Getmyuid),
}
