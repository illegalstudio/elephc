//! Purpose:
//! Home of the PHP `strchr` builtin: the registry-visible alias of `strstr`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `strchr` shares `strstr`'s checker and typed runtime target (`RuntimeFnId::Strstr`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "strchr",
    check: super::strstr::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Strstr,
    ),
}
