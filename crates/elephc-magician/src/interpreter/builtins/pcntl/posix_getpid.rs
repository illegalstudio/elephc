//! Purpose:
//! Declares the Magician binding for PHP `posix_getpid`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Eval reads the current process id, including in a forked child.

eval_builtin! { contract: "posix_getpid", area: Pcntl, direct: Pcntl, values: Pcntl }
