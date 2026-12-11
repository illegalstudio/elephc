//! Purpose:
//! Home of the PHP `fputs` builtin: the registry-visible alias of `fwrite`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `fputs` shares `fwrite`'s checker and typed runtime target (`RuntimeFnId::Fwrite`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "fputs",
    check: super::fwrite::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Fwrite,
    ),
}
