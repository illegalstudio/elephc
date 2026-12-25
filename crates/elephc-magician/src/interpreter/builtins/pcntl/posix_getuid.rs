//! Purpose:
//! Declares the Magician binding for `posix_getuid`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Eval returns the bridge's widened real user id.

eval_builtin! { contract: "posix_getuid", area: Pcntl, direct: Pcntl, values: Pcntl }
