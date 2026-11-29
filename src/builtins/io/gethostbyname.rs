//! Purpose:
//! Home of the PHP `gethostbyname` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `path_args` makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - No check hook: the common registry path infers the hostname argument and returns `Str`.


builtin! {
    contract: "gethostbyname",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Gethostbyname,
    ),
    path_args: crate::builtins::semantics::THROW_ARG_0,
}
