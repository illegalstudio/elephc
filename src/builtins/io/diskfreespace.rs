//! Purpose:
//! Home of the PHP `diskfreespace` builtin: the registry-visible alias of `disk_free_space`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `diskfreespace` shares `disk_free_space`'s checker and typed runtime target (`RuntimeFnId::DiskFreeSpace`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "diskfreespace",
    check: super::disk_free_space::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::DiskFreeSpace,
    ),
}
