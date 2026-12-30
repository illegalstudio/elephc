//! Purpose:
//! Home of the PHP `debug_zval_dump` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Like `var_dump`, it is variadic and returns `Void`; the backend renders each argument
//!   through the shared var_dump runtime in its reference-count mode (see
//!   `elephc_codegen_support::runtime::io::debug_zval`).


builtin! {
    contract: "debug_zval_dump",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::DebugZvalDump,
    ),
}
