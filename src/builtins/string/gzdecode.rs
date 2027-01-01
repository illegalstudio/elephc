//! Purpose:
//! Home of the PHP `gzdecode` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The checker contract returns the `string|false` union for decompression failure.
//! - The typed runtime target declares the zlib system-library requirement.
//! - Argument and return types are supplied by the shared builtin contract.

builtin! {
    contract: "gzdecode",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Gzdecode,
    ),
}
