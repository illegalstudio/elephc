//! Purpose:
//! Home of the PHP `key_exists` builtin: the registry-visible alias of `array_key_exists`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `key_exists` shares `array_key_exists`'s checker and typed runtime target (`RuntimeFnId::ArrayKeyExists`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "key_exists",
    check: super::array_key_exists::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayKeyExists,
    ),
}
