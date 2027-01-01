//! Purpose:
//! Registers the shared `posix_fpathconf` contract.
//!
//! Called from:
//! - The builtin registry.
//!
//! Key details:
//! - Queries the host filesystem through the POSIX bridge.

builtin! {
    contract: "posix_fpathconf",
    semantics: crate::builtins::semantics::host_only_runtime_fn_semantics(
        crate::ir::RuntimeFnId::PosixFpathconf,
    ),
}
