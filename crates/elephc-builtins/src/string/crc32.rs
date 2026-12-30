//! Purpose:
//! Home of the PHP `crc32` builtin: declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No check hook needed: `returns: Int` expresses the return type inline and no
//!   bridge library is required (crc32 is a pure table-free computation in __rt_crc32).
//! - Arity (exactly 1 arg) is validated by the registry.


builtin! {
    contract: "crc32",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Crc32,
    ),
}
