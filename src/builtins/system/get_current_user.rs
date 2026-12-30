//! Purpose:
//! Home of the PHP `get_current_user` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - php-src names the owner of the running script file, not the user the process runs as;
//!   a compiled program's script is its executable, so `__rt_get_current_user` looks up the
//!   executable's `st_uid` with `getpwuid_r()`. A failed stat or an unknown user answers `""`.

builtin! {
    contract: "get_current_user",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::GetCurrentUser),
}
