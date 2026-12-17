//! Purpose:
//! Home of the PHP `parse_ini_string` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_parse_ini_core` runs php-src's ini scanner and grammar natively and boxes the array
//!   it builds, or `false` after a syntax error or an invalid scanner mode, so the result is a
//!   fresh `Mixed`.
//! - The constants and `${name}` references of the text read tables the lowering emits from
//!   what the compilation knows: the program's global constants and its `get_cfg_var()`
//!   configuration (`crate::codegen::lower_inst::builtins::parse_ini`). Environment variables
//!   are read at run time.

builtin! {
    contract: "parse_ini_string",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::ParseIniString),
}
