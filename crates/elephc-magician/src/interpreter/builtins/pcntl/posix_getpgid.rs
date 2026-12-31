//! Purpose:
//! Declares the Magician binding for `posix_getpgid`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Uses the same POSIX bridge as the compiled builtin.

eval_builtin! { contract: "posix_getpgid", area: Pcntl, direct: Pcntl, values: Pcntl }
