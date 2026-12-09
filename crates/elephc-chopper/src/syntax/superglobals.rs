//! Purpose:
//! Names the PHP request superglobals the parser must recognize.
//!
//! Called from:
//! - `crate::syntax::parser::expr::prefix` and `crate::syntax::parser::expr::prefix_complex`, which
//!   refuse to bind a by-reference array element or capture to a request superglobal.
//!
//! Key details:
//! - The compiler's own `superglobals` module (`src/superglobals.rs`) keeps the same list for
//!   the `--web` runtime; the two must stay in sync (see `SUPERGLOBALS` there).

/// PHP request superglobals visible in every scope under `--web`.
pub const SUPERGLOBALS: &[&str] =
    &["_SERVER", "_GET", "_POST", "_COOKIE", "_REQUEST", "_ENV", "_FILES", "_SESSION"];

/// Returns true when `name` (without leading `$`) is a request superglobal.
pub fn is_superglobal(name: &str) -> bool {
    SUPERGLOBALS.contains(&name)
}
