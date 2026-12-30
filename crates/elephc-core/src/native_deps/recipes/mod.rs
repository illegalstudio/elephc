//! Purpose:
//! Groups reviewed package-specific native source recipes.
//!
//! Called from:
//! - `crate::native_deps::recipe::CuratedRecipes`.
//!
//! Key details:
//! - Each recipe consumes only catalog constants and selected toolchain data.

pub(super) mod util;
pub mod bzip2;
pub mod curl;
pub mod gmp;
pub mod icu;
pub mod libssh2;
pub mod libtidy;
pub mod libxml2;
pub mod libmagic;
pub mod libpq;
pub mod libzip;
pub mod nghttp2;
pub mod oniguruma;
pub mod openssl;
pub mod openssl_crypto;
pub mod pcre2;
pub mod sodium;
pub mod xz;
pub mod zlib;
