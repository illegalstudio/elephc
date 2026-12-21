//! Purpose:
//! Builds the catalogued libsodium release as one static position-independent C archive.
//!
//! Called from:
//! - `crate::native_deps::recipe::CuratedRecipes` for libsodium recipe revision 1.
//!
//! Key details:
//! - `configure` generates `sodium/version.h`, so that retained header comes from the
//!   build tree while every other public header comes from the pristine source tree.
//! - The library is built without shared objects; `make` leaves the archive in
//!   `src/libsodium/.libs/libsodium.a` even for this static-only configuration.
//! - Cross builds pass the normalized Autoconf host, exactly like the GMP, zlib and
//!   PCRE2 recipes, because Apple SDK-qualified triples are not `config.sub` inputs.
//! - iOS builds disable libsodium's assembly, whose Darwin GOT-relative sequences the
//!   integrated assembler rejects for those platform variants; the C implementation is
//!   complete and every algorithm remains available.

use std::fs;
use std::path::Path;

use crate::codegen_support::platform::{AppleVariant, Target, TargetKind};

use super::super::error::NativeError;
use super::super::recipe::RecipeRequest;
use super::super::toolchain::run_checked;
use super::util::{copy_regular, require_regular};

/// Archive path `configure`/`make` leave in the build tree.
const CONFIGURED_ARCHIVE: &str = "src/libsodium/.libs/libsodium.a";
/// Archive name the recipe stages under the catalog's `lib/` directory.
const STAGED_ARCHIVE: &str = "libsodium.a";

/// Builds libsodium into the catalog-declared staging prefix.
pub fn build(request: &RecipeRequest<'_>) -> Result<(), NativeError> {
    let build = request.staging_prefix.join("build");
    let include = request.staging_prefix.join("include");
    let library = request.staging_prefix.join("lib");
    fs::create_dir_all(&build)
        .map_err(|error| NativeError::io("create libsodium build directory", &build, error))?;
    fs::create_dir_all(include.join("sodium"))
        .map_err(|error| NativeError::io("create libsodium include directory", &include, error))?;
    fs::create_dir_all(&library)
        .map_err(|error| NativeError::io("create libsodium library directory", &library, error))?;

    let configure = request.source.join("configure");
    require_regular("libsodium", &configure)?;
    let mut command = request.toolchain.command(Path::new("/bin/sh"));
    command
        .current_dir(&build)
        .arg(&configure)
        .args(configure_args(request.target));
    if request.target != Target::detect_host() {
        command.arg(format!("--host={}", request.toolchain.autoconf_host()));
    }
    run_checked(&mut command, "configure trusted libsodium recipe")?;

    let mut make = request.toolchain.command(Path::new("make"));
    make.current_dir(&build);
    run_checked(&mut make, "build trusted libsodium static library")?;

    copy_regular(
        "libsodium",
        &build.join(CONFIGURED_ARCHIVE),
        &library.join(STAGED_ARCHIVE),
    )?;

    for header in request.version.retained_headers {
        let Some(relative) = header.strip_prefix("include/") else {
            continue;
        };
        let generated = build.join("src/libsodium/include").join(relative);
        let source = if generated.is_file() {
            generated
        } else {
            request.source.join("src/libsodium/include").join(relative)
        };
        let destination = include.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| NativeError::io("create libsodium header directory", parent, error))?;
        }
        copy_regular("libsodium", &source, &destination)?;
    }

    let archive = library.join(STAGED_ARCHIVE);
    let mut inspect = request.toolchain.command(&request.toolchain.ar);
    inspect.arg("t").arg(&archive);
    run_checked(&mut inspect, "validate trusted libsodium static archive")?;
    fs::remove_dir_all(&build)
        .map_err(|error| NativeError::io("remove trusted libsodium build tree", &build, error))?;
    Ok(())
}

/// Returns the `configure` arguments for one target.
fn configure_args(target: Target) -> Vec<&'static str> {
    let mut args = vec![
        "--disable-shared",
        "--enable-static",
        "--with-pic",
        "--disable-dependency-tracking",
    ];
    if matches!(
        target.apple_variant,
        AppleVariant::IOS | AppleVariant::IOSSimulator
    ) {
        args.push("--disable-asm");
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Arch, Platform};

    /// Pins the staged archive to the catalog link output and the generated version header.
    #[test]
    fn libsodium_output_paths_match_the_catalog_contract() {
        let version = crate::native_deps::catalog::version("libsodium", None)
            .expect("libsodium catalog entry");
        let expected = format!("lib/{STAGED_ARCHIVE}");
        assert_eq!(version.ordered_link_outputs, &[expected.as_str()][..]);
        assert!(
            version
                .retained_headers
                .iter()
                .any(|header| header.ends_with("sodium/version.h")),
            "the generated version header must be retained"
        );
        assert!(CONFIGURED_ARCHIVE.ends_with(&format!("/.libs/{STAGED_ARCHIVE}")));
    }

    /// Verifies iOS targets disable assembly and host targets keep it.
    #[test]
    fn only_ios_disables_libsodium_assembly() {
        let ios = Target {
            platform: Platform::MacOS,
            arch: Arch::AArch64,
            apple_variant: AppleVariant::IOS,
            kind: TargetKind::Native,
        };
        let macos = Target {
            platform: Platform::MacOS,
            arch: Arch::AArch64,
            apple_variant: AppleVariant::MacOS,
            kind: TargetKind::Native,
        };
        assert!(configure_args(ios).contains(&"--disable-asm"));
        assert!(!configure_args(macos).contains(&"--disable-asm"));
        assert!(configure_args(macos).contains(&"--disable-shared"));
    }
}
