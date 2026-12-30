//! Purpose:
//! Declares which managed native catalog packages each Elephc bridge links
//! against, in the order the final program link must see them.
//!
//! Called from:
//! - `crate::pipeline::backend`, which turns the planned bridges into
//!   `NativeRequirement`s for the project's managed native packages.
//! - `crate::cli::capability_report`, so `--print-capabilities` names the
//!   packages a project must `elephc native add` before `--with-<name>` links.
//!
//! Key details:
//! - This table is the only place a bridge's native package is written down.
//!   The release probe (`scripts/verify-release-artifact.sh`) reads it back
//!   through `--print-capabilities`, so a bridge that gains a package here is
//!   prepared by the packaged-artifact probe without a second list to update.
//! - Table order is requirement order. The resolver then topologically sorts the
//!   resolved packages so every dependent archive precedes the dependencies it
//!   references, which matters when two bridges share zlib/OpenSSL. `curl` (whose
//!   catalog chain carries OpenSSL 3.5.8 for TLS) still stays ahead of
//!   `openssl-crypto` (a separate libcrypto 3.6.4 build) in this table.
//! - None of these packages has a system-library fallback.

/// Bridge library names paired with the managed native packages they link against.
pub const BRIDGE_NATIVE_PACKAGES: &[(&str, &[&str])] = &[
    // libcurl itself; the catalog splices in its openssl/zlib dependency chain.
    ("elephc_curl", &["curl"]),
    // The parser is libxml2, reached through the Elephc-owned C shim that the
    // managed package builds and archives next to `libxml2.a`.
    ("elephc_xml", &["libxml2"]),
    // The parser is libtidy, supplied by the managed catalog package.
    ("elephc_tidy", &["libtidy"]),
    // The bridge is a thin adapter over libgmp.
    ("elephc_gmp", &["gmp"]),
    // The bridge is a thin adapter over libsodium.
    ("elephc_sodium", &["libsodium"]),
    // The bridge is a thin adapter over libmagic; libmagic's regex backend is the managed
    // PCRE2 build, linked through the recipe's shim.
    ("elephc_fileinfo", &["libmagic", "pcre2"]),
    // The cipher bridge declares libcrypto's provider/EVP symbols without
    // linking them; the package's zlib dependency supplies `libz.a` after it.
    ("elephc_openssl", &["openssl-crypto"]),
    // The Intl bridge reaches ICU through the managed package's shim archive.
    ("elephc_intl", &["icu"]),
    // The archive bridge is a thin FFI layer over libzip; the catalog splices in
    // its bzip2/xz/zlib/OpenSSL dependency chain.
    ("elephc_pgsql", &["libpq"]),
    ("elephc_zip", &["libzip"]),
];

/// Returns the managed native packages a planned library set needs, in link order.
pub fn native_packages_for_libraries(link_libraries: &[String]) -> Vec<&'static str> {
    let mut packages = Vec::new();
    for (bridge, bridge_packages) in BRIDGE_NATIVE_PACKAGES {
        if !link_libraries.iter().any(|library| library == bridge) {
            continue;
        }
        for package in *bridge_packages {
            if !packages.contains(package) {
                packages.push(*package);
            }
        }
    }
    packages
}


