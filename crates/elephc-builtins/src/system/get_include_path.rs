//! Purpose:
//! Home of the PHP `get_include_path` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Reads the live `include_path` directive from the runtime global that `set_include_path()`,
//!   `ini_set()` and `ini_restore()` move; before any change it is the configured value, `.`
//!   unless `--ini include_path=...` or `elephc.toml` sets one.

builtin! {
    contract: "get_include_path",
    semantics: crate::semantics::runtime_fn_semantics(elephc_ir::RuntimeFnId::GetIncludePath),
}
