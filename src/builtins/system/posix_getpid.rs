//! Purpose:
//! Binds the PHP `posix_getpid` contract to the existing process-id runtime operation.
//!
//! Called from:
//! - The builtin registry during type checking and EIR lowering.
//!
//! Key details:
//! - The shared `getmypid` operation reads the process id on every call, including after fork.

builtin! {
    contract: "posix_getpid",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Getmypid,
    ),
}
