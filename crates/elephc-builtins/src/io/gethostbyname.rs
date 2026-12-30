//! Purpose:
//! Home of the PHP `gethostbyname` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::semantics::PathArgument`).
//! - No check hook: the common registry path infers the hostname argument and returns `Str`.


builtin! {
    contract: "gethostbyname",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Gethostbyname,
    ),
}
