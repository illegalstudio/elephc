//! Purpose:
//! The stream-wrapper names and warning wording the compiled openers and the Magician
//! interpreter share, so `fopen()`, `file_get_contents()` and `file()` word an unknown wrapper
//! the same way in AOT and eval code.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::data` (emits the scheme table and the warning pieces).
//! - `elephc_magician::stream_wrappers::open_failure_warnings`.
//!
//! Key details:
//! - A scheme outside `KNOWN_WRAPPER_SCHEMES` that no program registered makes php warn
//!   `<fn>(): Unable to find the wrapper "<scheme>" - did you forget ...` and then open the
//!   whole string as a plain file.

/// Schemes php (and elephc) serve without a user registration, in lowercase.
pub const KNOWN_WRAPPER_SCHEMES: [&str; 12] = [
    "file", "php", "data", "phar", "http", "https", "ftp", "ftps", "glob", "zip", "compress.zlib",
    "compress.bzip2",
];

/// Text between `Warning: <fn>(` and the scheme.
pub const UNKNOWN_WRAPPER_WARNING_MID: &str = "): Unable to find the wrapper \"";

/// Text after the scheme, including the line break `__rt_diag_warning` expects.
pub const UNKNOWN_WRAPPER_WARNING_END: &str =
    "\" - did you forget to enable it when you configured PHP?\n";

/// The full warning line for `function` and `scheme` as the interpreter prints it.
pub fn unknown_wrapper_warning(function: &str, scheme: &str) -> String {
    format!("Warning: {function}({UNKNOWN_WRAPPER_WARNING_MID}{scheme}{UNKNOWN_WRAPPER_WARNING_END}")
}

/// Whether `scheme` is one of the always-available wrappers (case-insensitive, like php).
pub fn is_known_wrapper_scheme(scheme: &str) -> bool {
    KNOWN_WRAPPER_SCHEMES
        .iter()
        .any(|known| known.eq_ignore_ascii_case(scheme))
}
