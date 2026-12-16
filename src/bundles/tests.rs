//! Purpose:
//! End-to-end tests of bridge bundles without a network: pack fake archives, index them, serve
//! them from a `file://` mirror, install, reuse, refuse tampering and other builds, prune.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (`bundles::tests::`).
//!
//! Key details:
//! - Archives are small placeholder files: bundles carry files, they never inspect them.
//! - Every test owns a scratch directory under the system temporary directory and removes it.

use std::fs;
use std::path::{Path, PathBuf};

use super::index::ReleaseIndex;
use super::*;

/// A scratch directory unique to one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("elephc_bundles_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch");
    dir
}

/// Writes a placeholder for every archive `target`'s bundle carries into `dir`.
fn fake_archives(dir: &Path, target: Target) {
    fs::create_dir_all(dir).expect("create archive dir");
    for file in expected_archives(target) {
        fs::write(dir.join(&file), format!("!<arch>\n{file}\n")).expect("write archive");
    }
}

/// Packs the bundles of `targets` into `mirror` and writes the release index there.
fn publish(root: &Path, mirror: &Path, targets: &[Target]) -> Vec<PathBuf> {
    let notices = root.join("notices-src");
    fs::create_dir_all(notices.join("data")).expect("create notices");
    fs::write(notices.join("NOTICE.md"), "notice\n").expect("write notice");
    fs::write(notices.join("data").join("LICENSE"), "license\n").expect("write license");
    let mut bundles = Vec::new();
    for target in targets {
        let archives = root.join(format!("archives-{}", target.as_str()));
        fake_archives(&archives, *target);
        let packed = pack::pack(*target, &archives, &[("mbstring".to_string(), notices.clone())], mirror)
            .expect("pack");
        bundles.push(packed.bundle);
    }
    let (index, sums) = ReleaseIndex::from_bundles(&bundles).expect("index");
    fs::write(mirror.join(index_file_name()), index.to_json()).expect("write index");
    fs::write(mirror.join(sums_file_name()), sums).expect("write sums");
    bundles
}

/// Settings that install into `cache` from the `file://` mirror at `mirror`.
fn settings(cache: &Path, mirror: &Path) -> BundleSettings {
    BundleSettings {
        cache_root: cache.to_path_buf(),
        base_url: format!("file://{}", mirror.display()),
        offline: false,
    }
}

/// A bundle is packed deterministically, installed from the mirror with every archive and
/// notice, found again without a download, and reported by `installed_lib_dir`.
#[test]
fn bundles_install_from_a_mirror_and_are_reused() {
    let root = scratch("install");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    let ios = Target::parse("ios-arm64").expect("target");
    let bundles = publish(&root, &mirror, &[linux, ios]);
    let first = fs::read(&bundles[0]).expect("read bundle");
    publish(&root, &mirror, &[linux, ios]);
    assert_eq!(fs::read(&bundles[0]).expect("reread bundle"), first, "packing is deterministic");

    let cache = root.join("cache");
    let settings = settings(&cache, &mirror);
    assert_eq!(installed_lib_dir(linux, &settings), None);
    let lib = ensure(linux, &settings).expect("install linux bundle");
    for file in expected_archives(linux) {
        assert!(lib.join(&file).is_file(), "{file} installed");
    }
    assert!(lib.parent().expect("bundle dir").join("notices/mbstring/data/LICENSE").is_file());
    assert_eq!(installed_lib_dir(linux, &settings), Some(lib.clone()));

    // A second lookup never touches the mirror.
    fs::remove_dir_all(&mirror).expect("remove mirror");
    assert_eq!(ensure(linux, &settings).expect("reuse"), lib);
    let _ = fs::remove_dir_all(&root);
}

/// Offline settings fail with the fetch command as recovery; a target the release does not
/// publish is unavailable.
#[test]
fn offline_and_unpublished_targets_are_reported() {
    let root = scratch("offline");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    publish(&root, &mirror, &[linux]);
    let mut offline = settings(&root.join("cache"), &mirror);
    offline.offline = true;
    let error = ensure(linux, &offline).expect_err("not cached");
    assert_eq!(error.kind, BundleErrorKind::NotCached);
    assert_eq!(error.recovery.as_deref(), Some("elephc bridges fetch --target linux-x86_64"));
    let macos = Target::parse("macos-aarch64").expect("target");
    let error = ensure(macos, &settings(&root.join("cache"), &mirror)).expect_err("unpublished");
    assert_eq!(error.kind, BundleErrorKind::Unavailable);
    let _ = fs::remove_dir_all(&root);
}

