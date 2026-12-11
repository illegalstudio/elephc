//! Purpose:
//! Home of the PHP `debug_zval_dump` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - Like `var_dump`, it is variadic and returns `Void`; the backend renders each argument
//!   through the shared var_dump runtime in its reference-count mode (see
//!   `crate::codegen_support::runtime::io::debug_zval`).


builtin! {
    contract: "debug_zval_dump",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::DebugZvalDump,
    ),
}
