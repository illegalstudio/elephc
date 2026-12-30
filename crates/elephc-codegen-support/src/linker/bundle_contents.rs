//! Purpose:
//! Says which bridge archives the published bridge bundle of each target carries: every bridge
//! of the table for the three host targets, and the set that is cross-built for iOS on the two
//! iOS targets.
//!
//! Called from:
//! - `crate::bundles`, which packs, validates and resolves bundles against this list.
//!
//! Key details:
//! - The iOS set is declared once here. A gate test holds `ci-build-ios.yml`, which builds the
//!   archives for both CI and the release's iOS bundles, to exactly this set, so a bridge added
//!   to one is not silently missing from the other.
//! - The curl-aware magician build ships as its own archive beside the plain one on the
//!   targets that carry the magician bridge.

use super::bridges::BRIDGES;
use elephc_core::platform::Target;

/// Bridges cross-built for `ios-arm64` and `ios-sim-arm64`, by library name. The others either
/// have no iOS implementation (process control, System V IPC, FFI, the web server, the
/// embedded Zend engine) or have not been ported yet; a program that needs one fails to link
/// for iOS with a missing-bridge error naming it.
pub const IOS_BRIDGE_LIBS: &[&str] = &[
    "elephc_crypto",
    "elephc_curl",
    "elephc_xml",
    "elephc_tidy",
    "elephc_fileinfo",
    "elephc_gmp",
    "elephc_sodium",
    "elephc_password",
    "elephc_tokenizer",
    "elephc_phar",
    "elephc_tls",
    "elephc_uri",
    "elephc_zip",
    "elephc_ftp",
    "elephc_readline",
    "elephc_pgsql",
    "elephc_mbstring",
];

/// One archive a target's bridge bundle carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleArchive {
    /// The `--with-<name>` suffix of the bridge.
    pub bridge: &'static str,
    /// The linker library name, `elephc_<name>`.
    pub lib_name: &'static str,
    /// The archive's file name, such as `libelephc_crypto.a`.
    pub file_name: String,
    /// The managed native packages a program linking this bridge also needs.
    pub native_packages: Vec<&'static str>,
}

/// The archives the bridge bundle of `target` carries, in table order.
pub fn bundle_archives(target: Target) -> Vec<BundleArchive> {
    let mut archives = Vec::new();
    for bridge in BRIDGES {
        if target.is_ios() && !IOS_BRIDGE_LIBS.contains(&bridge.lib_name) {
            continue;
        }
        let native_packages = super::native_packages::native_packages_for_libraries(&[bridge
            .lib_name
            .to_string()]);
        archives.push(BundleArchive {
            bridge: bridge.flag_name,
            lib_name: bridge.lib_name,
            file_name: bridge.archive_filename(),
            native_packages: native_packages.clone(),
        });
        if bridge.lib_name == "elephc_magician" {
            archives.push(BundleArchive {
                bridge: bridge.flag_name,
                lib_name: bridge.lib_name,
                file_name: bridge.magician_curl_archive_filename(),
                native_packages,
            });
        }
    }
    archives
}


