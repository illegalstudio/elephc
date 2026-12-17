//! Purpose:
//! Defines the injected curated-recipe boundary and dispatches trusted package builds.
//!
//! Called from:
//! - Native artifact materialization after verified extraction.
//!
//! Key details:
//! - Recipe selection is compiled into Elephc and cannot be supplied by manifest or lock data.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::codegen_support::platform::Target;

use super::catalog::PackageVersion;
use super::error::{NativeError, NativeErrorKind};
use super::recipes::{
    bzip2, curl, gmp, icu, libmagic, libpq, libssh2, libtidy, libxml2, libzip, nghttp2,
    oniguruma, openssl, openssl_crypto, pcre2, sodium, xz, zlib,
};
use super::toolchain::NativeToolchain;

/// Immutable inputs to one trusted package recipe invocation.
pub struct RecipeRequest<'a> {
    pub package: &'a str,
    pub version: &'a PackageVersion,
    pub target: Target,
    pub source: &'a Path,
    pub staging_prefix: &'a Path,
    pub toolchain: &'a NativeToolchain,
    /// Final artifact prefixes (each containing `include/` and `lib/`) for every catalog
    /// dependency already materialized before this recipe runs, keyed by package name. Empty for
    /// packages with no `PackageVersion::dependencies`.
    pub dependency_prefixes: &'a BTreeMap<String, PathBuf>,
}

