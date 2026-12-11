//! Purpose:
//! Wires shared codegen test support helpers and cached target/runtime state.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Exports platform, compiler, runner, bundle, C fixture, and project helpers used by end-to-end codegen fixtures.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
pub(crate) use std::fs;
pub(crate) use std::path::Path;
pub(crate) use std::process::Command;
pub(crate) use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

pub(crate) use elephc::codegen::platform::{Arch, Platform, Target};

pub(crate) static TEST_ID: AtomicU64 = AtomicU64::new(0);
pub(crate) static SDK_PATH: OnceLock<String> = OnceLock::new();
pub(crate) static MACOS_LINKER: OnceLock<std::path::PathBuf> = OnceLock::new();
pub(crate) static SDK_VERSION: OnceLock<String> = OnceLock::new();
pub(crate) static RUNTIME_OBJ: OnceLock<std::path::PathBuf> = OnceLock::new();
pub(crate) static RUNTIME_OBJS_BY_ASM: OnceLock<Mutex<HashMap<u64, std::path::PathBuf>>> =
    OnceLock::new();
pub(crate) static BRIDGE_STATICLIB_BUILD_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
pub(crate) static LIBPQ_BRIDGE_BUILT: OnceLock<()> = OnceLock::new();
pub(crate) static DBLIB_BRIDGE_BUILT: OnceLock<()> = OnceLock::new();
pub(crate) static FIREBIRD_BRIDGE_BUILT: OnceLock<()> = OnceLock::new();
pub(crate) static ODBC_BRIDGE_BUILT: OnceLock<()> = OnceLock::new();
pub(crate) static OCI_BRIDGE_BUILT: OnceLock<()> = OnceLock::new();
pub(crate) static CUBRID_BRIDGE_BUILT: OnceLock<()> = OnceLock::new();
pub(crate) static QEMU_SYSROOT: OnceLock<Option<String>> = OnceLock::new();
pub(crate) static TEST_TARGET: OnceLock<Target> = OnceLock::new();

#[path = "../../support/machine_slots.rs"]
pub(crate) mod machine_slots;
#[path = "../../support/test_dir.rs"]
pub(crate) mod test_dir;
pub(crate) use test_dir::TestDir;
mod platform;
mod runner;
mod runtime_asm;
mod magician_link;
mod bundle;
mod fd_limits;
mod c_fixture;
mod compiler;
mod diagnostics;
mod assembly;
mod phase;
mod curl_native;
mod gmp_native;
mod sodium_native;
mod native_cache;
pub(crate) mod fileinfo_native;
pub(crate) mod intl_native;
mod native_projects;
mod oniguruma;
mod openssl_native;
mod projects;
mod strict;
pub(crate) mod xml_native;
pub(crate) mod tidy_native;
pub(crate) mod zip_native;

pub(crate) use platform::*;
pub(crate) use runner::*;
pub(crate) use runtime_asm::*;
pub(crate) use bundle::*;
pub(crate) use fd_limits::ensure_fd_headroom;
pub(crate) use c_fixture::*;
pub(crate) use compiler::*;
pub(crate) use diagnostics::preserve_stdout_mismatches;
pub(crate) use assembly::*;
pub(crate) use phase::*;
pub(crate) use curl_native::*;
pub(crate) use native_projects::*;
pub(crate) use oniguruma::*;
pub(crate) use openssl_native::{
    openssl_cli_command, openssl_native_packages, skip_without_openssl_native,
};
pub(crate) use projects::*;
pub(crate) use strict::StrictFixture;
pub(crate) use gmp_native::{gmp_native_package, skip_without_gmp_native, GmpNativePackage, GMP_NATIVE_PACKAGE};
pub(crate) use sodium_native::{skip_without_sodium_native, sodium_native_package, SodiumNativePackage, SODIUM_NATIVE_PACKAGE};
// Named rather than globbed: `xml_native::available()` would otherwise collide with
// `curl_native::available()` under two `*` imports. Reach it as
// `support::xml_native::available()`.
pub(crate) use xml_native::{
    skip_without_xml_native, xml_native_archives, xml_native_package, XmlNativePackage,
    XML_APPLE_LIBRARIES, XML_NATIVE_ARCHIVES, XML_NATIVE_PACKAGE,
};
pub(crate) use tidy_native::skip_without_tidy_native;
pub(crate) use zip_native::{
    skip_without_zip_native, zip_native_packages, ZipNativePackage,
};
