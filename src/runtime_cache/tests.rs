//! Purpose:
//! Regression tests for runtime-cache identity, integrity, security, pruning, and leases.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Environment-mutating probes respawn themselves serially with isolated cache roots.
//! - Cross-process fixtures pin the hardlink lease against concurrent pruning.

use super::*;

/// Every strict guarantee partitions cached runtime objects and equivalent profiles reuse them.
#[test]
fn strict_profile_runtime_cache_identity_covers_all_features() {
    use elephc_semantics::{SemanticProfile, FEATURES};
    let base = identity::partition_semantic_profile(42, SemanticProfile::PERMISSIVE);
    let mut keys = std::collections::HashSet::from([base]);
    for feature in FEATURES {
        let profile = SemanticProfile::PERMISSIVE.with(feature.feature, true);
        let key = identity::partition_semantic_profile(42, profile);
        assert!(keys.insert(key), "{} must partition runtime entries", feature.flag);
        assert_eq!(key, identity::partition_semantic_profile(42, profile));
    }
}

    /// Verifies the cache key changes with runtime-emitter build identity even
    /// when compiler version, target, heap, features, and PIC mode are identical.
    #[test]
    fn runtime_cache_key_covers_runtime_emitter_build_identity() {
        let target = Target::detect_host();
        let features = RuntimeFeatures::none();
        let first = runtime_cache_key_with_build_identity(
            8 * 1024 * 1024,
            target,
            80_500,
            features,
            false,
            b"emitter-build-a",
        );
        let second = runtime_cache_key_with_build_identity(
            8 * 1024 * 1024,
            target,
            80_500,
            features,
            false,
            b"emitter-build-b",
        );
        assert_ne!(first, second, "different runtime emitters must never share a cache entry");
    }

    /// Verifies version-sensitive runtime state cannot reuse another PHP profile's cache object.
    #[test]
    fn runtime_cache_key_covers_php_profile() {
        let target = Target::detect_host();
        let php84 = runtime_cache_key_with_build_identity(
            8 * 1024 * 1024,
            target,
            80_400,
            RuntimeFeatures::none(),
            false,
            b"same-emitter",
        );
        let php85 = runtime_cache_key_with_build_identity(
            8 * 1024 * 1024,
            target,
            80_500,
            RuntimeFeatures::none(),
            false,
            b"same-emitter",
        );
        assert_ne!(php84, php85, "PHP profiles with distinct runtime state must not share cache entries");
    }

    /// Verifies every optional runtime-emission switch has an independent cache identity.
    #[test]
    fn runtime_cache_key_covers_every_runtime_feature_and_pic_mode() {
        let target = Target::detect_host();
        let baseline = runtime_cache_key_with_build_identity(
            8 * 1024 * 1024,
            target,
            80_500,
            RuntimeFeatures::none(),
            false,
            b"same-emitter",
        );
        let variants = [
            RuntimeFeatures { regex: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { mbstring: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { mbregex: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { mbstring_mime: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { phar_archive: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { descriptor_invoker: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { eval_bridge: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { eval_scope: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { web: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { pdo_udf: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { fiber: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { generator: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { popen_resource: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { pgsql_legacy_resources: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { directory_resource: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { handler_state: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { object_clone: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { native_reference_validation: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { filter: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { addcslashes: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { user_stream_wrapper: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { sodium: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { ffi: true, ..RuntimeFeatures::none() },
            RuntimeFeatures { mb_case: true, ..RuntimeFeatures::none() },
        ];

        let mut keys = std::collections::HashSet::from([baseline]);
        for features in variants {
            let key = runtime_cache_key_with_build_identity(
                8 * 1024 * 1024,
                target,
                80_500,
                features,
                false,
                b"same-emitter",
            );
            assert_ne!(key, baseline, "runtime feature was omitted from the cache identity");
            assert!(keys.insert(key), "runtime features produced colliding cache identities");
        }
        let pic = runtime_cache_key_with_build_identity(
            8 * 1024 * 1024,
            target,
            80_500,
            RuntimeFeatures::none(),
            true,
            b"same-emitter",
        );
        assert!(keys.insert(pic), "PIC mode collided with a runtime-feature identity");

        let static_library_boundary = identity::runtime_cache_key_with_build_identity_and_boundary(
            8 * 1024 * 1024,
            target,
            80_500,
            RuntimeFeatures::none(),
            false,
            true,
            b"same-emitter",
        );
        assert!(
            keys.insert(static_library_boundary),
            "non-PIC library-boundary mode collided with another runtime identity"
        );
    }

    /// Verifies Cargo reruns the identity builder when a runtime source file is
    /// added or removed, not only when an already-enumerated file is edited.
    #[test]
    fn runtime_build_identity_tracks_source_tree_membership() {
        let build_script = include_str!("../../build.rs");
        assert!(
            build_script.contains("cargo:rerun-if-changed=src"),
            "runtime build identity must be recomputed when src tree membership changes"
        );
    }

    /// Verifies the runtime cache directory is private to its owner so another
    /// local user cannot replace both the object and its integrity metadata.
    #[cfg(unix)]
    #[test]
    fn runtime_cache_directory_is_owner_only() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        const TEST_NAME: &str = "runtime_cache_directory_is_owner_only";
        if std::env::var("ELEPHC_RUNTIME_CACHE_MODE_PROBE").as_deref() != Ok(TEST_NAME) {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([TEST_NAME, "--nocapture", "--test-threads=1"])
                .env("ELEPHC_RUNTIME_CACHE_MODE_PROBE", TEST_NAME)
                .output()
                .expect("spawn isolated runtime-cache mode probe");
            assert!(
                output.status.success(),
                "isolated runtime-cache mode probe failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "elephc-runtime-cache-mode-{}-{unique}",
            std::process::id()
        ));
        let cache = root.join("elephc");
        fs::create_dir_all(&cache).expect("create permissive cache fixture");
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o777))
            .expect("make fixture world-writable");
        std::env::set_var("XDG_CACHE_HOME", &root);

        prepare_runtime_object(
            8 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("prepare runtime in hardened cache");
        let metadata = fs::metadata(&cache).expect("stat runtime cache directory");
        assert_eq!(
            metadata.mode() & 0o077,
            0,
            "runtime cache must reject group/other access"
        );
        assert_eq!(
            metadata.uid(),
            fs::metadata(&root)
                .expect("stat trusted cache root")
                .uid(),
            "runtime cache must be owned by the compiler user"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies a cache hit whose object bytes were replaced is detected and
    /// rebuilt to the deterministic object originally produced by the assembler.
    #[test]
    fn tampered_runtime_object_cache_entry_is_rebuilt() {
        const TEST_NAME: &str = "tampered_runtime_object_cache_entry_is_rebuilt";
        if std::env::var("ELEPHC_RUNTIME_CACHE_PROBE").as_deref() != Ok(TEST_NAME) {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([TEST_NAME, "--nocapture", "--test-threads=1"])
                .env("ELEPHC_RUNTIME_CACHE_PROBE", TEST_NAME)
                .output()
                .expect("spawn isolated runtime-cache probe");
            assert!(
                output.status.success(),
                "isolated runtime-cache probe failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "elephc-runtime-cache-security-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create isolated cache root");
        std::env::set_var("XDG_CACHE_HOME", &root);

        let first = prepare_runtime_object(
            8 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("build initial runtime object");
        let trusted = fs::read(&first.path).expect("read initial runtime object");
        fs::write(&first.path, b"attacker-controlled-object").expect("replace cache entry");

        let second = prepare_runtime_object(
            8 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("repair tampered runtime object");
        let repaired = fs::read(&second.path).expect("read repaired runtime object");

        assert_eq!(repaired, trusted, "tampered cache bytes must never be reused");
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies `ELEPHC_RUNTIME_CACHE_DIR` moves only the runtime objects: they are prepared in
    /// that directory, which is hardened like the default one, and nothing is written under
    /// the `XDG_CACHE_HOME` root the same compile would otherwise use.
    #[cfg(unix)]
    #[test]
    fn runtime_cache_dir_override_moves_only_runtime_objects() {
        use std::os::unix::fs::PermissionsExt;

        const TEST_NAME: &str = "runtime_cache_dir_override_moves_only_runtime_objects";
        if std::env::var("ELEPHC_RUNTIME_CACHE_OVERRIDE_PROBE").as_deref() != Ok(TEST_NAME) {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "elephc-runtime-cache-override-{}-{unique}",
                std::process::id()
            ));
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([TEST_NAME, "--nocapture", "--test-threads=1"])
                .env("ELEPHC_RUNTIME_CACHE_OVERRIDE_PROBE", TEST_NAME)
                .env("XDG_CACHE_HOME", root.join("xdg"))
                .env("ELEPHC_RUNTIME_CACHE_DIR", root.join("shared-runtime"))
                .output()
                .expect("spawn isolated runtime-cache override probe");
            let _ = fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "isolated runtime-cache override probe failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let shared = std::path::PathBuf::from(
            std::env::var_os("ELEPHC_RUNTIME_CACHE_DIR").expect("probe sets the override"),
        );
        let xdg = std::path::PathBuf::from(
            std::env::var_os("XDG_CACHE_HOME").expect("probe sets the cache root"),
        );
        let prepared = prepare_runtime_object(
            8 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("prepare runtime in the overridden cache");
        assert_eq!(
            prepared.path.parent(),
            Some(shared.as_path()),
            "the runtime object must be prepared in ELEPHC_RUNTIME_CACHE_DIR"
        );
        let mode = fs::metadata(&shared).expect("stat overridden cache").permissions().mode();
        assert_eq!(mode & 0o077, 0, "the overridden cache must be owner-only");
        assert!(
            !xdg.join("elephc").exists(),
            "nothing may be written under XDG_CACHE_HOME/elephc"
        );
    }

    /// Verifies a cache directory this user owns but cannot write is not selected.
    ///
    /// `create_dir_all` accepts an existing directory and the ownership hardening only inspects
    /// the group and other bits, so mode `0500` used to pass the gate and then fail while writing
    /// the assembly. Root bypasses the permission bits, so the probe skips there.
    #[cfg(unix)]
    #[test]
    fn a_directory_without_the_owner_write_bit_does_not_accept_files() {
        use std::os::unix::fs::PermissionsExt;

        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "elephc-runtime-cache-readonly-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create the probe root");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o500))
            .expect("drop the owner write bit");
        let accepted = directory_accepts_files(&root);
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("restore the mode");
        let _ = fs::remove_dir_all(&root);
        assert!(!accepted, "a read-only cache must fall back to the temporary directory");
    }

    /// Verifies the temporary fallback cache belongs to one user.
    ///
    /// `/tmp` serves every user on a Linux machine and the cache directory is hardened to
    /// owner-only, so a fixed name would let the first user's directory reject every other
    /// user's compile.
    #[cfg(unix)]
    #[test]
    fn temporary_runtime_cache_directory_is_per_user() {
        let expected = format!("elephc-runtime-cache-{}", unsafe { libc::geteuid() });
        assert_eq!(temporary_runtime_cache_dir_name(), expected);
    }

    /// Verifies an unusable cache directory degrades to the temporary directory.
    ///
    /// A CI test job restores `target/` from an artifact built by another user, so tests that
    /// point `ELEPHC_RUNTIME_CACHE_DIR` at it cannot create the cache there. The compile must
    /// still succeed: the runtime is prepared in the fallback cache instead. The blocker is a
    /// regular file, not a permission bit, so the probe fails to create the directory even when
    /// the container runs as root.
    #[cfg(unix)]
    #[test]
    fn unusable_runtime_cache_falls_back_to_the_temporary_directory() {
        const TEST_NAME: &str = "unusable_runtime_cache_falls_back_to_the_temporary_directory";
        if std::env::var("ELEPHC_RUNTIME_CACHE_FALLBACK_PROBE").as_deref() != Ok(TEST_NAME) {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "elephc-runtime-cache-fallback-{}-{unique}",
                std::process::id()
            ));
            let blocker = root.join("blocker");
            let fallback_root = root.join("tmp");
            fs::create_dir_all(&root).expect("create the probe root");
            fs::create_dir_all(&fallback_root).expect("create the fallback root");
            fs::write(&blocker, b"not a directory").expect("write the blocking file");
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([TEST_NAME, "--nocapture", "--test-threads=1"])
                .env("ELEPHC_RUNTIME_CACHE_FALLBACK_PROBE", TEST_NAME)
                .env("ELEPHC_RUNTIME_CACHE_DIR", blocker.join("shared"))
                .env("TMPDIR", &fallback_root)
                .output()
                .expect("spawn isolated runtime-cache fallback probe");
            let _ = fs::remove_dir_all(&root);
            assert!(
                output.status.success(),
                "isolated runtime-cache fallback probe failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let fallback = std::path::PathBuf::from(
            std::env::var_os("TMPDIR").expect("probe sets TMPDIR"),
        )
        .join(temporary_runtime_cache_dir_name());
        let prepared = prepare_runtime_object(
            8 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("an unusable cache directory must not fail the compile");
        assert_eq!(
            prepared.path.parent(),
            Some(fallback.as_path()),
            "the runtime object must be prepared in the fallback cache"
        );
    }

    /// Guards the warm-cache architecture: lookup and integrity metadata must
    /// be resolved before the expensive full runtime generator is invoked.
    #[test]
    fn warm_runtime_cache_lookup_precedes_runtime_assembly_generation() {
        let source = include_str!("../runtime_cache.rs");
        let lookup = source
            .find("cache_path.exists()")
            .expect("runtime cache lookup remains explicit");
        let generation = source
            .find("generate_runtime_with_semantics")
            .expect("runtime assembly generator remains explicit");

        assert!(
            lookup < generation,
            "a warm cache hit must not regenerate the complete runtime assembly"
        );
    }

    /// Verifies a post-publish lease retry preserves the caller's semantic profile.
    #[test]
    fn post_publish_lease_retry_preserves_semantic_profile() {
        let source = include_str!("../runtime_cache.rs");
        let retry_start = source
            .rfind("let Some(prepared) = lease_runtime_object")
            .expect("post-publish lease retry remains explicit");
        let retry_tail = &source[retry_start..];
        let retry_end = retry_tail
            .find("prune_runtime_cache_objects")
            .expect("lease retry precedes cache pruning");
        let retry = &retry_tail[..retry_end];

        assert!(
            retry.contains("prepare_runtime_object_with_identity(")
                && retry.contains("build_identity")
                && retry.contains("semantic_profile"),
            "a lost runtime lease must retry with the same build identity and semantic profile"
        );
    }

    /// Verifies cache housekeeping bounds superseded runtime objects while
    /// preserving the active entry, its integrity sidecar, and unrelated files.
    #[test]
    fn runtime_cache_pruning_bounds_superseded_build_identities() {
        const TEST_NAME: &str = "runtime_cache_pruning_bounds_superseded_build_identities";
        if std::env::var("ELEPHC_RUNTIME_CACHE_PRUNE_PROBE").as_deref() != Ok(TEST_NAME) {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([TEST_NAME, "--nocapture", "--test-threads=1"])
                .env("ELEPHC_RUNTIME_CACHE_PRUNE_PROBE", TEST_NAME)
                .output()
                .expect("spawn isolated runtime-cache pruning probe");
            assert!(
                output.status.success(),
                "isolated runtime-cache pruning probe failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "elephc-runtime-cache-prune-{}-{unique}",
            std::process::id()
        ));
        let cache = root.join("elephc");
        fs::create_dir_all(&cache).expect("create cache-pruning fixture");
        for identity in 0..12 {
            let object = cache.join(format!(
                "runtime-v0-test-rt{identity:016x}-heap1.o"
            ));
            fs::write(&object, format!("object-{identity}"))
                .expect("write cache object fixture");
            fs::write(
                cache.join(format!("{}.integrity", object.file_name().unwrap().to_string_lossy())),
                format!("integrity-{identity}"),
            )
            .expect("write cache integrity fixture");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let unrelated = cache.join("README.keep");
        fs::write(&unrelated, "unrelated").expect("write unrelated cache fixture");
        std::env::set_var("XDG_CACHE_HOME", &root);

        let prepared = prepare_runtime_object(
            8 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("prepare active runtime while pruning old identities");

        let remaining: Vec<_> = fs::read_dir(&cache)
            .expect("read pruned cache fixture")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "o"))
            .collect();
        assert!(remaining.len() <= 8, "cache retained {remaining:?}");
        assert!(prepared.path.exists(), "the active runtime object was pruned");
        assert!(
            cache.join(format!(
                "{}.integrity",
                prepared.path.file_name().unwrap().to_string_lossy()
            ))
            .exists(),
            "the active runtime integrity sidecar was pruned"
        );
        assert!(unrelated.exists(), "cache pruning removed an unrelated file");
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies cache pruning removes assembler and integrity temporaries left
    /// behind by a dead compiler process without touching unrelated files.
    #[test]
    fn runtime_cache_pruning_removes_crash_abandoned_temporaries() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "elephc-runtime-cache-crash-litter-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create crash-litter fixture");

        let canonical = root.join("runtime-v0-test-rt0000000000000001-heap1.o");
        fs::write(&canonical, b"active").expect("write active cache object");
        let abandoned_asm = root.join(
            "runtime-v0-test-rt0000000000000002-heap1.4294967295_1.s",
        );
        let abandoned_object = root.join(
            "runtime-v0-test-rt0000000000000002-heap1.4294967295_1.o",
        );
        let abandoned_integrity = root.join(
            "runtime-v0-test-rt0000000000000002-heap1.integrity.4294967295.tmp",
        );
        fs::write(&abandoned_asm, b"assembly").expect("write abandoned assembly");
        fs::write(&abandoned_object, b"object").expect("write abandoned object");
        fs::write(&abandoned_integrity, b"checksum").expect("write abandoned integrity temp");
        let unrelated = root.join("runtime-not-owned.tmp");
        fs::write(&unrelated, b"keep").expect("write unrelated fixture");

        prune_runtime_cache_objects(&root, &canonical);

        assert!(!abandoned_asm.exists(), "abandoned assembly was retained");
        assert!(!abandoned_object.exists(), "abandoned object was retained");
        assert!(
            !abandoned_integrity.exists(),
            "abandoned integrity temporary was retained"
        );
        assert!(canonical.exists(), "active cache object was removed");
        assert!(unrelated.exists(), "unrelated cache file was removed");
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies pruning in one compiler process cannot delete a prepared object
    /// that another live compiler process has not consumed at link time yet.
    #[test]
    fn runtime_cache_pruning_preserves_cross_process_prepared_object_lease() {
        const TEST_NAME: &str =
            "runtime_cache_pruning_preserves_cross_process_prepared_object_lease";
        if std::env::var("ELEPHC_RUNTIME_CACHE_LEASE_PROBE").as_deref() != Ok(TEST_NAME) {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([TEST_NAME, "--nocapture", "--test-threads=1"])
                .env("ELEPHC_RUNTIME_CACHE_LEASE_PROBE", TEST_NAME)
                .output()
                .expect("spawn isolated runtime-cache lease probe");
            assert!(
                output.status.success(),
                "isolated runtime-cache lease probe failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        if std::env::var("ELEPHC_RUNTIME_CACHE_LEASE_ROLE").as_deref() == Ok("holder") {
            let ready = PathBuf::from(
                std::env::var_os("ELEPHC_RUNTIME_CACHE_LEASE_READY")
                    .expect("lease holder ready path"),
            );
            let release = PathBuf::from(
                std::env::var_os("ELEPHC_RUNTIME_CACHE_LEASE_RELEASE")
                    .expect("lease holder release path"),
            );
            let prepared = prepare_runtime_object(
                7 * 1024 * 1024,
                Target::detect_host(),
                RuntimeFeatures::none(),
                false,
            )
            .expect("prepare runtime object held across another compiler's pruning");
            fs::write(&ready, prepared.path.to_string_lossy().as_bytes())
                .expect("publish held runtime object path");
            for _ in 0..400 {
                if release.exists() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert!(release.exists(), "lease holder timed out waiting for release");
            assert!(
                prepared.path.exists(),
                "another compiler pruned a runtime object before its holder linked it"
            );
            return;
        }

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "elephc-runtime-cache-lease-{}-{unique}",
            std::process::id()
        ));
        let cache = root.join("elephc");
        let ready = root.join("holder.ready");
        let release = root.join("holder.release");
        fs::create_dir_all(&cache).expect("create cache-lease fixture");
        std::env::set_var("XDG_CACHE_HOME", &root);

        let mut holder = std::process::Command::new(std::env::current_exe().unwrap())
            .args([TEST_NAME, "--nocapture", "--test-threads=1"])
            .env("ELEPHC_RUNTIME_CACHE_LEASE_PROBE", TEST_NAME)
            .env("ELEPHC_RUNTIME_CACHE_LEASE_ROLE", "holder")
            .env("ELEPHC_RUNTIME_CACHE_LEASE_READY", &ready)
            .env("ELEPHC_RUNTIME_CACHE_LEASE_RELEASE", &release)
            .env("XDG_CACHE_HOME", &root)
            .spawn()
            .expect("spawn runtime-cache lease holder");
        for _ in 0..400 {
            if ready.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(ready.exists(), "runtime-cache lease holder did not become ready");
        let held_path = PathBuf::from(
            fs::read_to_string(&ready).expect("read held runtime object path"),
        );

        for identity in 0..12 {
            let object = cache.join(format!(
                "runtime-v0-lease-fixture-rt{identity:016x}-heap1.o"
            ));
            fs::write(&object, format!("object-{identity}"))
                .expect("write competing cache object fixture");
            fs::write(
                cache.join(format!("{}.integrity", object.file_name().unwrap().to_string_lossy())),
                format!("integrity-{identity}"),
            )
            .expect("write competing cache integrity fixture");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let competing = prepare_runtime_object(
            9 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("prepare competing runtime while pruning old identities");
        let held_survived = held_path.exists();
        fs::write(&release, b"release").expect("release runtime-cache lease holder");
        let holder_status = holder.wait().expect("wait for runtime-cache lease holder");

        assert!(holder_status.success(), "runtime-cache lease holder failed");
        assert!(
            held_survived,
            "pruning removed another live compiler's prepared runtime object"
        );
        assert!(competing.path.exists(), "competing active runtime object was pruned");
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies `_heap_limit` participates in cache identity even when the reservation is unchanged.
    #[test]
    fn runtime_cache_key_covers_compile_memory_limit() {
        let target = Target::detect_host();
        let build = b"same-emitter";
        let unlimited = runtime_cache_key_with_build_identity(
            128 * 1024 * 1024,
            target,
            80_500,
            RuntimeFeatures::none(),
            false,
            build,
        );
        crate::codegen_support::set_ini_overrides(vec![(
            "memory_limit".to_string(),
            "8M".to_string(),
        )]);
        let limited = runtime_cache_key_with_build_identity(
            128 * 1024 * 1024,
            target,
            80_500,
            RuntimeFeatures::none(),
            false,
            build,
        );
        crate::codegen_support::set_ini_overrides(Vec::new());
        assert_ne!(unlimited, limited, "a different runtime ceiling must not reuse a cached object");
    }

    /// Spawns this test binary filtered to `test_name` with `probe_var` set, so the probe body
    /// can point the cache at its own root, and asserts the child passed.
    fn run_isolated_cache_probe(test_name: &str, probe_var: &str) {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([test_name, "--nocapture", "--test-threads=1"])
            .env(probe_var, test_name)
            .output()
            .expect("spawn isolated runtime-cache probe");
        assert!(
            output.status.success(),
            "isolated runtime-cache probe failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Creates an empty cache root unique to this process and points `XDG_CACHE_HOME` at it.
    fn isolated_cache_root(label: &str) -> std::path::PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "elephc-runtime-cache-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&root).expect("create isolated cache root");
        std::env::set_var("XDG_CACHE_HOME", &root);
        root
    }

    /// Verifies a new build identity whose runtime assembly is unchanged reuses the object
    /// already assembled for the old one (a hit, one object on disk), and that the alias it
    /// records serves the next request for the new identity directly.
    #[test]
    fn unchanged_runtime_assembly_is_reused_across_build_identities() {
        const TEST_NAME: &str = "unchanged_runtime_assembly_is_reused_across_build_identities";
        const PROBE: &str = "ELEPHC_RUNTIME_CACHE_CONTENT_PROBE";
        if std::env::var(PROBE).as_deref() != Ok(TEST_NAME) {
            run_isolated_cache_probe(TEST_NAME, PROBE);
            return;
        }

        let root = isolated_cache_root("content");
        let prepare = |identity: &[u8]| {
            prepare_runtime_object_with_identity(
                8 * 1024 * 1024,
                Target::detect_host(),
                RuntimeFeatures::none(),
                false,
                false,
                identity,
                SemanticProfile::PERMISSIVE,
            )
            .expect("prepare runtime object")
        };

        let first = prepare(b"build-a");
        assert_eq!(first.status, RuntimeCacheStatus::Miss, "an empty cache must assemble");
        let first_bytes = fs::read(&first.path).expect("read first runtime object");
        drop(first);

        let second = prepare(b"build-b");
        assert_eq!(
            second.status,
            RuntimeCacheStatus::Hit,
            "an unchanged runtime assembly must not be assembled again"
        );
        assert_eq!(fs::read(&second.path).expect("read second object"), first_bytes);
        drop(second);

        let third = prepare(b"build-b");
        assert_eq!(third.status, RuntimeCacheStatus::Hit);
        drop(third);

        let cache = root.join("elephc");
        let names: Vec<String> = fs::read_dir(&cache)
            .expect("read cache")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let objects = names.iter().filter(|name| name.ends_with(".o")).count();
        let aliases = names.iter().filter(|name| name.ends_with(".alias")).count();
        assert_eq!(objects, 1, "one assembly must give one object: {names:?}");
        assert_eq!(aliases, 2, "each build identity records its alias: {names:?}");
        let _ = fs::remove_dir_all(&root);
    }

    /// Distinct semantic profiles keep separate aliases and reuse the correct object on warm hits.
    #[test]
    fn runtime_cache_aliases_preserve_semantic_profile() {
        const TEST_NAME: &str = "runtime_cache_aliases_preserve_semantic_profile";
        const PROBE: &str = "ELEPHC_RUNTIME_CACHE_PROFILE_PROBE";
        if std::env::var(PROBE).as_deref() != Ok(TEST_NAME) {
            run_isolated_cache_probe(TEST_NAME, PROBE);
            return;
        }

        let root = isolated_cache_root("profile");
        std::env::remove_var("ELEPHC_RUNTIME_CACHE_DIR");
        let features = RuntimeFeatures { eval_bridge: true, ..RuntimeFeatures::none() };
        let prepare = |profile| {
            prepare_runtime_object_for_emit_with_semantics(
                8 * 1024 * 1024,
                Target::detect_host(),
                features,
                Emit::Executable,
                profile,
            )
            .expect("prepare profiled runtime object")
        };
        let permissive = SemanticProfile::PERMISSIVE;
        let strict = permissive.with(elephc_semantics::StrictFeature::Overflow, true);
        let mut objects = Vec::new();
        for profile in [permissive, strict] {
            let cold = prepare(profile);
            let warm = prepare(profile);
            assert_eq!(cold.status, RuntimeCacheStatus::Miss);
            assert_eq!(warm.status, RuntimeCacheStatus::Hit);
            let bytes = fs::read(&cold.path).expect("read newly assembled runtime object");
            assert!(fs::read(&warm.path).expect("read cached runtime object") == bytes);
            objects.push(bytes);
        }
        assert!(objects[0] != objects[1], "overflow checks must change emitted runtime code");
        fs::remove_dir_all(root).expect("remove isolated cache root");
    }

    /// Verifies an alias that names no live object, or tries to name a file outside the cache
    /// directory, is ignored by lookups and removed by pruning, and the request is still served.
    #[test]
    fn dangling_or_escaping_runtime_alias_is_ignored_and_pruned() {
        const TEST_NAME: &str = "dangling_or_escaping_runtime_alias_is_ignored_and_pruned";
        const PROBE: &str = "ELEPHC_RUNTIME_CACHE_ALIAS_PROBE";
        if std::env::var(PROBE).as_deref() != Ok(TEST_NAME) {
            run_isolated_cache_probe(TEST_NAME, PROBE);
            return;
        }

        let root = isolated_cache_root("alias");
        let cache = root.join("elephc");
        fs::create_dir_all(&cache).expect("create cache dir");
        let dangling = cache.join(format!("runtime-v0-test-rt{:016x}-heap1.alias", 1));
        fs::write(&dangling, format!("runtime-v0-test-rt{:016x}-heap1.o\n", 2))
            .expect("write dangling alias");
        let escaping = cache.join(format!("runtime-v0-test-rt{:016x}-heap1.alias", 3));
        fs::write(&escaping, "../runtime-v0-test-rt0000000000000004-heap1.o\n")
            .expect("write escaping alias");
        assert_eq!(storage::read_runtime_cache_alias(&dangling).map(|p| p.exists()), Some(false));
        assert_eq!(storage::read_runtime_cache_alias(&escaping), None);

        let prepared = prepare_runtime_object(
            8 * 1024 * 1024,
            Target::detect_host(),
            RuntimeFeatures::none(),
            false,
        )
        .expect("prepare runtime object beside stale aliases");
        assert!(prepared.path.exists());
        assert!(!dangling.exists(), "a dangling alias must be pruned");
        assert!(!escaping.exists(), "an escaping alias must be pruned");
        drop(prepared);
        let _ = fs::remove_dir_all(&root);
    }
