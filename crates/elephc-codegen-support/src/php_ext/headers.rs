//! Purpose:
//! The C headers hosted PHP extensions compile against: Elephc's own PHP
//! extension ABI, embedded in the compiler and written out on demand.
//!
//! Called from:
//! - `crate::php_ext::install` before building an extension.
//!
//! Key details:
//! - Nothing comes from php-src. `elephc_zend_abi.h` is generated from the
//!   elephc-zend crate's Rust source and committed under `shared/zend/`, where
//!   `tests/shared_snapshot_tests.rs` keeps it equal to what elephc-zend generates;
//!   `zend_macros.h` holds the macros extensions expand, and every header name
//!   an extension includes (`php.h`, `zend_API.h`, `ext/standard/info.h`...) is
//!   a one-line file including both.
//! - The tree is written once per content digest under the extension cache,
//!   through a staging directory renamed into place, so concurrent builds and
//!   interrupted writes never leave a partial tree.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use elephc_core::native_deps::NativeError;

/// The ABI's types, constants and prototypes, generated from Rust and embedded by the root crate.
#[doc(hidden)]
pub fn abi_header() -> &'static str {
    elephc_core::hooks::phpext_abi_header::get()()
}
/// The macros extensions expand.
#[doc(hidden)]
pub fn macros_header() -> &'static str {
    elephc_core::hooks::phpext_macros_header::get()()
}
/// The header names extensions include.
#[doc(hidden)]
pub fn header_names() -> &'static str {
    elephc_core::hooks::phpext_header_names::get()()
}

const UMBRELLA: &str = "/* elephc_zend.h — the PHP extension ABI as Elephc provides it. */\n\
#ifndef ELEPHC_ZEND_H\n#define ELEPHC_ZEND_H\n#include \"elephc_zend_abi.h\"\n#include \"zend_macros.h\"\n#endif\n";

const FORWARDER: &str = "#include \"elephc_zend.h\"\n";

/// Include directories in phpize's order, relative to the tree root.
const INCLUDE_DIRS: &[&str] = &["", "main", "Zend", "TSRM", "ext"];

/// Every file of the tree, as (relative path, contents).
pub fn files() -> Vec<(String, &'static str)> {
    let mut files = vec![
        ("elephc_zend_abi.h".to_string(), abi_header()),
        ("zend_macros.h".to_string(), macros_header()),
        ("elephc_zend.h".to_string(), UMBRELLA),
    ];
    for name in header_names().lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
        files.push((name.to_string(), FORWARDER));
    }
    files
}

/// A digest of the headers' contents: what an extension built against them
/// depends on, part of every installed extension's cache key.
pub fn identity() -> String {
    let mut digest = Sha256::new();
    for (path, contents) in files() {
        digest.update(path.as_bytes());
        digest.update([0u8]);
        digest.update(contents.as_bytes());
        digest.update([0u8]);
    }
    format!("{:x}", digest.finalize())
}

/// Writes the tree under `cache_root` (once per content) and returns its root.
pub fn materialize(cache_root: &Path) -> Result<PathBuf, NativeError> {
    let identity = identity();
    let root = cache_root.join("include").join(&identity[..32]);
    if root.join("elephc_zend.h").is_file() {
        return Ok(root);
    }
    let staging = root.with_extension(format!("stage.{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    for (relative, contents) in files() {
        let path = staging.join(&relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| NativeError::io("create extension include directory", parent, error))?;
        }
        fs::write(&path, contents).map_err(|error| NativeError::io("write extension header", &path, error))?;
    }
    if let Err(error) = fs::rename(&staging, &root) {
        let _ = fs::remove_dir_all(&staging);
        if !root.join("elephc_zend.h").is_file() {
            return Err(NativeError::io("publish extension include directory", &root, error));
        }
    }
    Ok(root)
}

/// `-I` flags for a tree rooted at `root`, in phpize's order.
pub fn include_flags(root: &Path) -> Vec<String> {
    INCLUDE_DIRS
        .iter()
        .flat_map(|dir| ["-I".to_string(), root.join(dir).display().to_string()])
        .collect()
}
