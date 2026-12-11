//! Purpose:
//! Home of the PHP `get_cfg_var` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - A compiled program reads no php.ini, so its configuration is what `--ini` and the
//!   `[ini]` table of `elephc.toml` set at build time. The lowering emits that list into the
//!   program's data and `__rt_get_cfg_var` looks the name up: the last setting of a name wins,
//!   and an unknown name is `false`, as php-src's configuration hash answers.

builtin! {
    contract: "get_cfg_var",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::GetCfgVar),
}
