//! Purpose:
//! Says which bridge archives the published bridge bundle of each target carries: every bridge
//! of the table for the three host targets, and the set that is cross-built for iOS on the two
//! iOS targets.
//!
//! Called from:
//! - `crate::bundles`, which packs, validates and resolves bundles against this list.
//!
//! Key details:
//! - The iOS set is declared once here. Gate tests hold `ci-build-ios.yml` and the release
//!   workflow's iOS bundle build to exactly this set, so a bridge added to one is not silently
//!   missing from the others.
//! - The curl-aware magician build ships as its own archive beside the plain one on the
//!   targets that carry the magician bridge.

use super::bridges::BRIDGES;
use crate::codegen::platform::Target;

/// Bridges cross-built for `ios-arm64` and `ios-sim-arm64`, by library name. The others either
/// have no iOS implementation (process control, System V IPC, FFI, the web server, the
/// embedded Zend engine) or have not been ported yet; a program that needs one fails to link
/// for iOS with a missing-bridge error naming it.
pub(super) const IOS_BRIDGE_LIBS: &[&str] = &[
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
pub(crate) struct BundleArchive {
    /// The `--with-<name>` suffix of the bridge.
    pub(crate) bridge: &'static str,
    /// The linker library name, `elephc_<name>`.
    pub(crate) lib_name: &'static str,
    /// The archive's file name, such as `libelephc_crypto.a`.
    pub(crate) file_name: String,
    /// The managed native packages a program linking this bridge also needs.
    pub(crate) native_packages: Vec<&'static str>,
}

/// The archives the bridge bundle of `target` carries, in table order.
pub(crate) fn bundle_archives(target: Target) -> Vec<BundleArchive> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Reads a workflow file of this checkout.
    fn workflow(rel: &str) -> String {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(root.join(rel)).unwrap_or_else(|error| panic!("read {rel}: {error}"))
    }

    /// The bridge crates the shell command starting at the first `start` in `text` names with
    /// `-p`, following `\` line continuations to the command's last line.
    fn built_crates(text: &str, start: &str, rel: &str) -> BTreeSet<String> {
        let from = text.find(start).unwrap_or_else(|| panic!("{rel} has no `{start}`"));
        let mut command = String::new();
        for line in text[from..].lines() {
            let line = line.trim_end();
            command.push_str(line.trim_end_matches('\\'));
            command.push(' ');
            if !line.ends_with('\\') {
                break;
            }
        }
        command
            .split_whitespace()
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|pair| pair[0] == "-p")
            .map(|pair| pair[1].to_string())
            .collect()
    }

    /// The crate names of the declared iOS bridge set.
    fn declared_ios_crates() -> BTreeSet<String> {
        BRIDGES
            .iter()
            .filter(|bridge| IOS_BRIDGE_LIBS.contains(&bridge.lib_name))
            .map(|bridge| bridge.crate_name.to_string())
            .collect()
    }

    /// Every declared iOS bridge exists in the table.
    #[test]
    fn ios_bridges_are_table_entries() {
        for lib in IOS_BRIDGE_LIBS {
            assert!(BRIDGES.iter().any(|bridge| bridge.lib_name == *lib), "{lib} is not a bridge");
        }
        assert_eq!(declared_ios_crates().len(), IOS_BRIDGE_LIBS.len());
    }

    /// CI cross-builds exactly the declared iOS set, so the iOS link jobs exercise every
    /// archive the iOS bundles ship and nothing they do not.
    #[test]
    fn ci_cross_builds_exactly_the_ios_bundle_set() {
        let rel = ".github/workflows/ci-build-ios.yml";
        let body = workflow(rel);
        let built = built_crates(&body, "cargo build --locked --target \"$triple\"", rel);
        assert_eq!(built, declared_ios_crates(), "{rel} drifted from IOS_BRIDGE_LIBS");
    }

    /// The release builds the iOS bundles from exactly the declared iOS set.
    #[test]
    fn release_builds_the_ios_bundles_from_the_declared_set() {
        let rel = ".github/workflows/release.yml";
        let body = workflow(rel);
        let built = built_crates(&body, "cargo build --locked --release --target \"$triple\"", rel);
        assert_eq!(built, declared_ios_crates(), "{rel} drifted from IOS_BRIDGE_LIBS");
    }

    /// A host bundle carries every bridge plus the curl-aware magician; an iOS bundle carries
    /// only the declared set.
    #[test]
    fn host_bundles_carry_every_bridge() {
        let host = bundle_archives(Target::parse("linux-x86_64").expect("target"));
        assert_eq!(host.len(), BRIDGES.len() + 1);
        assert!(host.iter().any(|archive| archive.file_name == "libelephc_magician_curl.a"));
        let ios = bundle_archives(Target::parse("ios-arm64").expect("target"));
        assert_eq!(ios.len(), IOS_BRIDGE_LIBS.len());
        assert!(ios.iter().all(|archive| IOS_BRIDGE_LIBS.contains(&archive.lib_name)));
    }
}
