//! Purpose:
//! Home of the PHP `is_writeable` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - The contract's `path_arguments` entry makes a NUL byte in the path argument answer `false` (php's null-byte refusal for read-only queries), through the shared registry lowering.
//! - No `check` hook is needed: `is_writeable` is a pure-data builtin whose return
//!   type (`Bool`) is fully determined by its declaration. The registry common path
//!   infers the argument and enforces arity before falling back to `returns`.
//! - `is_writeable` is an alias for `is_writable`; both share the same lowering.


builtin! {
    contract: "is_writeable",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::IsWriteable,
    ),
    requirements: crate::builtins::semantics::phar_stat_requirements,
}
