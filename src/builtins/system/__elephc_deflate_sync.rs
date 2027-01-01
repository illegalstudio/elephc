//! Purpose:
//! Compresses one part of a raw deflate stream for the injected `ob_gzhandler()`.
//!
//! Called from:
//! - `crate::response_prelude`, whose `ob_gzhandler()` declaration sends one part per flush.
//!
//! Key details:
//! - The caller also uses `gzdeflate()`, which is what links zlib.
//! - Never PHP-visible (`internal: true`).

use super::core_support::core_builtin_home;
core_builtin_home!("__elephc_deflate_sync", DeflateSync);
