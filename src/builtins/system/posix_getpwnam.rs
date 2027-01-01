//! Purpose:
//! Registers the shared `posix_getpwnam` contract for native compilation.
//!
//! Called from:
//! - The declarative builtin registry.
//!
//! Key details:
//! - Uses the host POSIX account database through the PCNTL bridge.

builtin! {
    contract: "posix_getpwnam",
    semantics: crate::builtins::semantics::host_only_runtime_fn_semantics(
        crate::ir::RuntimeFnId::PosixGetpwnam,
    ),
}
