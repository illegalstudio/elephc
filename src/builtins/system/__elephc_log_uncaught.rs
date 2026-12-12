//! Purpose:
//! Home of the internal `__elephc_log_uncaught` builtin: writes the `log_errors` copy of an
//! uncaught exception's report and returns, without ending the request.
//!
//! Called from:
//! - The `--web` catch-all (`crate::web_prelude::web_wrap_stmt`) before it answers the request
//!   with a 500, so the failure reaches the server error log like `php -S`'s
//!   `PHP Fatal error:  Uncaught ...` line.
//!
//! Key details:
//! - `internal: true`: never PHP-visible.
//! - The report reads the live activation chain for its trace, which is the catch-all's frame
//!   by the time it runs: the trace of a deeper throw is not reproduced (`#0 {main}`).
//! - `WRITES_GLOBAL`: it routes the report writer and may write the log destination.

builtin! {
    contract: "__elephc_log_uncaught",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ElephcLogUncaught,
    ),
}
