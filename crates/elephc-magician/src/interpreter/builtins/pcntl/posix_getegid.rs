//! Purpose:
//! Declares the Magician binding for `posix_getegid`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Eval returns the bridge's widened effective group id.

eval_builtin! { contract: "posix_getegid", area: Pcntl, direct: Pcntl, values: Pcntl }
