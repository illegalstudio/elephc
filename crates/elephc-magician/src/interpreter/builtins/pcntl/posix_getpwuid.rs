//! Purpose:
//! Registers `posix_getpwuid` for Magician dispatch.
//!
//! Called from:
//! - The declarative eval builtin registry.
//!
//! Key details:
//! - Shares the POSIX account lookup bridge with native code.

eval_builtin! { contract: "posix_getpwuid", area: Pcntl, direct: Pcntl, values: Pcntl }
