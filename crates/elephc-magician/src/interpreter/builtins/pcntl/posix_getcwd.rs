//! Purpose:
//! Declares the Magician binding for PHP `posix_getcwd`.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Direct and by-value calls copy the PCNTL bridge's borrowed path bytes.

eval_builtin! { contract: "posix_getcwd", area: Pcntl, direct: Pcntl, values: Pcntl }
