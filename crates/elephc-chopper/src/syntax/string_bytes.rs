//! Purpose:
//! Re-exports the shared PHP string-literal byte representation for the frontend.
//!
//! Called from:
//! - Lexer escape decoding in the syntax crate.
//!
//! Key details:
//! - The frontend and builtin contract share the same literal byte encoding.

pub use elephc_builtin_contract::string_literal::*;
