//! Purpose:
//! Publishes the sodium prelude's Argon2 availability marker.
//!
//! Called from:
//! - `crate::sodium_prelude::declarations`.
//!
//! Key details:
//! - The core password prelude owns the Argon2 implementation and checks this marker to
//!   decide whether `PASSWORD_ARGON2I`/`PASSWORD_ARGON2ID` are available, matching PHP's
//!   build-time Argon2 availability.
//! - No public `password_*` function is declared here; bcrypt must never require sodium.

use elephc_chopper::syntax::parser::ast::Stmt;
use crate::synthetic_class::{e_bool, s_const};

/// Returns the availability marker consumed by the core password prelude.
pub fn helpers() -> Vec<Stmt> {
    vec![s_const("__ELEPHC_SODIUM_PASSWORD", e_bool(true))]
}
