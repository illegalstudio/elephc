//! Purpose:
//! Home of the PHP `tempnam` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `path_args` makes a NUL byte in the declared path/command arguments throw php's `ValueError`, through the shared registry lowering (`crate::builtins::semantics::PathArgument`).
//! - No `check` hook: `tempnam` is a pure-data builtin whose `Str` return type is
//!   fully determined by its declaration. The registry common path infers the
//!   arguments and enforces the exactly-2-argument arity before falling back to
//!   `returns`.


builtin! {
    contract: "tempnam",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Tempnam,
    ),
    path_args: crate::builtins::semantics::THROW_ARGS_0_1,
}
