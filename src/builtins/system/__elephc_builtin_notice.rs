//! Purpose:
//! Raises an engine-level PHP notice from a compiler-provided prelude.
//!
//! Called from:
//! - Native extension preludes that deliver E_NOTICE through the active PHP handler.
//!
//! Key details:
//! - E_NOTICE reaches the active PHP handler and reporting mask through typed Core EIR.
//! - This internal alias never appears in the PHP-visible function catalog.

use super::core_support::core_builtin_home;
core_builtin_home!("__elephc_builtin_notice", BuiltinNotice);
