//! Purpose:
//! Re-exports the `$GLOBALS` alias model, which lives in `elephc_chopper::syntax::globals_array`
//! because the parser (now the `elephc-chopper` crate) rewrites `$GLOBALS['name']` to an alias.
//!
//! Called from:
//! - `crate::ast_usage`, `crate::ir_lower::context::LoweringContext`,
//!   `crate::ir_lower::function::collect_global_var_names` and `crate::types::checker`, which
//!   recognize and route the alias variable the parser produces.
//!
//! Key details:
//! - One implementation serves both the parser and the compiler passes; see the chopper module
//!   for the alias spelling and why it cannot collide with a PHP variable.

pub use elephc_chopper::syntax::globals_array::*;
