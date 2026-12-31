//! Purpose:
//! Declares the Magician binding for `posix_getppid`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Uses the same POSIX bridge as the compiled builtin.

eval_builtin! { contract: "posix_getppid", area: Pcntl, direct: Pcntl, values: Pcntl }
