//! Purpose:
//! Declares the Magician binding for `posix_getgid`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Eval returns the bridge's widened real group id.

eval_builtin! { contract: "posix_getgid", area: Pcntl, direct: Pcntl, values: Pcntl }
