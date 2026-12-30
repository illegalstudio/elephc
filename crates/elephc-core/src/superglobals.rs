//! Request-superglobal tables and predicates, shared by the compiler frontend and codegen.

use crate::value_model::PhpType;

thread_local! {
    /// Whether the compile in progress is a `--web` build.
    static COMPILING_FOR_WEB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Records whether the compile in progress is a `--web` build.
pub fn set_compiling_for_web(web: bool) {
    COMPILING_FOR_WEB.with(|cell| cell.set(web));
}

/// Returns true when the compile in progress is a `--web` build.
pub fn compiling_for_web() -> bool {
    COMPILING_FOR_WEB.with(std::cell::Cell::get)
}

/// PHP request superglobals visible in every scope under `--web`.
pub const SUPERGLOBALS: &[&str] =
    &["_SERVER", "_GET", "_POST", "_COOKIE", "_REQUEST", "_ENV", "_FILES", "_SESSION"];

/// Returns true when `name` (without leading `$`) is a request superglobal.
pub fn is_superglobal(name: &str) -> bool {
    SUPERGLOBALS.contains(&name)
}

/// The superglobals PHP's CLI SAPI has already populated when the script starts.
pub const CLI_POPULATED_SUPERGLOBALS: &[&str] =
    &["_SERVER", "_GET", "_POST", "_COOKIE", "_FILES", "_ENV", "_REQUEST"];

/// The shared type of every request superglobal: a string-keyed associative
/// array of heterogeneous (Mixed) values.
pub fn superglobal_type() -> PhpType {
    PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Mixed),
    }
}
