//! Purpose:
//! Exposes whether the response headers are sent to the injected `headers_sent()`.
//!
//! Called from:
//! - `crate::response_prelude`, whose `headers_sent()` declaration reads it.
//!
//! Key details:
//! - The first nonempty terminal write or a web `flush()` sends them.
//! - Never PHP-visible (`internal: true`).

use super::core_support::core_builtin_home;
core_builtin_home!("__elephc_headers_sent", HeadersSent);
