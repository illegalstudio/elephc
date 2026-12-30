//! Purpose:
//! Owns producer-side integration with a real PHP host, separately from extension hosting.
//!
//! Called from:
//! - PHP extension output integration and `tests/phpext_tests.rs`.
//!
//! Key details:
//! - Host headers and host Zend symbols remain authoritative.
//! - This module never links the replacement engine into a produced extension.

pub(crate) mod build;
pub(crate) mod embedded_headers;

/// The `php-config` a PHP extension build uses: `explicit` (the library's
/// `CompileOptions::php_config`) when given, otherwise `ELEPHC_PHPEXT_PHP_CONFIG`, otherwise
/// `php-config` from `PATH`.
pub(crate) fn php_config_path(explicit: Option<&std::path::Path>) -> std::path::PathBuf {
    explicit
        .map(std::path::Path::to_path_buf)
        .or_else(|| std::env::var_os("ELEPHC_PHPEXT_PHP_CONFIG").map(std::path::PathBuf::from))
        .unwrap_or_else(|| std::path::PathBuf::from("php-config"))
}
pub mod classes;
pub mod class_helpers;
pub mod class_registration;
pub mod constants;
pub mod constant_values;
mod constant_types;
mod constant_arrays;
mod producer;
mod prune;
mod flags;
mod probe;
mod registration;
mod scratch;
mod sdk;
pub(crate) mod state;
pub(crate) mod signature;

pub use registration::render_registration;
pub use constants::ExportedConstant;
pub use sdk::{HostBuild, PhpSdk};
