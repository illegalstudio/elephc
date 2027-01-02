//! Purpose:
//! Tells the output-buffer runtime that the injected `ob_gzhandler()` started compressing.
//!
//! Called from:
//! - `crate::response_prelude`, whose `ob_gzhandler()` declaration calls it once per buffer.
//!
//! Key details:
//! - PHP then refuses to clean or remove the buffer, so no output follows the compressed stream.
//! - Never PHP-visible (`internal: true`).

use super::core_support::core_builtin_home;
core_builtin_home!("__elephc_ob_compression_started", ObCompressionStarted);
