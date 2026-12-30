//! Purpose:
//! Home of the PHP `closelog` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_closelog` closes the C library's log and frees the prefix `openlog()` kept, so the
//!   next `syslog()` opens the log again as `php`, as in php-src.

use crate::builtins::semantics::runtime_fn_semantics;

builtin! {
    contract: "closelog",
    semantics: runtime_fn_semantics(crate::ir::RuntimeFnId::Closelog),
}
