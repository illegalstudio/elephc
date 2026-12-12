//! Purpose:
//! Home of the PHP `set_time_limit` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - php-src writes the decimal seconds to `max_execution_time`, so `ini_get()` reads them
//!   back, and restarts the CPU timer: `0`, a negative value or one above 999999999 removes the
//!   limit. It always answers `true`. When the timer expires the program ends with PHP's
//!   "Maximum execution time" fatal error and status 255.

builtin! {
    contract: "set_time_limit",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::SetTimeLimit),
}