/// A bundle that does not match the index, or an index from another compiler build, is
/// refused and nothing is installed.
#[test]
fn tampered_bundles_and_other_builds_are_refused() {
    let root = scratch("tamper");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    let bundles = publish(&root, &mirror, &[linux]);
    let mut bytes = fs::read(&bundles[0]).expect("read bundle");
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&bundles[0], &bytes).expect("tamper");
    let settings = settings(&root.join("cache"), &mirror);
    let error = ensure(linux, &settings).expect_err("tampered");
    assert_eq!(error.kind, BundleErrorKind::Corrupt, "{error}");
    assert_eq!(installed_lib_dir(linux, &settings), None);

    let index_path = mirror.join(index_file_name());
    let mut index = ReleaseIndex::parse(&fs::read(&index_path).expect("read index")).expect("parse");
    index.compiler_build_id = "0".repeat(16);
    fs::write(&index_path, index.to_json()).expect("write index");
    let error = ensure(linux, &settings).expect_err("another build");
    assert_eq!(error.kind, BundleErrorKind::Mismatch);
    assert!(error.message.contains("other sources"), "{error}");
    let _ = fs::remove_dir_all(&root);
}

/// Packing fails, naming them, when archives the target needs are missing.
#[test]
fn packing_requires_every_archive_of_the_target() {
    let root = scratch("pack_missing");
    let linux = Target::parse("linux-x86_64").expect("target");
    let archives = root.join("archives");
    fake_archives(&archives, linux);
    fs::remove_file(archives.join("libelephc_crypto.a")).expect("remove crypto");
    let error = pack::pack(linux, &archives, &[], &root.join("out")).expect_err("missing archive");
    assert!(error.message.contains("libelephc_crypto.a"), "{error}");
    let _ = fs::remove_dir_all(&root);
}

/// Prune removes other versions, downloads and staging leftovers, and keeps this version.
#[test]
fn prune_keeps_only_this_version() {
    let root = scratch("prune");
    let cache = root.join("cache");
    let current = cache.join(format!("v{}", version()));
    fs::create_dir_all(current.join("linux-x86_64")).expect("current");
    fs::create_dir_all(current.join(".staging-linux-x86_64-1")).expect("staging");
    fs::create_dir_all(cache.join("v0.0.1").join("linux-x86_64")).expect("old");
    fs::create_dir_all(cache.join("downloads")).expect("downloads");
    let settings = settings(&cache, &root);
    let removed = prune(&settings).expect("prune");
    assert_eq!(removed.len(), 3, "{removed:?}");
    assert!(current.join("linux-x86_64").is_dir());
    assert!(!cache.join("v0.0.1").exists());
    let _ = fs::remove_dir_all(&root);
}

/// Prune leaves a cache alone while an installation in another process holds it, and cleans
/// it once the installation is over.
#[test]
fn prune_waits_for_installations_in_progress() {
    let root = scratch("prune_busy");
    let cache = root.join("cache");
    let staging = cache.join(format!("v{}", version())).join(".staging-linux-x86_64-1");
    fs::create_dir_all(&staging).expect("staging");
    fs::create_dir_all(cache.join("downloads")).expect("downloads");
    let settings = settings(&cache, &root);
    let installing = fetch::cache_lock(&settings, false, std::time::Duration::from_secs(5)).expect("installation lock");
    let error = fetch::prune_within(&settings, std::time::Duration::from_millis(200)).expect_err("the cache is busy");
    assert!(error.message.contains("busy"), "{error}");
    assert!(staging.is_dir() && cache.join("downloads").is_dir(), "nothing is removed while busy");
    drop(installing);
    let removed = fetch::prune_within(&settings, std::time::Duration::from_millis(200)).expect("prune");
    assert_eq!(removed.len(), 2, "{removed:?}");
    let _ = fs::remove_dir_all(&root);
}

/// An index whose entry names anything but the bundle's own file is refused before the name
/// reaches a path or a URL.
#[test]
fn index_entries_must_name_the_bundle_file() {
    let root = scratch("index_names");
    let mirror = root.join("mirror");
    let linux = Target::parse("linux-x86_64").expect("target");
    publish(&root, &mirror, &[linux]);
    let index_path = mirror.join(index_file_name());
    let original = ReleaseIndex::parse(&fs::read(&index_path).expect("read index")).expect("parse");
    let outside = root.join("outside.tar.gz");
    for file in ["../../outside.tar.gz".to_string(), outside.display().to_string()] {
        let mut index = original.clone();
        index.bundles.get_mut("linux-x86_64").expect("linux entry").file = file.clone();
        fs::write(&index_path, index.to_json()).expect("write index");
        let settings = settings(&root.join("cache"), &mirror);
        let error = ensure(linux, &settings).expect_err("a path in the index");
        assert_eq!(error.kind, BundleErrorKind::Corrupt, "{file}: {error}");
        assert!(!outside.exists(), "{file} wrote outside the cache");
    }
    let _ = fs::remove_dir_all(&root);
}
