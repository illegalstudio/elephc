//! Purpose:
//! Registers the shared `posix_pathconf` contract.
//!
//! Called from:
//! - The builtin registry.
//!
//! Key details:
//! - Queries the host filesystem through the POSIX bridge.

builtin! {
    contract: "posix_pathconf",
    semantics: crate::builtins::semantics::host_only_runtime_fn_semantics(
        crate::ir::RuntimeFnId::PosixPathconf,
    ),
}
