//! Purpose:
//! Computes a compile-time identity for the source tree that emits the shared runtime object.
//! This invalidates runtime-cache entries from another worktree without generating runtime assembly on hits.
//!
//! Called from:
//! - Cargo before compiling the `elephc` crate.
//!
//! Key details:
//! - The digest is deterministic, includes ordered Rust source paths and bytes, and emits rerun directives.
//! - In a checkout, hashes Memoir sources that affect runtime emission. The published
//!   crate builds from `src/` and `shared/` alone. The extension ABI header and value-layout facts are committed
//!   snapshots under `shared/zend/`, checked against elephc-zend by
//!   `tests/shared_snapshot_tests.rs`.
//! - Embeds the bridge bundle index the release leaves in `release/bridge-bundles.json`, or an
//!   empty one in a checkout.
//! - The published crate takes its identity from that index instead: the release strips comments
//!   and test modules from its sources (`scripts/ci/strip_package_sources.py`), so they hash
//!   differently from the sources the release compiler and its bundles were built from.

use std::fs;
use std::path::{Path, PathBuf};

/// Recursively hashes Rust source files in lexical path order and asks Cargo to rerun for each one.
fn hash_rust_sources(root: &Path, state: &mut u64) {
    let mut entries = fs::read_dir(root)
        .unwrap_or_else(|err| panic!("failed to read runtime identity directory '{}': {err}", root.display()))
        .map(|entry| entry.expect("failed to enumerate runtime identity source"))
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.path());

    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            hash_rust_sources(&path, state);
            continue;
        }
        if path.extension().map_or(true, |extension| extension != "rs") {
            continue;
        }
        let relative = path
            .strip_prefix("src")
            .unwrap_or(&path);
        println!("cargo:rerun-if-changed={}", path.display());
        hash_bytes(state, relative.to_string_lossy().as_bytes());
        hash_bytes(state, &fs::read(&path).unwrap_or_else(|err| {
            panic!("failed to read runtime identity source '{}': {err}", path.display())
        }));
    }
}

/// Applies a stable FNV-1a update so identity bytes do not depend on process-random hashing.
fn hash_bytes(state: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *state ^= u64::from(*byte);
        *state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// The compiler build id the release bundle index records, or None for a checkout's empty index.
///
/// Panics on an index without a well-formed id: the published crate must not fall back to
/// hashing its stripped sources, an identity no released bundle carries.
pub(crate) fn released_build_id(index: &str) -> Option<&str> {
    if index.trim().is_empty() {
        return None;
    }
    let key = "\"compiler_build_id\"";
    let id = index.find(key).and_then(|at| {
        let value = index[at + key.len()..].trim_start().strip_prefix(':')?;
        value.trim_start().strip_prefix('"')?.split('"').next()
    });
    match id {
        Some(id) if id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) => Some(id),
        _ => panic!("release/bridge-bundles.json records no 16-digit hex compiler_build_id"),
    }
}

/// The path under `root` to watch for the release bundle index: the index when it exists, else
/// the `release/` directory it is written to when that exists, else none.
///
/// Cargo reruns a build script that watches a missing path on every build, and a rerun
/// recompiles the whole compiler, so a checkout without the index must not watch it.
pub(crate) fn index_watch_path(root: &Path) -> Option<PathBuf> {
    let index = root.join("release").join("bridge-bundles.json");
    if index.exists() {
        return Some(index);
    }
    let directory = root.join("release");
    directory.is_dir().then_some(directory)
}

/// Publishes a source-derived runtime-emitter identity to `runtime_cache`.
fn main() {
    let mut state = 0xcbf2_9ce4_8422_2325;
    // Runtime emission can depend on shared codegen/ABI helpers as well as the
    // runtime modules. Hashing all crate sources is intentionally conservative:
    // correctness matters more than a rare cache invalidation after unrelated edits.
    // Per-file directives cover edits. The directory directive additionally
    // invalidates the cache when a runtime source is added or removed.
    println!("cargo:rerun-if-changed=src");
    hash_rust_sources(Path::new("src"), &mut state);
    let memoir_sources = Path::new("crates/elephc-memoir/src");
    if memoir_sources.is_dir() {
        println!("cargo:rerun-if-changed={}", memoir_sources.display());
        hash_rust_sources(memoir_sources, &mut state);
    }

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));

    // The release writes the bridge bundle index here before publishing the crate, so a
    // published compiler verifies bundles against checksums it carries (see `crate::bundles`).
    // A checkout has no such file and embeds an empty index.
    if let Some(path) = index_watch_path(Path::new("")) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let index = fs::read_to_string("release/bridge-bundles.json").unwrap_or_default();
    let build_id = released_build_id(&index).map_or_else(|| format!("{state:016x}"), str::to_owned);
    println!("cargo:rustc-env=ELEPHC_RUNTIME_BUILD_ID={build_id}");
    fs::write(out.join("bridge_bundle_index.json"), index).expect("write bridge_bundle_index.json");
}
