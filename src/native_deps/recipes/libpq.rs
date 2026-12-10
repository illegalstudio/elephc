//! Purpose:
//! Builds the PostgreSQL client and its two private support archives.
//!
//! Called from:
//! - The managed native package dispatcher for libpq recipe revision 2.
//!
//! Key details:
//! - The client uses the same managed OpenSSL as other bridge crates.
//! - Out-of-tree builds retain frontend archives and public client headers only.

use std::{fs, path::Path};

use crate::codegen_support::platform::Target;

use super::super::error::{NativeError, NativeErrorKind};
use super::super::recipe::RecipeRequest;
use super::super::toolchain::run_checked;
use super::util::{copy_regular, require_regular};

/// Configures libpq for the selected target and stages the frontend artifacts.
pub fn build(request: &RecipeRequest<'_>) -> Result<(), NativeError> {
    let build = request.staging_prefix.join("build");
    let library = request.staging_prefix.join("lib");
    let include = request.staging_prefix.join("include");
    for dir in [&build, &library, &include] {
        fs::create_dir_all(dir)
            .map_err(|e| NativeError::io("create libpq staging directory", dir, e))?;
    }
    let tls = request.dependency_prefixes.get("openssl").ok_or_else(|| {
        NativeError::new(NativeErrorKind::Build, "libpq requires managed OpenSSL")
    })?;
    let configure = request.source.join("configure");
    require_regular("libpq", &configure)?;
    let mut command = request.toolchain.command(Path::new("/bin/sh"));
    command
        .current_dir(&build)
        .arg(configure)
        .args([
            "--with-ssl=openssl",
            "--without-readline",
            "--without-zlib",
            "--without-icu",
        ])
        .arg(format!("CPPFLAGS=-I{}", tls.join("include").display()))
        .arg(format!("LDFLAGS=-L{}", tls.join("lib").display()))
        .arg(format!(
            "CFLAGS=-O2 -fPIC -ffile-prefix-map={}=postgresql -ffile-prefix-map={}=build",
            request.source.display(),
            build.display()
        ));
    if request.target != Target::detect_host() {
        command.arg(format!("--host={}", request.toolchain.autoconf_host()));
    }
    if request.target.is_ios() {
        command.arg("--with-template=darwin");
    }
    run_checked(&mut command, "configure PostgreSQL client")?;

    let mut dependencies = request.toolchain.command(Path::new("make"));
    dependencies
        .current_dir(build.join("src/interfaces/libpq"))
        .arg("submake-libpgport");
    run_checked(&mut dependencies, "build PostgreSQL frontend dependencies")?;
    let mut make = request.toolchain.command(Path::new("make"));
    make.current_dir(build.join("src/interfaces/libpq"))
        .arg("libpq.a");
    run_checked(&mut make, "build PostgreSQL client archives")?;
    // PostgreSQL's ordinary libpgcommon.a renames its public encoding APIs
    // with a private suffix. libpq calls the public symbols from the shlib pair.
    for (directory, archive) in [
        ("src/interfaces/libpq", "libpq.a"),
        ("src/common", "libpgcommon_shlib.a"),
        ("src/port", "libpgport_shlib.a"),
    ] {
        copy_regular(
            "libpq",
            &build.join(directory).join(archive),
            &library.join(archive),
        )?;
    }
    for (directory, header) in [
        ("src/interfaces/libpq", "libpq-fe.h"),
        ("src/interfaces/libpq", "libpq-events.h"),
        ("src/include", "postgres_ext.h"),
    ] {
        copy_regular(
            "libpq",
            &request.source.join(directory).join(header),
            &include.join(header),
        )?;
    }
    fs::remove_dir_all(&build)
        .map_err(|e| NativeError::io("remove libpq build directory", &build, e))
}
