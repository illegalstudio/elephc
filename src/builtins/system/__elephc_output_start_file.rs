//! Purpose:
//! Exposes the file the first output came from to the injected `headers_sent()`.
//!
//! Called from:
//! - `crate::response_prelude`, whose `headers_sent()` declaration reads it.
//!
//! Key details:
//! - Empty while no output was sent, or when `flush()` sent the headers first.
//! - Never PHP-visible (`internal: true`).

use super::core_support::core_builtin_home;
core_builtin_home!("__elephc_output_start_file", OutputStartFile);
