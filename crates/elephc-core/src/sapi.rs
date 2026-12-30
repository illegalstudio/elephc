//! The single source of truth for the SAPI name baked into a compiled binary:
//! `PHP_SAPI` and `php_sapi_name()` both read it.

/// Returns the SAPI name for the selected compile mode.
pub const fn sapi_name(web: bool) -> &'static str {
    if web {
        "cli-server"
    } else {
        "cli"
    }
}
