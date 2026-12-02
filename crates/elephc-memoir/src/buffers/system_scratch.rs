//! Purpose:
//! Declares fixed mutable byte storage used by date and timezone adapters.
//!
//! Called from:
//! - Fixed runtime data emission and the generated date/time runtime.
//!
//! Key details:
//! - The compiler retains timezone semantics while Memoir owns buffer geometry and symbols.

use crate::data::StaticStorage;

/// Scratch copy used while normalizing short ISO dates.
pub const STRTOTIME_ISO: StaticStorage = StaticStorage { symbol: "_strtotime_iso_buf", bytes: 64 };
/// Stable `TZ=` environment string handed to libc `putenv`.
pub const TIMEZONE_ENV: StaticStorage = StaticStorage { symbol: "_php_tz_env", bytes: 264 };
/// Temporary timezone copy preserved across `strtotime` parsing.
pub const TIMEZONE_SAVE: StaticStorage = StaticStorage { symbol: "_php_tz_save", bytes: 264 };
/// Length of the configured timezone identifier stored after `TZ=`.
pub const TIMEZONE_LENGTH: StaticStorage = StaticStorage { symbol: "_php_default_tz_len", bytes: 8 };
