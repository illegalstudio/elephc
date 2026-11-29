//! Purpose:
//! Home of the PHP `clearstatcache` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `path_args` makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - No `check` hook is needed: `clearstatcache` is a pure-data builtin whose return
//!   type (`Void`) is fully determined by its declaration. The registry common path
//!   infers arguments and enforces arity before falling back to `returns`.
//! - PHP accepts up to 2 optional arguments; elephc has no stat cache but accepts
//!   and ignores them (matching legacy behavior).


builtin! {
    contract: "clearstatcache",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Clearstatcache,
    ),
    path_args: crate::builtins::semantics::THROW_ARG_1,
}