/// Injectable curated build executor used by production and network-free tests.
pub trait RecipeRunner {
    /// Produces every catalog-declared retained output below the staging prefix.
    fn build(&self, request: &RecipeRequest<'_>) -> Result<(), NativeError>;
}

/// Production dispatcher containing only reviewed built-in recipes.
pub struct CuratedRecipes;

/// Identifies one reviewed package recipe compiled into Elephc.
enum BuiltInRecipe {
    Oniguruma,
    Pcre2,
    Zlib,
    Openssl,
    OpensslCrypto,
    Nghttp2,
    Libssh2,
    Curl,
    Libxml2,
    Gmp,
    Sodium,
    Libmagic,
    Libtidy,
    Bzip2,
    Xz,
    Libzip,
    Icu,
    Libpq,
}

/// Resolves a package and immutable recipe revision to its built-in executor.
fn built_in_recipe(package: &str, revision: u32) -> Option<BuiltInRecipe> {
    match (package, revision) {
        ("oniguruma", 3) => Some(BuiltInRecipe::Oniguruma),
        ("pcre2", 16) => Some(BuiltInRecipe::Pcre2),
        ("zlib", 1) => Some(BuiltInRecipe::Zlib),
        ("openssl", 2) => Some(BuiltInRecipe::Openssl),
        ("openssl-crypto", 2) => Some(BuiltInRecipe::OpensslCrypto),
        ("nghttp2", 2) => Some(BuiltInRecipe::Nghttp2),
        ("libssh2", 2) => Some(BuiltInRecipe::Libssh2),
        ("curl", 4) => Some(BuiltInRecipe::Curl),
        ("libmagic", 13) => Some(BuiltInRecipe::Libmagic),
        ("libxml2", 11) => Some(BuiltInRecipe::Libxml2),
        ("gmp", 2) => Some(BuiltInRecipe::Gmp),
        ("libsodium", 1) => Some(BuiltInRecipe::Sodium),
        ("libtidy", 1) => Some(BuiltInRecipe::Libtidy),
        ("bzip2", 1) => Some(BuiltInRecipe::Bzip2),
        ("xz", 1) => Some(BuiltInRecipe::Xz),
        ("libpq", 2) => Some(BuiltInRecipe::Libpq),
        ("libzip", 1) => Some(BuiltInRecipe::Libzip),
        ("icu", 51) => Some(BuiltInRecipe::Icu),
        _ => None,
    }
}

impl RecipeRunner for CuratedRecipes {
    /// Dispatches by catalog package name and recipe revision.
    fn build(&self, request: &RecipeRequest<'_>) -> Result<(), NativeError> {
        match built_in_recipe(request.package, request.version.recipe_revision) {
            Some(BuiltInRecipe::Oniguruma) => oniguruma::build(request),
            Some(BuiltInRecipe::Pcre2) => pcre2::build(request),
            Some(BuiltInRecipe::Zlib) => zlib::build(request),
            Some(BuiltInRecipe::Openssl) => openssl::build(request),
            Some(BuiltInRecipe::OpensslCrypto) => openssl_crypto::build(request),
            Some(BuiltInRecipe::Nghttp2) => nghttp2::build(request),
            Some(BuiltInRecipe::Libssh2) => libssh2::build(request),
            Some(BuiltInRecipe::Curl) => curl::build(request),
            Some(BuiltInRecipe::Libmagic) => libmagic::build(request),
            Some(BuiltInRecipe::Libxml2) => libxml2::build(request),
            Some(BuiltInRecipe::Gmp) => gmp::build(request),
            Some(BuiltInRecipe::Sodium) => sodium::build(request),
            Some(BuiltInRecipe::Libtidy) => libtidy::build(request),
            Some(BuiltInRecipe::Bzip2) => bzip2::build(request),
            Some(BuiltInRecipe::Xz) => xz::build(request),
            Some(BuiltInRecipe::Libpq) => libpq::build(request),
            Some(BuiltInRecipe::Libzip) => libzip::build(request),
            Some(BuiltInRecipe::Icu) => icu::build(request),
            None => Err(NativeError::new(
                NativeErrorKind::Build,
                format!(
                    "no built-in recipe for {} revision {}",
                    request.package, request.version.recipe_revision
                ),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_deps::catalog;

    /// Verifies every current catalog recipe revision has a production dispatcher.
    #[test]
    fn current_catalog_recipe_revisions_have_dispatchers() {
        let names = catalog::known_names();
        for package in names.split(", ") {
            let version = catalog::version(package, None).expect("catalog version");
            assert!(
                built_in_recipe(package, version.recipe_revision).is_some(),
                "missing built-in recipe for {package} revision {}",
                version.recipe_revision
            );
        }
    }

    /// Verifies the revised PCRE2 shim is not reused under any previous recipe identity.
    ///
    /// Revision 4 added the name-table accessors the named-capture matches array is built from.
    /// Revision 5 rewrote `elephc_pcre2_v1_compile` to call `pcre2_compile()` directly instead of
    /// delegating to `pcre2_regcomp()`, so it can request PCRE2_EXTENDED, PCRE2_DOLLAR_ENDONLY,
    /// PCRE2_DUPNAMES, and PCRE2_NO_AUTO_CAPTURE — none of which pcre2posix.h's fixed REG_* cflag
    /// set can express. Revision 6 did the same to `elephc_pcre2_v1_exec`: `pcre2_regexec()`
    /// implements REG_STARTEND by ADVANCING the subject pointer, so `^` under the `m` modifier
    /// matched at every continuation of a global match instead of at line starts. The catalog's
    /// cache key is `(package, version, recipe_revision, source_sha256, target)`, which does NOT
    /// hash the embedded shim source, so reusing an older revision's identity after editing
    /// `pcre2_shim.c` silently links the STALE object: no error, just a shim that still lacks
    /// whatever the edit added. Revision 7 added `elephc_pcre2_v1_last_mark`, which is what
    /// `$matches['MARK']` is built from and what Symfony's dumped dynamic-route matcher reads.
    /// Revision 8 added `elephc_pcre2_v1_last_error`, php's `preg_last_error()` code, which a
    /// `/u` call reads to return false or null for a subject that is not valid UTF-8.
    /// Revision 9 caches compiled patterns for the life of the process, as php's PCRE cache does,
    /// so `elephc_pcre2_v1_free` no longer frees a pattern the cache holds.
    /// Revision 10 records why the last compile failed (`elephc_pcre2_v1_compile_warning`, php's
    /// `Compilation failed: ... at offset N`) and adds `elephc_pcre2_v1_last_error_msg`.
    /// Revision 12 merges the main-line and Symfony-branch shim edits (PCRE2_EXTENDED ordering,
    /// global-match progression, capture write-back) under one identity.
    /// Revision 13 reports a start offset past the subject as php's internal error and words the
    /// bracket-delimiter and NUL-modifier pattern warnings as php does.
    /// Revision 14 merges main's php-src delimiter and modifier parsing, its depth and heap limit
    /// error codes and the filter shim edits with the Symfony branch's under one identity.
    /// Revision 15 merges main's revision 11 change with this branch's revisions 11-14.
    /// Revision 16 merges main's revision 12 locale character-table guard with revision 15 under
    /// one identity.
    #[test]
    fn previous_pcre2_recipe_revisions_are_not_dispatched() {
        // Revision 16 merges main's revision 12 locale character-table guard with revision 15.
        for revision in 1..=15 {
            assert!(built_in_recipe("pcre2", revision).is_none(), "revision {revision}");
        }
        assert!(matches!(built_in_recipe("pcre2", 16), Some(BuiltInRecipe::Pcre2)));
    }

    /// Verifies the dispatcher recognizes curl and every library it links by exact catalog
    /// recipe revision, independent of `current_catalog_recipe_revisions_have_dispatchers`
    /// so this fails closed even if the catalog entries are ever added without their recipes.
    #[test]
    fn curl_and_its_dependency_recipe_revisions_have_dispatchers() {
        assert!(
            built_in_recipe("openssl", 2).is_some(),
            "missing built-in recipe for openssl revision 2"
        );
        assert!(
            built_in_recipe("nghttp2", 2).is_some(),
            "missing built-in recipe for nghttp2 revision 2"
        );
        assert!(
            built_in_recipe("libssh2", 2).is_some(),
            "missing built-in recipe for libssh2 revision 2"
        );
        assert!(
            built_in_recipe("curl", 4).is_some(),
            "missing built-in recipe for curl revision 4"
        );
    }

    /// Verifies the dispatcher recognizes libxml2 by its exact catalog recipe revision,
    /// independent of the catalog walk above, so it fails closed even if the catalog entry is
    /// ever present without its recipe.
    #[test]
    fn libxml2_recipe_revision_has_dispatcher() {
        assert!(
            built_in_recipe("libxml2", 11).is_some(),
            "missing built-in recipe for libxml2 revision 11"
        );
        assert!(built_in_recipe("libxml2", 1).is_none());
        assert!(built_in_recipe("libxml2", 2).is_none());
        assert!(built_in_recipe("libxml2", 3).is_none());
        assert!(built_in_recipe("libxml2", 4).is_none());
        assert!(built_in_recipe("libxml2", 5).is_none());
        assert!(built_in_recipe("libxml2", 6).is_none());
        assert!(built_in_recipe("libxml2", 7).is_none());
        assert!(built_in_recipe("libxml2", 8).is_none());
        assert!(built_in_recipe("libxml2", 9).is_none());
        assert!(built_in_recipe("libxml2", 10).is_none());
    }

    /// Verifies the dispatcher recognizes libgmp by its exact catalog recipe revision,
    /// and that the previous revision is not silently reused.
    #[test]
    fn gmp_recipe_revision_has_dispatcher() {
        assert!(
            built_in_recipe("gmp", 2).is_some(),
            "missing built-in recipe for gmp revision 2"
        );
        assert!(built_in_recipe("gmp", 1).is_none());
    }

    /// Verifies the dispatcher recognizes libzip and every compression/crypto recipe it
    /// depends on by exact catalog revision, and that no earlier revision is silently reused.
    #[test]
    fn libzip_and_its_dependency_recipe_revisions_have_dispatchers() {
        assert!(matches!(built_in_recipe("libzip", 1), Some(BuiltInRecipe::Libzip)));
        assert!(matches!(built_in_recipe("bzip2", 1), Some(BuiltInRecipe::Bzip2)));
        assert!(matches!(built_in_recipe("xz", 1), Some(BuiltInRecipe::Xz)));
        assert!(matches!(built_in_recipe("zlib", 1), Some(BuiltInRecipe::Zlib)));
        assert!(matches!(built_in_recipe("openssl", 2), Some(BuiltInRecipe::Openssl)));
        assert!(built_in_recipe("libzip", 2).is_none());
        assert!(built_in_recipe("bzip2", 2).is_none());
        assert!(built_in_recipe("xz", 2).is_none());
    }

    /// Verifies the HTTP/1.1-only curl build (revision 1, no nghttp2/libssh2 and a wall of
    /// `--disable-*` protocol flags) is not reused under the current artifact identity.
    #[test]
    fn previous_curl_recipe_revision_is_not_dispatched() {
        assert!(built_in_recipe("curl", 1).is_none());
        assert!(built_in_recipe("curl", 2).is_none());
        assert!(built_in_recipe("curl", 3).is_none());
    }

    /// Verifies the dependency recipes that used clang's unparseable iOS Simulator
    /// triple are not reused after switching their Autoconf host to the normalized ABI.
    #[test]
    fn previous_curl_dependency_recipe_revisions_are_not_dispatched() {
        assert!(built_in_recipe("nghttp2", 1).is_none());
        assert!(built_in_recipe("libssh2", 1).is_none());
    }
}
