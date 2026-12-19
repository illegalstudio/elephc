//! Purpose:
//! Native binary runner helpers for assembling runtimes, linking objects, and executing codegen fixtures.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Handles platform-specific linker flags, qemu ARM64 execution, and runtime object caching
//!   (one on-disk object per runtime shape, shared across nextest's per-test processes).
//! - Archived CI shards trust the bridge staticlibs packaged by the build job,
//!   avoiding source-mtime rebuilds and network access on test runners.
//! - Translates typed runtime requirements through `LinkPlan` and supplies a test-only,
//!   system-header-aligned build of the embedded PCRE2 shim.
//! - Supplies the managed native curl chain, the managed native libxml2 artifact, and the
//!   managed libzip chain as exact archives (`curl_native`, `xml_native`, `zip_native`)
//!   whenever a fixture links those bridges.
//! - Per-test assembly is fed to `as` over stdin so no intermediate `test.s`
//!   file is written, which shaves ~1/3 of the file-system events the macOS
//!   `syspolicyd` / on-access AV scans inspect during a full `cargo test`.

use std::io::{Read as _, Write as _};
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use super::*;

/// Set once this process has requested the FFI `php-src-fixtures` staticlib build.
static FFI_FIXTURE_BRIDGE_BUILT: OnceLock<()> = OnceLock::new();

/// Reports whether codegen fixtures should build the official CUBRID CCI profile.
fn pdo_cubrid_enabled() -> bool {
    cfg!(feature = "pdo-cubrid") || std::env::var_os("ELEPHC_PDO_CUBRID").is_some()
}

/// Reports whether codegen fixtures should build and link the FreeTDS PDO profile.
fn pdo_dblib_enabled() -> bool {
    cfg!(feature = "pdo-dblib") || std::env::var_os("ELEPHC_PDO_DBLIB").is_some()
}

/// Reports whether codegen fixtures should build the pure-Rust Firebird PDO profile.
fn pdo_firebird_enabled() -> bool {
    cfg!(feature = "pdo-firebird") || std::env::var_os("ELEPHC_PDO_FIREBIRD").is_some()
}

/// Reports whether codegen fixtures should build and link the system ODBC profile.
fn pdo_odbc_enabled() -> bool {
    cfg!(feature = "pdo-odbc") || std::env::var_os("ELEPHC_PDO_ODBC").is_some()
}

/// Reports whether codegen fixtures should build the Informix CLI/ODBC profile.
fn pdo_informix_enabled() -> bool {
    cfg!(feature = "pdo-informix") || std::env::var_os("ELEPHC_PDO_INFORMIX").is_some()
}

/// Reports whether codegen fixtures should build the IBM Db2 CLI/ODBC profile.
fn pdo_ibm_enabled() -> bool {
    cfg!(feature = "pdo-ibm") || std::env::var_os("ELEPHC_PDO_IBM").is_some()
}

/// Reports whether codegen fixtures should build Microsoft PDO_SQLSRV.
fn pdo_sqlsrv_enabled() -> bool {
    cfg!(feature = "pdo-sqlsrv") || std::env::var_os("ELEPHC_PDO_SQLSRV").is_some()
}

/// Reports whether codegen fixtures should build the Oracle Instant Client profile.
fn pdo_oci_enabled() -> bool {
    cfg!(feature = "pdo-oci") || std::env::var_os("ELEPHC_PDO_OCI").is_some()
}

/// Describes a Rust bridge staticlib needed by codegen integration fixtures.
struct TestBridgeStaticlib {
    /// Linker library name requested by the compiled program.
    lib_name: &'static str,
    /// Cargo package that produces `lib<lib_name>.a` for tests.
    package: &'static str,
    /// PHP extension names this bridge identifies, mirroring `php_extensions` in the
    /// production bridge table. Empty for bridges with no distinct extension surface.
    php_extensions: &'static [&'static str],
}

/// Lists bridge staticlibs that codegen fixtures may link through `extra_link_libs`.
const TEST_BRIDGE_STATICLIBS: &[TestBridgeStaticlib] = &[
    TestBridgeStaticlib {
        lib_name: "elephc_sysv",
        package: "elephc-sysv",
        php_extensions: &["sysvmsg", "sysvsem", "sysvshm"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_tidy",
        package: "elephc-tidy",
        php_extensions: &["tidy"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_tokenizer",
        package: "elephc-tokenizer",
        php_extensions: &["tokenizer"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_filter",
        package: "elephc-filter",
        php_extensions: &["filter"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_uri",
        package: "elephc-uri",
        php_extensions: &["uri"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_tls",
        package: "elephc-tls",
        php_extensions: &["openssl"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_pdo",
        package: "elephc-pdo",
        // This archive backs both PDO and mysqli; the injected surface reports which
        // extension is actually present, matching the production bridge table.
        php_extensions: &[],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_crypto",
        package: "elephc-crypto",
        php_extensions: &["hash"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_openssl",
        package: "elephc-openssl",
        php_extensions: &["openssl"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_bcmath",
        package: "elephc-bcmath",
        php_extensions: &["bcmath"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_gmp",
        package: "elephc-gmp",
        php_extensions: &["gmp"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_sodium",
        package: "elephc-sodium",
        php_extensions: &["sodium"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_password",
        package: "elephc-password",
        php_extensions: &[],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_random",
        package: "elephc-random",
        php_extensions: &["random"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_uri",
        package: "elephc-uri",
        php_extensions: &["uri"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_mbstring",
        package: "elephc-mbstring",
        php_extensions: &["mbstring"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_iconv",
        package: "elephc-iconv",
        php_extensions: &["iconv"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_pcntl",
        package: "elephc-pcntl",
        php_extensions: &["pcntl", "posix"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_proc",
        package: "elephc-proc",
        php_extensions: &[],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_phar",
        package: "elephc-phar",
        php_extensions: &["Phar"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_tz",
        package: "elephc-tz",
        php_extensions: &[],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_image",
        package: "elephc-image",
        php_extensions: &["gd"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_magician",
        package: "elephc-magician",
        php_extensions: &[],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_reference",
        package: "elephc-reference",
        php_extensions: &[],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_curl",
        package: "elephc-curl",
        php_extensions: &["curl"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_zip",
        package: "elephc-zip",
        php_extensions: &["zip"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_fileinfo",
        package: "elephc-fileinfo",
        php_extensions: &["fileinfo"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_ftp",
        package: "elephc-ftp",
        php_extensions: &["ftp"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_readline",
        package: "elephc-readline",
        php_extensions: &["readline"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_xml",
        package: "elephc-xml",
        php_extensions: &["xml", "xmlwriter", "SimpleXML"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_intl",
        package: "elephc-intl",
        php_extensions: &["intl"],
    },
    TestBridgeStaticlib {
        lib_name: "elephc_ffi",
        package: "elephc-ffi",
        php_extensions: &["ffi"],
    },
];

/// Default timeout for executing one compiled codegen fixture binary.
const DEFAULT_BINARY_TIMEOUT_SECS: u64 = 60;

/// Typed linker requirements returned by the codegen fixture compiler.
#[derive(Clone, Debug, Default)]
pub(crate) struct TestLinkRequirements {
    checker_libraries: Vec<String>,
    runtime_requirements: Vec<elephc::codegen::LinkRequirement>,
    legacy_libraries: Vec<String>,
}

impl TestLinkRequirements {
    /// Preserves checker provenance and typed runtime requirements for test-only planning.
    pub(crate) fn new(
        checker_libraries: Vec<String>,
        runtime_requirements: Vec<elephc::codegen::LinkRequirement>,
    ) -> Self {
        let mut legacy_libraries = checker_libraries.clone();
        for requirement in &runtime_requirements {
            let name = match requirement {
                elephc::codegen::LinkRequirement::NativePackage(package) => *package,
                elephc::codegen::LinkRequirement::Bridge(bridge) => *bridge,
                elephc::codegen::LinkRequirement::SystemLibrary(library) => library,
            };
            if !legacy_libraries.iter().any(|existing| existing == name) {
                legacy_libraries.push(name.to_string());
            }
        }
        Self {
            checker_libraries,
            runtime_requirements,
            legacy_libraries,
        }
    }
}

impl std::ops::Deref for TestLinkRequirements {
    type Target = [String];

    /// Exposes a read-only flattened name view for existing requirement assertions.
    fn deref(&self) -> &Self::Target {
        &self.legacy_libraries
    }
}

/// Which assembler the harness uses, from `ELEPHC_TEST_ASM`: unset is the in-tree assembler
/// with the system assembler as fallback (what the CLI does), `system` forces `as`, and `both`
/// assembles every listing twice and fails when the two objects differ.
pub(crate) fn test_asm_mode() -> elephc::asm_driver::AsmMode {
    static MODE: OnceLock<elephc::asm_driver::AsmMode> = OnceLock::new();
    *MODE.get_or_init(|| {
        elephc::asm_driver::AsmMode::parse(std::env::var("ELEPHC_TEST_ASM").ok().as_deref())
    })
}

/// Assemble `asm` to `obj_path` through the library entry the CLI uses: in process on macOS
/// AArch64 (falling back to `as` for a listing outside the in-tree subset), `as` through its
/// stdin everywhere else, so no intermediate `.s` file is created.
pub(crate) fn assemble_from_stdin(asm: &str, obj_path: &Path) {
    let _phase = fixture_phase_timing("assemble");
    if let Some(phase) = &_phase { phase.assembly_input(asm); }
    let _cpu_token = super::machine_slots::acquire();
    if let Err(error) = elephc::asm_driver::assemble_text(target(), asm, obj_path, test_asm_mode()) {
        super::diagnostics::preserve_assembler_failure(asm);
        panic!("{error}");
    }
}

/// Returns the directory every test process shares for assembled runtime objects.
///
/// `ELEPHC_TEST_RUNTIME_CACHE_DIR` overrides the location; otherwise the objects live under
/// the system temp dir. nextest runs every test in its own process, so a per-process cache
/// re-generated and re-assembled the ~2 MB runtime for every single test (about a third of a
/// trivial fixture's wall time); this directory lets processes share one object per runtime
/// shape while the content hash in the file name keeps distinct shapes apart.
fn runtime_cache_dir() -> std::path::PathBuf {
    static DIR: OnceLock<std::path::PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::var_os("ELEPHC_TEST_RUNTIME_CACHE_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join("elephc_test_runtime_cache"));
        fs::create_dir_all(&dir).expect("failed to create the runtime object cache directory");
        dir
    })
    .clone()
}

/// File-name tag of the active assembler mode: empty for the default in-tree assembler,
/// `_sys` for the system assembler, `_both` for the verify-both mode.
pub(crate) fn asm_mode_tag() -> &'static str {
    match test_asm_mode() {
        elephc::asm_driver::AsmMode::Auto => "",
        elephc::asm_driver::AsmMode::System => "_sys",
        elephc::asm_driver::AsmMode::Verify => "_both",
    }
}

/// Returns a runtime object assembled from `runtime_asm`, reusing the on-disk copy when
/// another process (or an earlier run on this machine) already assembled it.
///
/// The key is the target name plus an FNV-1a hash of the full runtime assembly, so
/// feature-gated runtimes, custom heap sizes and targets get distinct objects. A miss
/// assembles into a process-unique temporary file in the same directory and renames it into
/// place: a concurrent reader never sees a partially written object, and when two processes
/// race on the same key both copies are byte-identical, so whichever rename lands last is as
/// good as the other.
fn disk_cached_runtime_obj(runtime_asm: &str) -> std::path::PathBuf {
    static TEMP_ID: AtomicU64 = AtomicU64::new(0);
    let hash = runtime_asm_hash(runtime_asm);
    let dir = runtime_cache_dir();
    // The assembler mode is part of the name: an object `as` wrote must not stand in for one
    // the in-tree assembler is asked to write (or `both` is asked to verify), or the switch
    // would silently stop covering the runtime object.
    let mode_tag = asm_mode_tag();
    let obj_path = dir.join(format!("runtime_{}_{hash:016x}{mode_tag}.o", target().as_str()));
    if fs::metadata(&obj_path).map(|meta| meta.len() > 0).unwrap_or(false) {
        return obj_path;
    }
    let temp_path = dir.join(format!(
        "runtime_{}_{hash:016x}.{}.{}.tmp",
        target().as_str(),
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::SeqCst)
    ));
    assemble_from_stdin(runtime_asm, &temp_path);
    if let Err(err) = fs::rename(&temp_path, &obj_path) {
        let _ = fs::remove_file(&temp_path);
        assert!(
            obj_path.exists(),
            "failed to publish runtime object {}: {err}",
            obj_path.display()
        );
    }
    obj_path
}

/// Returns the cached base runtime object path, assembling the runtime on first call.
/// Generates an 8_388_608-byte heap runtime without optional feature families, assembles it
/// through the shared on-disk cache, and keeps the path for the rest of the process.
pub(crate) fn get_runtime_obj() -> &'static Path {
    RUNTIME_OBJ.get_or_init(|| {
        // The shared test runtime is a superset: fixtures that inline the mixed-string
        // ladder (notably the tokenizer prelude's PhpToken) need the handler-pop and
        // shallow-clone families even without a source-level handler or clone.
        let runtime_asm = elephc::codegen::generate_runtime_with_features(
            8_388_608,
            target(),
            elephc::codegen::RuntimeFeatures {
                handler_state: true,
                object_clone: true,
                ..elephc::codegen::RuntimeFeatures::none()
            },
        );
        disk_cached_runtime_obj(&runtime_asm)
    })
}

/// In-process memo of runtime objects by request identity, in front of the on-disk aliases.
static BY_IDENTITY: OnceLock<Mutex<std::collections::HashMap<String, std::path::PathBuf>>> =
    OnceLock::new();

/// Forgets the in-process identity memo so a test can exercise the on-disk alias path, the one
/// a fresh process (nextest runs one per test) takes.
#[cfg(test)]
pub(crate) fn forget_identity_memo_for_tests() {
    if let Some(memo) = BY_IDENTITY.get() {
        memo.lock().expect("runtime identity cache poisoned").clear();
    }
}

/// Returns a cached runtime object assembled from the exact runtime assembly string.
///
/// The in-process map answers repeated requests without hashing the file system; the
/// shared on-disk cache behind it answers them across processes, which is what nextest's
/// process-per-test model needs for the cache to pay off at all.
///
/// A [`RuntimeAsm`] request is resolved through its build-identity alias first, so a hit never
/// generates the assembly text at all; plain strings (and an alias miss) fall back to the
/// content hash of the generated text, then record the alias for the next process.
pub(crate) fn runtime_obj_for_asm<S: RuntimeSource + ?Sized>(runtime: &S) -> std::path::PathBuf {
    let _phase = fixture_phase_timing("runtime-obj");
    if let Some(identity) = runtime.identity() {
        let memo = BY_IDENTITY.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
        let mut memo = memo.lock().expect("runtime identity cache poisoned");
        if let Some(path) = memo.get(&identity) {
            return path.clone();
        }
        let alias = runtime_alias_path(&identity);
        let obj_path = match read_runtime_alias(&alias) {
            Some(obj_path) => obj_path,
            None => {
                let obj_path = content_cached_runtime_obj(runtime.asm());
                write_runtime_alias(&alias, &obj_path);
                obj_path
            }
        };
        memo.insert(identity, obj_path.clone());
        return obj_path;
    }
    content_cached_runtime_obj(runtime.asm())
}

/// Resolves runtime assembly text to an object through the content-hash caches.
fn content_cached_runtime_obj(runtime_asm: &str) -> std::path::PathBuf {
    let hash = runtime_asm_hash(runtime_asm);
    let cache = RUNTIME_OBJS_BY_ASM.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let mut cache = cache.lock().expect("runtime asm cache poisoned");
    if let Some(path) = cache.get(&hash) {
        return path.clone();
    }
    let obj_path = disk_cached_runtime_obj(runtime_asm);
    cache.insert(hash, obj_path.clone());
    obj_path
}

/// Returns the alias file that maps a runtime request identity to its content-named object.
pub(crate) fn runtime_alias_path(identity: &str) -> std::path::PathBuf {
    // The assembler mode is part of the alias name, like it is part of the object name: an
    // alias written under one mode must never resolve to another mode's object.
    runtime_cache_dir().join(format!("alias_{}_{identity}{}", target().as_str(), asm_mode_tag()))
}

/// Reads an alias and returns the object it names when that object still exists and is non-empty.
fn read_runtime_alias(alias: &Path) -> Option<std::path::PathBuf> {
    let name = fs::read_to_string(alias).ok()?;
    let name = name.trim();
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let obj_path = runtime_cache_dir().join(name);
    fs::metadata(&obj_path).ok().filter(|meta| meta.len() > 0)?;
    Some(obj_path)
}

/// Publishes an alias atomically; failing to write one only costs the next process a generation.
fn write_runtime_alias(alias: &Path, obj_path: &Path) {
    static TEMP_ID: AtomicU64 = AtomicU64::new(0);
    let Some(name) = obj_path.file_name().and_then(|name| name.to_str()) else { return };
    let temp = alias.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        TEMP_ID.fetch_add(1, Ordering::SeqCst)
    ));
    if fs::write(&temp, name).is_err() || fs::rename(&temp, alias).is_err() {
        let _ = fs::remove_file(&temp);
    }
}

/// Computes a stable FNV-1a hash for runtime assembly cache keys.
fn runtime_asm_hash(asm: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in asm.bytes() {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Returns a base runtime object with a custom heap size, through the shared on-disk cache.
/// Generates ARM64/x86_64 runtime assembly without optional feature families; used by tests
/// that need non-default heap sizes.
pub(crate) fn assemble_custom_runtime(heap_size: usize) -> std::path::PathBuf {
    let runtime_asm = elephc::codegen::generate_runtime_with_features(
        heap_size,
        target(),
        elephc::codegen::RuntimeFeatures {
            handler_state: true,
            object_clone: true,
            ..elephc::codegen::RuntimeFeatures::none()
        },
    );
    disk_cached_runtime_obj(&runtime_asm)
}

#[cfg(test)]
mod runtime_cache_tests {
    use super::*;

    /// Two requests for the same runtime assembly share one on-disk object, a different
    /// assembly gets a different one, and every returned object is a non-empty file.
    #[test]
    fn runtime_objects_are_shared_on_disk_by_assembly_hash() {
        let base_features = elephc::codegen::RuntimeFeatures {
            handler_state: true,
            object_clone: true,
            ..elephc::codegen::RuntimeFeatures::none()
        };
        let base = elephc::codegen::generate_runtime_with_features(
            8_388_608,
            target(),
            base_features,
        );
        let bigger = elephc::codegen::generate_runtime_with_features(
            16_777_216,
            target(),
            base_features,
        );
        let first = disk_cached_runtime_obj(&base);
        let second = disk_cached_runtime_obj(&base);
        let other = disk_cached_runtime_obj(&bigger);
        assert_eq!(first, second);
        assert_ne!(first, other);
        for path in [&first, &other] {
            assert!(fs::metadata(path).unwrap().len() > 0, "{}", path.display());
            assert!(path.starts_with(runtime_cache_dir()));
        }
        assert_eq!(get_runtime_obj(), runtime_obj_for_asm(&base).as_path());
        assert_eq!(assemble_custom_runtime(16_777_216), other);
    }

    /// The harness assembles through the library's in-tree assembler on macOS AArch64 (the
    /// counter moves) and never on any other target (the counter stays zero), unless
    /// `ELEPHC_TEST_ASM=system` forces the system assembler.
    #[test]
    fn the_harness_takes_the_in_tree_assembler_only_where_it_applies() {
        let dir = std::env::temp_dir().join(format!("elephc_harness_asm_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let object = dir.join("probe.o");
        let listing = if target().arch == Arch::AArch64 {
            ".globl _probe\n.p2align 2\n_probe:\n    mov x0, #1\n    ret\n"
        } else {
            ".globl probe\nprobe:\n    ret\n"
        };
        let before = elephc::asm_driver::counters();
        assemble_from_stdin(listing, &object);
        let after = elephc::asm_driver::counters();
        assert!(fs::metadata(&object).unwrap().len() > 0);
        let expected = elephc::asm_driver::applies_to(target())
            && test_asm_mode() != elephc::asm_driver::AsmMode::System;
        if expected {
            assert!(after.in_tree > before.in_tree, "the in-tree assembler was not taken");
        } else {
            assert_eq!(after.in_tree, before.in_tree);
            assert_eq!(after.in_tree, 0, "the in-tree assembler ran on a target it does not cover");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

/// Returns the bridge staticlibs requested by a fixture's effective link libraries.
fn requested_bridge_staticlibs<'a>(actual_link_libs: &[&str]) -> Vec<&'a TestBridgeStaticlib> {
    TEST_BRIDGE_STATICLIBS
        .iter()
        .filter(|bridge| actual_link_libs.iter().any(|lib| *lib == bridge.lib_name))
        .collect()
}

/// Maps the bridges a fixture links to the PHP extension names `extension_loaded()` must
/// report, mirroring what `pipeline::backend` does with `linker::php_extensions_for_lib`.
///
/// That table lives in the `elephc` BINARY crate and is unreachable from an integration
/// test, so the mapping is carried on `TEST_BRIDGE_STATICLIBS` — the list this harness
/// already mirrors from it — rather than invented per test.
pub(crate) fn test_linked_extensions(required_libraries: &[String]) -> Vec<String> {
    let mut extensions: Vec<String> = Vec::new();
    for bridge in TEST_BRIDGE_STATICLIBS {
        if !required_libraries.iter().any(|lib| lib == bridge.lib_name) {
            continue;
        }
        for extension in bridge.php_extensions {
            if !extensions.iter().any(|existing| existing == extension) {
                extensions.push(extension.to_string());
            }
        }
    }
    extensions
}

#[cfg(test)]
mod bridge_extension_tests {
    use super::*;

    /// Verifies distinct bridge extensions are reported while PDO's shared archive is not.
    #[test]
    fn bridge_extension_metadata_matches_distinct_and_shared_surfaces() {
        let linked = vec![
            "elephc_tokenizer".to_string(),
            "elephc_pdo".to_string(),
            "elephc_iconv".to_string(),
            "elephc_pcntl".to_string(),
            "elephc_curl".to_string(),
        ];
        assert_eq!(
            test_linked_extensions(&linked),
            ["tokenizer", "iconv", "pcntl", "posix", "curl"]
        );
    }
}

/// Locks `BRIDGE_STATICLIB_BUILD_LOCK`, recovering the guard if an earlier holder
/// panicked while it was held (poisoning it) instead of re-panicking on every later
/// call. One fixture's bridge-build failure must stay that fixture's own loud,
/// attributed failure -- it must not turn every OTHER fixture that merely shares this
/// process into a misleading `PoisonError` that names no real cause. The guarded
/// payload is `()`: a panic while holding this lock only ever happens mid `cargo
/// build`/`fs::copy`, never mid-mutation of shared state, so there is nothing a panic
/// could have left inconsistent and recovering is always safe. Mirrors the identical
/// `lock_recover` pattern already used for FFI-facing locks in
/// `elephc-curl`/`elephc-pdo`/`elephc-image` (F-QUAL-02), applied here to the harness's
/// own build-serialization lock instead of a bridge's runtime state.
fn lock_bridge_staticlib_build() -> std::sync::MutexGuard<'static, ()> {
    BRIDGE_STATICLIB_BUILD_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Waits briefly for a concurrent nextest process to finish writing one bridge archive.
fn wait_for_bridge_archive(path: &Path) -> bool {
    for _ in 0..100 {
        if path.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// Builds any requested bridge staticlibs missing from the debug target directory.
fn ensure_bridge_staticlibs(actual_link_libs: &[&str], bridge_staticlib_dir: &Path) {
    let _guard = lock_bridge_staticlib_build();
    for bridge in requested_bridge_staticlibs(actual_link_libs) {
        let archive_path = bridge_staticlib_dir.join(format!("lib{}.a", bridge.lib_name));
        if prebuilt_bridge_staticlibs_are_trusted() {
            assert!(archive_path.is_file(),
                "missing prebuilt bridge {}; restore the matching CI build artifact", archive_path.display());
            if bridge.lib_name == "elephc_pdo" {
                let required = requested_pdo_features();
                let marker = bridge_staticlib_dir.join("elephc-pdo-features.txt");
                let advertised = std::fs::read_to_string(&marker)
                    .expect("prebuilt PDO archive requires its validated feature manifest");
                assert!(prebuilt_pdo_features_match(&required, &advertised),
                    "prebuilt PDO features do not match {:?}; restore the matching CI variant", required);
            }
            continue;
        }
        if bridge_confirmed_in_process(&archive_path) {
            continue;
        }
        let requires_libpq_profile = bridge.lib_name == "elephc_pdo"
            && std::env::var_os("ELEPHC_PDO_LIBPQ").is_some()
            && LIBPQ_BRIDGE_BUILT.get().is_none();
        let requires_dblib_profile = bridge.lib_name == "elephc_pdo"
            && pdo_dblib_enabled()
            && DBLIB_BRIDGE_BUILT.get().is_none();
        let requires_firebird_profile = bridge.lib_name == "elephc_pdo"
            && pdo_firebird_enabled()
            && FIREBIRD_BRIDGE_BUILT.get().is_none();
        let requires_odbc_profile = bridge.lib_name == "elephc_pdo"
            && (pdo_odbc_enabled()
                || pdo_informix_enabled()
                || pdo_ibm_enabled()
                || pdo_sqlsrv_enabled())
            && ODBC_BRIDGE_BUILT.get().is_none();
        let requires_oci_profile = bridge.lib_name == "elephc_pdo"
            && pdo_oci_enabled()
            && OCI_BRIDGE_BUILT.get().is_none();
        let requires_cubrid_profile = bridge.lib_name == "elephc_pdo"
            && pdo_cubrid_enabled()
            && CUBRID_BRIDGE_BUILT.get().is_none();
        // The FFI corpus expects the php-src test-extension symbols (`bug79096`,
        // `bug_gh9090`, …). They live behind `php-src-fixtures`, so this harness always asks
        // cargo for that feature profile; an already-fresh archive is a no-op build.
        let requires_ffi_fixture_profile = bridge.lib_name == "elephc_ffi"
            && FFI_FIXTURE_BRIDGE_BUILT.get().is_none()
            && (std::env::var_os("ELEPHC_TEST_PREBUILT_BRIDGES").is_none()
                || !archive_path.exists());
        if !requires_libpq_profile
            && !requires_dblib_profile
            && !requires_firebird_profile
            && !requires_odbc_profile
            && !requires_oci_profile
            && !requires_cubrid_profile
            && !requires_ffi_fixture_profile
            && (std::env::var_os("ELEPHC_TEST_PREBUILT_BRIDGES").is_some()
                || !bridge_staticlib_needs_build(&archive_path, bridge.package))
        {
            confirm_bridge_in_process(&archive_path);
            continue;
        }

        let (release_build, build_target_dir) = bridge_build_target(bridge_staticlib_dir);
        let mut command = Command::new("cargo");
        command.args(["build", "-p", bridge.package]);
        if release_build {
            command.arg("--release");
        }
        if let Some(target_dir) = &build_target_dir {
            command.env("CARGO_TARGET_DIR", target_dir);
        }
        if bridge.lib_name == "elephc_pdo" {
            let mut features = Vec::new();
            if std::env::var_os("ELEPHC_PDO_LIBPQ").is_some() {
                features.push("libpq-gss");
            }
            if pdo_dblib_enabled() {
                features.push("dblib");
            }
            if pdo_firebird_enabled() {
                features.push("firebird");
            }
            if pdo_odbc_enabled() {
                features.push("odbc");
            }
            if pdo_informix_enabled() {
                features.push("informix");
            }
            if pdo_ibm_enabled() {
                features.push("ibm");
            }
            if pdo_sqlsrv_enabled() {
                features.push("sqlsrv");
            }
            if pdo_oci_enabled() {
                features.push("oci");
            }
            if pdo_cubrid_enabled() {
                features.push("cubrid");
            }
            if !features.is_empty() {
                command.args(["--features", &features.join(",")]);
            }
        } else if bridge.package == "elephc-ffi" {
            command.args(["--features", "php-src-fixtures"]);
        }
        let status = command
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .unwrap_or_else(|err| {
                panic!(
                    "failed to run cargo build for bridge staticlib {}: {}",
                    bridge.package, err
                )
            });
        assert!(
            status.success(),
            "failed to build bridge staticlib {}",
            bridge.package
        );
        // nextest runs each test in its own process, so a sibling process may be
        // rewriting the shared archive between this build and this check. Wait for the
        // other writer to finish; a second build repairs a genuinely stale artifact.
        if !wait_for_bridge_archive(&archive_path) {
            let mut retry_command = Command::new("cargo");
            retry_command.args(["build", "-p", bridge.package]);
            if release_build {
                retry_command.arg("--release");
            }
            if let Some(target_dir) = &build_target_dir {
                retry_command.env("CARGO_TARGET_DIR", target_dir);
            }
            let retry = retry_command
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .status();
            if retry.is_ok_and(|status| status.success()) {
                let _ = wait_for_bridge_archive(&archive_path);
            }
        }
        assert!(
            archive_path.exists(),
            "bridge staticlib {} was built but {} is still missing",
            bridge.package,
            archive_path.display()
        );
        mark_bridge_confirmed(&archive_path);
        confirm_bridge_in_process(&archive_path);
        if requires_libpq_profile {
            let _ = LIBPQ_BRIDGE_BUILT.set(());
        }
        if requires_dblib_profile {
            let _ = DBLIB_BRIDGE_BUILT.set(());
        }
        if requires_firebird_profile {
            let _ = FIREBIRD_BRIDGE_BUILT.set(());
        }
        if requires_odbc_profile {
            let _ = ODBC_BRIDGE_BUILT.set(());
        }
        if requires_ffi_fixture_profile {
            let _ = FFI_FIXTURE_BRIDGE_BUILT.set(());
            // Tell the linker this process deliberately wants the fixture archive; without
            // this, its stale-archive guard would rebuild the clean profile during the first
            // FFI test compile.
            std::env::set_var("ELEPHC_FFI_FIXTURES", "1");
        }
        if requires_oci_profile {
            let _ = OCI_BRIDGE_BUILT.set(());
        }
        if requires_cubrid_profile {
            let _ = CUBRID_BRIDGE_BUILT.set(());
        }
    }
}

/// Computes the optional driver configuration required by this test executable.
fn requested_pdo_features() -> Vec<&'static str> {
    let enabled = [
        (std::env::var_os("ELEPHC_PDO_LIBPQ").is_some(), "libpq-gss"),
        (pdo_dblib_enabled(), "dblib"),
        (pdo_firebird_enabled(), "firebird"),
        (pdo_odbc_enabled(), "odbc"),
        (pdo_informix_enabled(), "informix"),
        (pdo_ibm_enabled(), "ibm"),
        (pdo_sqlsrv_enabled(), "sqlsrv"),
        (pdo_oci_enabled(), "oci"),
        (pdo_cubrid_enabled(), "cubrid"),
    ];
    enabled.into_iter().filter_map(|(enabled, name)| enabled.then_some(name)).collect()
}

/// Requires an exact driver set, independent of the feature declaration order.
fn prebuilt_pdo_features_match(required: &[&str], advertised: &str) -> bool {
    let required: std::collections::BTreeSet<_> = required.iter().copied().collect();
    let advertised: std::collections::BTreeSet<_> = advertised.trim().split(',')
        .filter(|feature| !feature.is_empty()).collect();
    required == advertised
}

#[cfg(test)]
mod prebuilt_pdo_feature_tests {
    use super::prebuilt_pdo_features_match;

    /// Default builds must not accidentally link an optional system driver.
    #[test]
    fn prebuilt_pdo_rejects_missing_and_extra_driver_features() {
        assert!(prebuilt_pdo_features_match(&[], "\n"));
        assert!(!prebuilt_pdo_features_match(&["libpq-gss"], "\n"));
        assert!(!prebuilt_pdo_features_match(&[], "libpq-gss\n"));
        assert!(!prebuilt_pdo_features_match(&["oci"], "odbc\n"));
    }

    /// Identical feature sets can be serialized in either order.
    #[test]
    fn prebuilt_pdo_accepts_only_the_requested_driver_set() {
        assert!(prebuilt_pdo_features_match(&["libpq-gss"], "libpq-gss\n"));
        assert!(prebuilt_pdo_features_match(&["oci", "odbc"], "odbc,oci\n"));
        assert!(!prebuilt_pdo_features_match(&["oci", "odbc"], "oci\n"));
    }
}

/// Builds bridge archives needed by CLI-based fixtures before invoking the compiler binary.
pub(crate) fn ensure_cli_bridge_staticlibs(actual_link_libs: &[&str]) {
    ensure_bridge_staticlibs(actual_link_libs, &bridge_staticlib_dir());
}

/// Pins CLI subprocesses to the same trusted archives used by archived test fixtures.
/// Explicit linker overrides avoid comparing build-job artifacts with newer checkout
/// timestamps. Ordinary local runs retain the compiler's source freshness checks.
pub(crate) fn configure_prebuilt_cli_bridges(command: &mut Command) {
    if !prebuilt_bridge_staticlibs_are_trusted() {
        return;
    }
    let directory = bridge_staticlib_dir().canonicalize()
        .expect("resolve prebuilt CLI bridge directory");
    for bridge in TEST_BRIDGE_STATICLIBS {
        command.env(prebuilt_cli_bridge_variable(bridge.lib_name), &directory);
    }
}

/// Uses the production OpenSSL bridge override, distinct from the native package path.
fn prebuilt_cli_bridge_variable(lib_name: &str) -> String {
    if lib_name == "elephc_openssl" {
        "ELEPHC_OPENSSL_BRIDGE_LIB_DIR".to_string()
    } else {
        format!("{}_LIB_DIR", lib_name.to_ascii_uppercase())
    }
}

#[cfg(test)]
mod prebuilt_cli_bridge_variable_tests {
    use super::prebuilt_cli_bridge_variable;

    /// The OpenSSL exception must not trigger a hidden rebuild in archived CLI fixtures.
    #[test]
    fn prebuilt_cli_openssl_uses_the_bridge_override() {
        assert_eq!(prebuilt_cli_bridge_variable("elephc_openssl"), "ELEPHC_OPENSSL_BRIDGE_LIB_DIR");
        assert_eq!(prebuilt_cli_bridge_variable("elephc_crypto"), "ELEPHC_CRYPTO_LIB_DIR");
    }
}

/// Builds (or reuses, if fresh) the curl-aware magician archive a fixture that links BOTH
/// `elephc_magician` (it calls `eval()`) and `elephc_curl` (it uses the curl surface, inside
/// or outside eval) needs. Mirrors the production fix in `src/linker/bridges.rs`'s
/// `BridgeStaticlib::magician_curl_archive_path`/`build_magician_curl_staticlib` exactly,
/// for the identical reason documented there: `crates/elephc-magician`'s default build
/// (`cargo build -p elephc-magician`, no features) never compiles curl's eval homes in at
/// all (`crates/elephc-magician/src/interpreter/builtins/curl/mod.rs`'s module doc), so a
/// fixture that needs `curl_init()` et al. reachable from `eval()` needs a SEPARATE archive
/// built `--features curl` — and that build must land at a DISTINCT filename
/// (`libelephc_magician_curl.a`), built into an ISOLATED `--target-dir`, never written
/// in-place over the plain `libelephc_magician.a` every curl-free eval fixture in this same
/// test binary already relies on. `cargo test` runs multiple test binaries (and, within one
/// binary, multiple `#[test]` functions) concurrently, so an in-place-overwrite approach
/// here would risk the exact cross-test contamination the production bug report documents:
/// a curl-free eval fixture racing against this build could pick up a stale curl-aware
/// `libelephc_magician.a` and fail to link.
///
/// Guarded by `BRIDGE_STATICLIB_BUILD_LOCK` (the same lock `ensure_bridge_staticlibs`
/// takes) so two fixtures needing this in parallel do not race the same `cargo build`.
///
/// Archived CI shards (`ELEPHC_TEST_PREBUILT_BRIDGES=1`) trust a prebuilt copy the
/// build-archive job placed alongside every other bridge instead of ever attempting the
/// `cargo build` below: those shards run from an extracted nextest archive with
/// `CARGO_NET_OFFLINE=true` and no cargo registry cache restored, so an on-demand
/// `cargo build -p elephc-magician --features curl` there cannot resolve its
/// dependency graph at all -- it fails immediately with "no matching package named `X`
/// found ... offline mode", which is exactly what happened before the build-archive
/// jobs started producing this artifact (see .config/nextest.toml's
/// `[[profile.ci.archive.include]]` list and the "Build curl-aware magician staticlib"
/// step in .github/workflows/ci.yml). If the trusted copy is somehow still missing,
/// fail loudly and immediately with a message that names the real cause instead of
/// falling through into that same doomed, confusing offline build.
fn ensure_magician_curl_staticlib(bridge_staticlib_dir: &Path) {
    let _guard = lock_bridge_staticlib_build();

    let archive_path = bridge_staticlib_dir.join("libelephc_magician_curl.a");

    if prebuilt_bridge_staticlibs_are_trusted() {
        assert!(
            archive_path.exists(),
            "ELEPHC_TEST_PREBUILT_BRIDGES is set but {} is missing -- the build-archive \
             job's nextest archive did not include the curl-aware magician staticlib. \
             See .config/nextest.toml's [[profile.ci.archive.include]] list and the \
             \"Build curl-aware magician staticlib\" step in .github/workflows/ci.yml.",
            archive_path.display()
        );
        return;
    }

    if !bridge_staticlib_needs_build(&archive_path, "elephc-magician") {
        return;
    }

    // Isolated `--target-dir`, exactly like the production fix: a plain `cargo build -p
    // elephc-magician --features curl` against the ordinary workspace `target/` would
    // overwrite the very same `libelephc_magician.a` a curl-free fixture in this same test
    // process depends on (Cargo does not vary a staticlib's output filename by feature
    // set).
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let curl_target_dir = manifest_dir.join("target/elephc-magician-curl-test-build");
    let status = Command::new("cargo")
        .args([
            "build",
            "-p",
            "elephc-magician",
            "--features",
            "curl",
            "--target-dir",
        ])
        .arg(&curl_target_dir)
        .current_dir(manifest_dir)
        .status()
        .unwrap_or_else(|err| panic!("failed to run cargo build for elephc-magician --features curl: {err}"));
    assert!(status.success(), "failed to build curl-aware elephc-magician staticlib");

    let built = curl_target_dir.join("debug/libelephc_magician.a");
    std::fs::create_dir_all(bridge_staticlib_dir).unwrap_or_else(|err| {
        panic!(
            "failed to create bridge staticlib directory {}: {err}",
            bridge_staticlib_dir.display()
        )
    });
    std::fs::copy(&built, &archive_path).unwrap_or_else(|err| {
        panic!(
            "failed to copy curl-aware magician archive from {} to {}: {err}",
            built.display(),
            archive_path.display()
        )
    });
}

/// Returns a NEW link plan with the `elephc_magician` `NamedLibrary` entry renamed to the
/// curl-aware archive — the test-harness equivalent of `src/linker/bridges.rs`'s
/// `resolve()` routing `elephc_magician` to `magician_curl_archive_path()` only when the
/// SAME plan also names `elephc_curl`. Every other item, including a magician-only plan's
/// `elephc_magician` entry (when `needs_magician_curl` is `false`), passes through
/// unchanged. Takes `&LinkPlan` and returns an owned copy rather than consuming the
/// original, so callers can keep using the original plan's borrows (e.g. `named_libraries`'
/// `Vec<&str>`) afterward.
fn magician_curl_aware_plan(
    plan: &elephc::link_plan::LinkPlan,
    needs_magician_curl: bool,
) -> elephc::link_plan::LinkPlan {
    use elephc::link_plan::LinkItem;

    let items = plan
        .items()
        .iter()
        .cloned()
        .map(|item| match item {
            LinkItem::NamedLibrary { name, origin }
                if needs_magician_curl && name == "elephc_magician" =>
            {
                LinkItem::NamedLibrary {
                    name: "elephc_magician_curl".to_string(),
                    origin,
                }
            }
            other => other,
        })
        .collect();
    elephc::link_plan::LinkPlan::from_items(items)
}

/// Reports whether a bridge staticlib is missing or older than its local build inputs.
/// Shares dependency-aware freshness with the CLI. Archived CI runs can declare
/// existing build-job artifacts authoritative through `ELEPHC_TEST_PREBUILT_BRIDGES`.
fn bridge_staticlib_needs_build(archive_path: &Path, package: &str) -> bool {
    let archive_mtime = match archive_path.metadata().and_then(|meta| meta.modified()) {
        Ok(mtime) => mtime,
        Err(_) => return true,
    };
    if prebuilt_bridge_staticlibs_are_trusted() {
        return false;
    }
    // Cargo may judge the archive fresh while the harness's wider input scan (README edits,
    // generated files inside a crate directory) still finds something newer, in which case the
    // archive's own mtime never advances. The marker records "cargo confirmed this archive at
    // time T", so such inputs trigger one confirming build instead of one per test process.
    let confirmed_at = bridge_freshness_marker(archive_path)
        .metadata()
        .and_then(|meta| meta.modified())
        .map_or(archive_mtime, |marker| marker.max(archive_mtime));
    elephc::bridge_sources::local_inputs_newer_than(Path::new(env!("CARGO_MANIFEST_DIR")), package, confirmed_at)
}

/// Returns the marker file recording when cargo last confirmed `archive_path` as current.
fn bridge_freshness_marker(archive_path: &Path) -> std::path::PathBuf {
    let mut name = archive_path.file_name().unwrap_or_default().to_os_string();
    name.push(".elephc-test-fresh");
    archive_path.with_file_name(name)
}

/// Records that cargo just confirmed the archive; failing to write the marker only costs a
/// repeated confirmation, never correctness.
fn mark_bridge_confirmed(archive_path: &Path) {
    let _ = fs::write(bridge_freshness_marker(archive_path), b"");
}

/// Archives this process already confirmed current, so a process spawns cargo at most once per
/// archive however many fixtures link it.
static CONFIRMED_BRIDGES: OnceLock<Mutex<std::collections::HashSet<std::path::PathBuf>>> =
    OnceLock::new();

/// Returns whether this process already confirmed `archive_path`.
fn bridge_confirmed_in_process(archive_path: &Path) -> bool {
    CONFIRMED_BRIDGES
        .get_or_init(|| Mutex::new(std::collections::HashSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(archive_path)
}

/// Remembers that this process confirmed `archive_path`.
fn confirm_bridge_in_process(archive_path: &Path) {
    CONFIRMED_BRIDGES
        .get_or_init(|| Mutex::new(std::collections::HashSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(archive_path.to_path_buf());
}

/// Returns the cargo arguments and target directory that rebuild archives in `bridge_staticlib_dir`.
///
/// The directory the harness links from must be the one cargo writes to, so the spawned build is
/// pointed at the parent of the profile directory the archives are read from.
fn bridge_build_target(bridge_staticlib_dir: &Path) -> (bool, Option<std::path::PathBuf>) {
    let release = bridge_staticlib_dir.file_name().is_some_and(|name| name == "release");
    let is_profile_dir = release
        || bridge_staticlib_dir.file_name().is_some_and(|name| name == "debug");
    let target_dir = if is_profile_dir {
        bridge_staticlib_dir.parent().map(Path::to_path_buf)
    } else {
        None
    };
    (release, target_dir)
}

/// Returns whether this test process should trust existing bridge archives without mtime checks.
pub(crate) fn prebuilt_bridge_staticlibs_are_trusted() -> bool {
    std::env::var("ELEPHC_TEST_PREBUILT_BRIDGES").is_ok_and(|value| {
        value == "1" || value.eq_ignore_ascii_case("true")
    })
}

/// Resolves the debug directory containing bridge archives for the current test process.
fn bridge_staticlib_dir() -> std::path::PathBuf {
    let cargo_target_dir = std::env::var_os("CARGO_TARGET_DIR");
    let current_exe = std::env::current_exe().ok();
    bridge_staticlib_dir_for(
        cargo_target_dir.as_deref(),
        current_exe.as_deref(),
        Path::new(env!("CARGO_MANIFEST_DIR")),
        prebuilt_bridge_staticlibs_are_trusted(),
    )
}

/// Selects a bridge archive directory from an explicit target, archive executable, or workspace.
fn bridge_staticlib_dir_for(
    cargo_target_dir: Option<&std::ffi::OsStr>,
    current_exe: Option<&Path>,
    manifest_dir: &Path,
    trust_prebuilt: bool,
) -> std::path::PathBuf {
    if let Some(target_dir) = cargo_target_dir.filter(|dir| !dir.is_empty()) {
        return std::path::PathBuf::from(target_dir).join("debug");
    }

    // Where cargo actually put this test executable is where it puts the bridge archives of
    // the same profile. A target directory chosen through `build.target-dir` or `--target-dir`
    // never reaches the environment, so deriving the directory from the workspace instead left
    // the harness looking at an archive cargo never rebuilt: it then judged the archive stale
    // in every process and spawned `cargo build` each time without converging.
    if let Some(executable_dir) = current_exe.and_then(Path::parent) {
        if executable_dir.ends_with("deps") {
            if let Some(profile_dir) = executable_dir.parent() {
                return profile_dir.to_path_buf();
            }
        } else if trust_prebuilt {
            return executable_dir.to_path_buf();
        }
    }

    manifest_dir.join("target/debug")
}

#[cfg(test)]
mod curl_native_link_order_tests {
    use super::*;
    use elephc::codegen::LinkRequirement;
    use std::path::PathBuf;
    use elephc::link_plan::{LinkItem, LinkOrigin};

    /// Builds the package set `curl_native::CURL_NATIVE_PACKAGES` declares, with synthetic
    /// paths, so this test asserts ORDER without needing the machine to have the packages.
    fn fake_packages() -> Vec<super::super::curl_native::CurlNativePackage> {
        [
            ("curl", vec!["libcurl.a"]),
            ("libssh2", vec!["libssh2.a"]),
            ("openssl", vec!["libssl.a", "libcrypto.a"]),
            ("zlib", vec!["libz.a"]),
            ("nghttp2", vec!["libnghttp2.a"]),
        ]
        .into_iter()
        .map(|(name, archives)| {
            let library_dir = PathBuf::from(format!("/cache/{name}/lib"));
            super::super::curl_native::CurlNativePackage {
                name,
                archives: archives.iter().map(|a| library_dir.join(a)).collect(),
                library_dir,
            }
        })
        .collect()
    }

    /// Returns the archive filenames a plan emits, in plan order.
    fn archive_names(plan: &elephc::link_plan::LinkPlan) -> Vec<String> {
        plan.items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive { path, .. } => {
                    Some(path.file_name()?.to_string_lossy().into_owned())
                }
                _ => None,
            })
            .collect()
    }

    /// THE LINK ORDER GNU `ld` REQUIRES, asserted as a property rather than a literal list:
    /// every archive precedes the archives that satisfy it.
    ///
    /// GNU ld scans archives once, left to right; Apple's ld64 re-scans to a fixed point.
    /// A plan that is merely "complete" therefore links on macOS and can fail on Linux, so
    /// ordering has to be checked here, on a machine that cannot observe the failure.
    #[test]
    fn managed_curl_archives_precede_the_archives_that_satisfy_them() {
        let mut plan = elephc::link_plan::LinkPlan::new();
        push_curl_native_archives(&mut plan, &fake_packages());
        let names = archive_names(&plan);

        let at = |needle: &str| {
            names
                .iter()
                .position(|name| name == needle)
                .unwrap_or_else(|| panic!("{needle} missing from {names:?}"))
        };
        // libssh2.a(comp.o) calls deflateInit_/deflate/deflateEnd, and its crypto backend
        // is our OpenSSL: both must be scanned after it.
        assert!(at("libssh2.a") < at("libz.a"), "{names:?}");
        assert!(at("libssh2.a") < at("libssl.a"), "{names:?}");
        assert!(at("libssh2.a") < at("libcrypto.a"), "{names:?}");
        // libcurl.a references every one of them.
        for dependency in ["libssh2.a", "libssl.a", "libcrypto.a", "libz.a", "libnghttp2.a"] {
            assert!(at("libcurl.a") < at(dependency), "{names:?}");
        }
        assert_eq!(names.len(), 6, "{names:?}");
    }

    /// THE REGRESSION THIS FIXES. A `streams::` fixture calls `fopen($path, …)` with a
    /// non-literal filename, whose requirements include `SystemLibrary("z")`
    /// (`src/builtins/requirements.rs::fopen_requirements`). That `-lz` is planned BEFORE
    /// the managed curl chain, and while the managed packages were emitted as `-l` NAMES
    /// through the plan's shared dedupe set, the earlier `-lz` suppressed the managed zlib
    /// entirely — leaving nothing after `libssh2.a` to resolve `deflateInit_`. GNU ld
    /// failed the link on both Linux targets; ld64 re-scanned and never noticed.
    ///
    /// Managed archives are exact paths now, so they cannot collide with a named library at
    /// all: the early `-lz` still appears, AND `libz.a` still follows `libssh2.a`.
    #[test]
    fn an_earlier_system_zlib_cannot_suppress_the_managed_one() {
        let mut plan = elephc::link_plan::LinkPlan::new();
        // Exactly what the runtime-requirement loop emits first for these fixtures.
        plan.push(LinkItem::NamedLibrary {
            name: "z".to_string(),
            origin: LinkOrigin::Runtime,
        });
        push_curl_native_archives(&mut plan, &fake_packages());

        let names = archive_names(&plan);
        let ssh2 = names.iter().position(|n| n == "libssh2.a").expect("libssh2.a");
        let zlib = names.iter().position(|n| n == "libz.a").expect("libz.a");
        assert!(zlib > ssh2, "managed libz.a must follow libssh2.a: {names:?}");

        // And the fixture's own `-lz` is untouched: this is not a deduplication fix.
        let named: Vec<&str> = plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::NamedLibrary { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(named, vec!["z"]);
    }

    /// The managed chain must never re-enter the plan as `-l` names, whatever else is in
    /// it: a `-lssl` resolved through the search path could bind a SYSTEM OpenSSL into a
    /// fixture whose entire purpose is proving the pinned build linked.
    #[test]
    fn managed_curl_packages_are_never_named_libraries() {
        let requirements = TestLinkRequirements::new(
            vec!["elephc_curl".to_string()],
            vec![
                LinkRequirement::SystemLibrary("z".to_string()),
                LinkRequirement::SystemLibrary("bz2".to_string()),
                LinkRequirement::Bridge("elephc_phar"),
            ],
        );
        let plan = test_link_plan(&requirements, &[], &[]);
        for item in plan.items() {
            if let LinkItem::NamedLibrary { name, .. } = item {
                assert!(
                    !["curl", "ssh2", "ssl", "crypto", "nghttp2"].contains(&name.as_str()),
                    "managed native package leaked in as -l{name}"
                );
            }
        }
    }
}

#[cfg(test)]
mod xml_native_link_order_tests {
    use super::*;
    use elephc::codegen::LinkRequirement;
    use elephc::link_plan::{LinkItem, LinkOrigin};
    use std::path::PathBuf;

    /// A synthetic libxml2 artifact so ORDER is asserted without the machine having it.
    fn fake_package() -> XmlNativePackage {
        let library_dir = PathBuf::from("/cache/libxml2/lib");
        XmlNativePackage {
            archives: XML_NATIVE_ARCHIVES
                .iter()
                .map(|archive| library_dir.join(archive))
                .collect(),
            library_dir,
        }
    }

    /// Returns the archive filenames a plan emits, in plan order.
    fn archive_names(plan: &elephc::link_plan::LinkPlan) -> Vec<String> {
        plan.items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive { path, .. } => {
                    Some(path.file_name()?.to_string_lossy().into_owned())
                }
                _ => None,
            })
            .collect()
    }

    /// The managed archives land AFTER the bridge and keep the catalog's shim-then-library
    /// order, as exact `ManagedNative` items, never `-l` names.
    #[test]
    fn managed_libxml2_follows_the_bridge_shim_first() {
        let mut plan = elephc::link_plan::LinkPlan::new();
        plan.push(LinkItem::NamedLibrary {
            name: "elephc_xml".to_string(),
            origin: LinkOrigin::Bridge {
                name: "elephc_xml".to_string(),
            },
        });
        push_xml_native_archives(&mut plan, &fake_package(), Platform::Linux);

        assert_eq!(
            archive_names(&plan),
            vec!["libelephc_libxml2_shim.a", "libxml2.a"]
        );
        let items = plan.items();
        let bridge = items
            .iter()
            .position(|item| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "elephc_xml"))
            .unwrap();
        let first_archive = items
            .iter()
            .position(|item| matches!(item, LinkItem::StaticArchive { .. }))
            .unwrap();
        assert!(bridge < first_archive, "{items:?}");
        assert!(items.iter().all(|item| !matches!(
            item,
            LinkItem::StaticArchive { origin, .. } if !matches!(origin, LinkOrigin::ManagedNative { package } if package == "libxml2")
        )));
        assert!(items
            .iter()
            .any(|item| matches!(item, LinkItem::SearchPath(path) if path == &PathBuf::from("/cache/libxml2/lib"))));
    }

    /// `-liconv` mirrors the bridge table's `apple_libraries`: on macOS it trails every
    /// archive (so `libxml2.a`'s iconv references resolve under a single scan); on Linux,
    /// where glibc carries iconv and no `libiconv` exists to link, it is never emitted.
    #[test]
    fn apple_iconv_trails_the_archives_on_macos_only() {
        let mut macos = elephc::link_plan::LinkPlan::new();
        push_xml_native_archives(&mut macos, &fake_package(), Platform::MacOS);
        let items = macos.items();
        let iconv = items
            .iter()
            .position(|item| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "iconv"))
            .expect("macOS must name iconv");
        let last_archive = items
            .iter()
            .rposition(|item| matches!(item, LinkItem::StaticArchive { .. }))
            .unwrap();
        assert!(iconv > last_archive, "{items:?}");

        let mut linux = elephc::link_plan::LinkPlan::new();
        push_xml_native_archives(&mut linux, &fake_package(), Platform::Linux);
        assert!(!linux
            .items()
            .iter()
            .any(|item| matches!(item, LinkItem::NamedLibrary { .. })));
    }

    /// Whatever else a fixture links, the managed package never re-enters the plan as a
    /// `-lxml2` name: through the search path that could bind a system libxml2 (which does
    /// not carry the shim) into a fixture whose purpose is proving the pinned build.
    #[test]
    fn managed_libxml2_is_never_a_named_library() {
        let requirements = TestLinkRequirements::new(
            vec!["elephc_xml".to_string()],
            vec![
                LinkRequirement::SystemLibrary("z".to_string()),
                LinkRequirement::Bridge("elephc_phar"),
            ],
        );
        let plan = test_link_plan(&requirements, &[], &[]);
        for item in plan.items() {
            if let LinkItem::NamedLibrary { name, .. } = item {
                assert_ne!(name, "xml2", "managed native package leaked in as -lxml2");
            }
        }
        // With the artifact installed the archives are present, in order, after the bridge —
        // the very paths `xml_native_archives()` reports; without it the plan simply carries
        // no managed item (the fixture would have skipped).
        match xml_native_archives() {
            Some(archives) => {
                assert_eq!(
                    archive_names(&plan),
                    vec!["libelephc_libxml2_shim.a", "libxml2.a"]
                );
                let planned: Vec<&Path> = plan
                    .items()
                    .iter()
                    .filter_map(|item| match item {
                        LinkItem::StaticArchive { path, .. } => Some(path.as_path()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(planned, archives.iter().map(PathBuf::as_path).collect::<Vec<_>>());
            }
            None => assert!(archive_names(&plan).is_empty(), "{:?}", plan.items()),
        }
    }
}

#[cfg(test)]
mod bridge_staticlib_dir_tests {
    use super::*;

    /// Verifies archived tests resolve bridge libraries beside the extracted test binary.
    #[test]
    fn archived_tests_use_extracted_target_debug_directory() {
        let resolved = bridge_staticlib_dir_for(
            None,
            Some(Path::new(
                "/tmp/nextest-archive/target/debug/deps/codegen_tests_core-hash",
            )),
            Path::new("/workspace/elephc"),
            true,
        );

        assert_eq!(resolved, Path::new("/tmp/nextest-archive/target/debug"));
    }

    /// Verifies an explicit Cargo target directory remains authoritative in Docker runs.
    #[test]
    fn cargo_target_dir_overrides_archived_executable_directory() {
        let resolved = bridge_staticlib_dir_for(
            Some(std::ffi::OsStr::new("/shared/target")),
            Some(Path::new(
                "/tmp/nextest-archive/target/debug/deps/codegen_tests_core-hash",
            )),
            Path::new("/workspace/elephc"),
            true,
        );

        assert_eq!(resolved, Path::new("/shared/target/debug"));
    }

    /// Verifies a test executable outside any cargo `deps` directory falls back to the workspace
    /// debug directory.
    #[test]
    fn executables_outside_a_deps_directory_use_workspace_target_debug_directory() {
        let resolved = bridge_staticlib_dir_for(
            None,
            Some(Path::new("/somewhere/else/codegen_tests_core-hash")),
            Path::new("/workspace/elephc"),
            false,
        );

        assert_eq!(resolved, Path::new("/workspace/elephc/target/debug"));
    }

    /// Verifies a target directory chosen outside the environment (`build.target-dir`,
    /// `--target-dir`) is read from where cargo put the executable, which is also where it
    /// rebuilds the archives.
    #[test]
    fn local_tests_follow_the_executables_profile_directory() {
        let resolved = bridge_staticlib_dir_for(
            None,
            Some(Path::new("/cache/targets/elephc/debug/deps/codegen_tests_core-hash")),
            Path::new("/workspace/elephc"),
            false,
        );

        assert_eq!(resolved, Path::new("/cache/targets/elephc/debug"));
        assert_eq!(
            bridge_build_target(&resolved),
            (false, Some(std::path::PathBuf::from("/cache/targets/elephc")))
        );
        assert_eq!(
            bridge_build_target(Path::new("/t/release")),
            (true, Some(std::path::PathBuf::from("/t")))
        );
        assert_eq!(bridge_build_target(Path::new("/odd/layout")), (false, None));
    }

    /// Verifies a confirming build is remembered next to the archive and per process, so inputs
    /// cargo does not track cannot make every later check look stale.
    #[test]
    fn bridge_confirmation_is_recorded_on_disk_and_in_process() {
        let dir = std::env::temp_dir().join(format!(
            "elephc_bridge_marker_{}_{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        let archive = dir.join("libelephc_marker_probe.a");
        fs::write(&archive, b"archive").unwrap();
        assert!(!bridge_freshness_marker(&archive).exists());
        assert!(!bridge_confirmed_in_process(&archive));
        mark_bridge_confirmed(&archive);
        confirm_bridge_in_process(&archive);
        assert!(bridge_freshness_marker(&archive).is_file());
        assert!(bridge_confirmed_in_process(&archive));
        let _ = fs::remove_dir_all(&dir);
    }
}

/// Links a user object file and a runtime object into a final native binary.
/// On macOS uses `ld` with SDK/platform_version flags; on Linux uses `gcc` with
/// static linking when no extra libs are needed. Linux links each selected PDO
/// system client after the bridge archive, followed by the common runtime libs.
///
/// `-dead_strip` ON macOS MATCHES `src/linker/command.rs`'s production `render_macos_command`
/// (which has carried it unconditionally for every `Emit::Executable` link), and this
/// harness previously omitted it — invisible until a fixture links two bridges that embed
/// the SAME upstream symbols (e.g. `elephc_crypto`'s hash/cipher entry points, embedded
/// both standalone and inside the curl-aware `elephc_magician` archive): production's
/// `-dead_strip` link resolves the duplicates as non-fatal `ld: warning: duplicate symbol`
/// and keeps one definition; without it, this harness's `ld` invocation turned the SAME
/// duplicates into a hard `ld: N duplicate symbols` link failure — first surfaced by the
/// eval+curl fixtures in `tests/codegen/curl/eval.rs`, which are also what confirmed this
/// one-flag difference (not `archive_dedup.rs`-style whole-archive deduplication, which
/// only `elephc_curl`'s `whole_archive: true` entry among the three involved bridges
/// participates in) is the actual, sufficient fix.
pub(crate) fn link_binary(
    obj_path: &Path,
    runtime_obj: &Path,
    bin_path: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) {
    let _phase = fixture_phase_timing("link");
    let _cpu_token = super::machine_slots::acquire();
    let plan = test_link_plan(requirements, extra_link_paths, extra_frameworks);
    let actual_link_libs = named_libraries(&plan);

    // Bridge staticlibs live in `<target>/debug` alongside the test binaries;
    // surface that directory automatically whenever a compiled program links a
    // known bridge, so tests get robust absolute `-L` paths instead of depending
    // on cwd-relative lookup. Docker scripts override CARGO_TARGET_DIR, archived
    // shards derive it from their extracted executable, and local tests fall
    // back to the workspace target directory.
    let needs_bridge_staticlib = !requested_bridge_staticlibs(&actual_link_libs).is_empty();
    let bridge_staticlib_dir = bridge_staticlib_dir();
    if needs_bridge_staticlib {
        ensure_bridge_staticlibs(&actual_link_libs, &bridge_staticlib_dir);
    }
    // A fixture that links BOTH `elephc_magician` (it calls `eval()`) and `elephc_curl`
    // needs a curl-aware magician archive — the plain one `ensure_bridge_staticlibs` just
    // built above never compiles curl's eval homes in at all. See
    // `ensure_magician_curl_staticlib`'s own doc for the full argument and why this is a
    // SEPARATE archive/build, not a rebuild-in-place of the plain one.
    let needs_magician_curl = actual_link_libs.contains(&"elephc_magician")
        && actual_link_libs.contains(&"elephc_curl");
    if needs_magician_curl {
        ensure_magician_curl_staticlib(&bridge_staticlib_dir);
    }
    let final_plan = magician_curl_aware_plan(&plan, needs_magician_curl);
    let needs_libpq = actual_link_libs.iter().any(|lib| *lib == "elephc_pdo")
        && std::env::var_os("ELEPHC_PDO_LIBPQ").is_some();
    let needs_dblib = actual_link_libs.iter().any(|lib| *lib == "elephc_pdo")
        && pdo_dblib_enabled();
    let needs_odbc = actual_link_libs.iter().any(|lib| *lib == "elephc_pdo")
        && (pdo_odbc_enabled() || pdo_informix_enabled() || pdo_ibm_enabled() || pdo_sqlsrv_enabled());

    match target().platform {
        Platform::MacOS => {
            // One link attempt with a given SDK root and output; the flat libSystem stub (shared
            // with the CLI through `elephc::libsystem`) is tried first where the plan allows it.
            let build = |sdk_root: &std::ffi::OsStr, out_path: &Path| {
            let mut ld_cmd = Command::new(macos_linker());
            ld_cmd.args(["-arch", target().darwin_arch_name(), "-e", "_main", "-dead_strip", "-o"]);
            ld_cmd.arg(out_path);
            ld_cmd.arg(obj_path);
            ld_cmd.arg(runtime_obj);
            // Link FreeTDS with the other native dependencies before libSystem.
            if needs_dblib {
                for path in ["/opt/homebrew/opt/freetds/lib", "/usr/local/opt/freetds/lib"] {
                    if Path::new(path).exists() {
                        ld_cmd.arg(format!("-L{path}"));
                    }
                }
                ld_cmd.arg("-lsybdb");
            }
            if needs_odbc {
                for path in ["/opt/homebrew/opt/unixodbc/lib", "/usr/local/opt/unixodbc/lib"] {
                    if Path::new(path).exists() {
                        ld_cmd.arg(format!("-L{path}"));
                    }
                }
                ld_cmd.arg("-lodbc");
            }
            ld_cmd.args(["-lSystem", "-syslibroot"]);
            ld_cmd.arg(sdk_root);
            ld_cmd.args([
                "-platform_version",
                "macos",
                get_sdk_version(),
                get_sdk_version(),
            ]);
            if needs_bridge_staticlib {
                ld_cmd.arg(format!("-L{}", bridge_staticlib_dir.display()));
            }
            append_test_search_paths(&mut ld_cmd, &final_plan);
            append_test_link_inputs(&mut ld_cmd, &final_plan, Platform::MacOS);
            if needs_libpq {
                ld_cmd.arg("-lpq");
            }
            append_test_frameworks(&mut ld_cmd, &final_plan);
            // The PostgreSQL driver in the PDO bridge pulls in `whoami`, which
            // references CoreFoundation / SystemConfiguration on macOS.
            if actual_link_libs.iter().any(|lib| *lib == "elephc_pdo") {
                ld_cmd.args(["-framework", "CoreFoundation"]);
                ld_cmd.args(["-framework", "SystemConfiguration"]);
            }
            ld_cmd.output()
            };
            let eligible = elephc::libsystem::plan_allows_stub(&final_plan)
                && !needs_libpq
                && !needs_dblib
                && !needs_odbc
                && !actual_link_libs.iter().any(|lib| *lib == "elephc_pdo")
                && target().apple_variant == elephc::codegen::platform::AppleVariant::MacOS
                && target().arch == elephc::codegen::platform::Arch::AArch64;
            let ld_out = elephc::libsystem::link_with_stub(
                elephc::libsystem::StubMode::from_env(),
                eligible,
                get_sdk_path(),
                get_sdk_version(),
                bin_path,
                &build,
            )
            .unwrap_or_else(|message| panic!("{message}"));
            assert!(
                ld_out.status.success(),
                "linker failed:\n{}",
                String::from_utf8_lossy(&ld_out.stderr)
            );
        }
        Platform::Linux => {
            let mut ld_cmd = Command::new(gcc_cmd());
            ld_cmd.arg("-o").arg(bin_path);
            ld_cmd.arg(obj_path);
            ld_cmd.arg(runtime_obj);
            if matches!(final_plan.linux_mode(), elephc::link_plan::LinuxLinkMode::Static) {
                ld_cmd.arg("-static");
            }
            if !actual_link_libs.is_empty() {
                ld_cmd.arg("-Wl,--no-as-needed");
            }
            if needs_bridge_staticlib {
                ld_cmd.arg(format!("-L{}", bridge_staticlib_dir.display()));
            }
            append_test_search_paths(&mut ld_cmd, &final_plan);
            append_test_link_inputs(&mut ld_cmd, &final_plan, Platform::Linux);
            if needs_libpq {
                ld_cmd.arg("-lpq");
            }
            if needs_dblib {
                ld_cmd.arg("-lsybdb");
            }
            if needs_odbc {
                ld_cmd.arg("-lodbc");
            }
            if !actual_link_libs.is_empty() {
                ld_cmd.arg("-Wl,--as-needed");
            }
            // Math and POSIX regex libraries needed on Linux
            ld_cmd.args(["-lm", "-lpthread"]);
            // Rust bridge staticlibs pull in the dynamic loader for the libc
            // unwinder on Linux.
            if needs_bridge_staticlib {
                ld_cmd.arg("-ldl");
            }
            let ld_out = ld_cmd.output().expect("failed to run linker");
            assert!(
                ld_out.status.success(),
                "linker failed:\n{}",
                String::from_utf8_lossy(&ld_out.stderr)
            );
        }
        Platform::Windows => {
            panic!("Windows target is not yet supported (see issue #379)");
        }
    }
}

/// Translates compiler requirements through the production `LinkPlan` types.
fn test_link_plan(
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) -> elephc::link_plan::LinkPlan {
    use elephc::link_plan::{LinkItem, LinkOrigin, LinkPlan};

    let mut plan = LinkPlan::new();
    let mut named = std::collections::HashSet::new();
    let mut xml_pushed = false;
    for library in &requirements.checker_libraries {
        if library == "System" || !named.insert(library.clone()) {
            continue;
        }
        let origin = if TEST_BRIDGE_STATICLIBS
            .iter()
            .any(|bridge| bridge.lib_name == library)
        {
            LinkOrigin::Bridge {
                name: library.clone(),
            }
        } else {
            LinkOrigin::Extern
        };
        plan.push(LinkItem::NamedLibrary {
            name: library.clone(),
            origin,
        });
    }
    for requirement in &requirements.runtime_requirements {
        match requirement {
            elephc::codegen::LinkRequirement::NativePackage("pcre2") => {
                plan.push(LinkItem::SearchPath(test_pcre2_library_dir()));
                plan.push(LinkItem::managed_archive(
                    test_pcre2_shim_archive(),
                    "pcre2-test-provider",
                ));
                for library in ["pcre2-posix", "pcre2-8"] {
                    if named.insert(library.to_string()) {
                        plan.push(LinkItem::named_runtime(library));
                    }
                }
            }
            elephc::codegen::LinkRequirement::NativePackage("oniguruma") => {
                for archive in test_oniguruma_archives() {
                    plan.push(LinkItem::managed_archive(archive, "oniguruma"));
                }
            }
            elephc::codegen::LinkRequirement::NativePackage("libxml2") => {
                // Reached only if a future runtime requirement names the package
                // directly; today `elephc_xml` arrives as a checker library (the
                // prelude's extern block) and the block after this loop provides it.
                // Providing it here too keeps the "unknown package" panic below honest
                // without linking the archives twice.
                if !xml_pushed {
                    xml_pushed = push_xml_native_if_available(&mut plan);
                }
            }
            elephc::codegen::LinkRequirement::NativePackage(package) => {
                panic!("no codegen test provider for managed native package {package}")
            }
            elephc::codegen::LinkRequirement::Bridge(bridge) => {
                if named.insert((*bridge).to_string()) {
                    plan.push(LinkItem::NamedLibrary {
                        name: (*bridge).to_string(),
                        origin: LinkOrigin::Bridge {
                            name: (*bridge).to_string(),
                        },
                    });
                }
            }
            elephc::codegen::LinkRequirement::SystemLibrary(library) => {
                if named.insert(library.clone()) {
                    plan.push(LinkItem::named_runtime(library));
                }
            }
        }
    }
    // The `elephc_curl` bridge declares libcurl's symbols without linking them (its
    // staticlib never invokes a linker), so a fixture that pulls the bridge in must also
    // supply the managed native archives the production path resolves through
    // `native_deps` + `pipeline::backend`. The harness has no project manifest to resolve
    // against, so it reads the same durable cache structurally — see
    // `super::curl_native`. A fixture whose packages are missing skips before it ever
    // reaches this point.
    if named.contains("elephc_curl") {
        if let Some(packages) = curl_native_packages() {
            push_curl_native_archives(&mut plan, packages);
            if target().platform == Platform::MacOS {
                for framework in CURL_APPLE_FRAMEWORKS {
                    plan.push(LinkItem::Framework((*framework).to_string()));
                }
            }
        }
    }
    // Same shape for the xml bridge: `elephc_xml`'s parser is libxml2, reached through
    // the Elephc-owned shim the managed `libxml2` package archives beside `libxml2.a`.
    // The production path splices that package in from `pipeline::backend`; the harness
    // reads the same durable cache structurally (see `super::xml_native`). A fixture
    // whose artifact is missing skips (or, under `ELEPHC_TEST_REQUIRE_XML_NATIVE`,
    // panics) before it ever reaches this point.
    if named.contains("elephc_fileinfo") {
        if let Some(archives) = super::fileinfo_native::archives() {
            for archive in archives { plan.push(LinkItem::managed_archive(archive, "libmagic")); }
        }
    }
    // Intl is the same shape: the Rust bridge reaches ICU through the managed shim and the
    // three ICU static archives, then the target C++ runtime. The harness reads the durable
    // cache structurally because it has no project manifest to resolve against.
    if named.contains("elephc_intl") {
        if let Some(archives) = super::intl_native::archives() {
            for archive in archives { plan.push(LinkItem::managed_archive(archive, "icu")); }
            for library in super::intl_native::system_libraries() {
                plan.push(LinkItem::NamedLibrary {
                    name: (*library).to_string(),
                    origin: elephc::link_plan::LinkOrigin::Runtime,
                });
            }
        }
    }
    if named.contains("elephc_xml") && !xml_pushed {
        push_xml_native_if_available(&mut plan);
    }
    // The cipher bridge declares libcrypto's provider/EVP symbols without linking
    // them. The production path resolves `openssl-crypto` (and its `zlib`
    // dependency) through `pipeline::backend`; the harness reads the same durable
    // cache structurally. A fixture whose artifacts are missing skips before this.
    if named.contains("elephc_openssl") {
        if let Some(packages) = openssl_native_packages() {
            for package in packages {
                plan.push(LinkItem::SearchPath(package.library_dir.clone()));
            }
            for package in packages {
                for archive in &package.archives {
                    plan.push(LinkItem::managed_archive(archive.clone(), package.name));
                }
            }
        }
    }
    // The tidy bridge declares libtidy's symbols without linking them; the managed
    // `libtidy` package supplies the single archive at final link time.
    if named.contains("elephc_tidy") {
        if let Some(archives) = super::tidy_native::tidy_native_archives() {
            for archive in archives {
                plan.push(LinkItem::managed_archive(archive, "libtidy"));
            }
        }
    }
    // Same shape for the zip bridge: `elephc_zip` is a thin FFI layer over the managed
    // `libzip` package and its bzip2/LZMA/zlib/OpenSSL chain. A fixture whose chain is
    // missing skips (or, under `ELEPHC_TEST_REQUIRE_ZIP_NATIVE`, panics) before it reaches
    // this point.
    if named.contains("elephc_zip") {
        if let Some(packages) = zip_native_packages() {
            push_zip_native_archives(&mut plan, packages);
        }
    }
    // The gmp bridge declares libgmp's `__gmpz_*` symbols without linking them; the
    // managed `gmp` package supplies the single `libgmp.a` archive at final link time.
    // The harness reads the same durable cache structurally (see `super::gmp_native`).
    if named.contains("elephc_gmp") {
        if let Some(package) = gmp_native_package() {
            push_gmp_native_archives(&mut plan, package);
        }
    }
    // The sodium bridge declares libsodium's `crypto_*`/`sodium_*` symbols without
    // linking them; the managed `libsodium` package supplies `libsodium.a` at final link.
    if named.contains("elephc_sodium") {
        if let Some(package) = sodium_native_package() {
            push_sodium_native_archives(&mut plan, package);
        }
    }
    for path in extra_link_paths {
        plan.push(LinkItem::SearchPath(path.as_str().into()));
    }
    for framework in extra_frameworks {
        plan.push(LinkItem::Framework(framework.clone()));
    }
    super::magician_link::with_apple_libraries(plan, target().platform)
        .without_redundant_embedded_bridges()
}

/// Appends the managed native curl chain as EXACT ARCHIVES, in catalog dependency order.
///
/// THE ORDER IS THE CONTRACT, AND SO IS THE ABSENCE OF DEDUPING. GNU `ld` scans archives
/// once, left to right, resolving only what is undefined at that moment; Apple's `ld64`
/// re-scans until it reaches a fixed point. So a plan that links fine on macOS can fail on
/// Linux purely on ordering — which is exactly what happened to the `streams::` fixtures:
/// each one calls `fopen($path, …)` with a non-literal filename, whose requirements include
/// `SystemLibrary("z")` (`src/builtins/requirements.rs::fopen_requirements`). That `-lz`
/// landed in the plan BEFORE this block, the shared `named` set then suppressed the managed
/// zlib as a duplicate, and nothing after `libssh2.a` could satisfy the `deflateInit_` /
/// `deflate` / `deflateEnd` that `libssh2.a(comp.o)` needs for SSH channel compression.
/// GNU ld reported them undefined; ld64 never noticed.
///
/// Pushing exact archive paths — the same `LinkItem::managed_archive` the production
/// planner uses (`src/link_planning.rs`) — removes this whole class rather than reordering
/// around it: managed archives never enter the `named` dedupe set, so no unrelated
/// requirement can suppress or reorder them, and every one of them is emitted in the order
/// `curl_native::CURL_NATIVE_PACKAGES` declares.
fn push_curl_native_archives(
    plan: &mut elephc::link_plan::LinkPlan,
    packages: &[super::curl_native::CurlNativePackage],
) {
    use elephc::link_plan::LinkItem;

    for package in packages {
        plan.push(LinkItem::SearchPath(package.library_dir.clone()));
    }
    for package in packages {
        for archive in &package.archives {
            plan.push(LinkItem::managed_archive(archive, package.name));
        }
    }
}

/// Appends the managed libzip chain as EXACT ARCHIVES, in catalog dependency order.
///
/// The order is the static link order: `libzip.a` references bzip2, LZMA, zlib and libcrypto;
/// `libssl.a` references libcrypto. No deduping against the `named` set, for the reason
/// `push_curl_native_archives` documents: a `-l` name can be suppressed or mis-resolved,
/// while an absolute archive path can neither.
fn push_zip_native_archives(
    plan: &mut elephc::link_plan::LinkPlan,
    packages: &[ZipNativePackage],
) {
    use elephc::link_plan::LinkItem;

    for package in packages {
        plan.push(LinkItem::SearchPath(package.library_dir.clone()));
    }
    for package in packages {
        for archive in &package.archives {
            plan.push(LinkItem::managed_archive(archive, package.name));
        }
    }
}

/// Appends the managed native libxml2 artifact for the harness target when it is
/// installed, returning whether anything was pushed.
fn push_xml_native_if_available(plan: &mut elephc::link_plan::LinkPlan) -> bool {
    match xml_native_package() {
        Some(package) => {
            push_xml_native_archives(plan, package, target().platform);
            true
        }
        None => false,
    }
}

/// Appends the managed native libgmp artifact as an exact archive path.
fn push_gmp_native_archives(
    plan: &mut elephc::link_plan::LinkPlan,
    package: &GmpNativePackage,
) {
    use elephc::link_plan::LinkItem;
    plan.push(LinkItem::SearchPath(package.library_dir.clone()));
    for archive in &package.archives {
        plan.push(LinkItem::managed_archive(archive, GMP_NATIVE_PACKAGE));
    }
}

/// Appends the managed native libsodium artifact as an exact archive path.
fn push_sodium_native_archives(
    plan: &mut elephc::link_plan::LinkPlan,
    package: &SodiumNativePackage,
) {
    use elephc::link_plan::LinkItem;
    plan.push(LinkItem::SearchPath(package.library_dir.clone()));
    for archive in &package.archives {
        plan.push(LinkItem::managed_archive(archive, SODIUM_NATIVE_PACKAGE));
    }
}

/// Appends the managed native libxml2 artifact as EXACT ARCHIVES — the Elephc-owned shim
/// first, `libxml2.a` second — after everything already in `plan`, plus the Apple-only
/// `-liconv` that mirrors the bridge's `apple_libraries` in `src/linker/bridges.rs`.
///
/// Exact paths rather than `-l` names, and no deduping against the `named` set, for the
/// reason `push_curl_native_archives` documents at length: a `-l` name competes with every
/// other named library in the plan (and could bind a system libxml2, which does not even
/// carry the shim), while an absolute path can neither be suppressed nor mis-resolved.
///
/// The order is the contract. GNU ld scans each archive once, left to right, resolving
/// only what is undefined at that moment: `libelephc_xml.a` (already in the plan as the
/// bridge) references the shim's `elephc_libxml2_v1_*` entry points, the shim references
/// `xml*` symbols, and `libxml2.a` references `iconv_open`/`iconv`/`iconv_close` — which
/// glibc satisfies from libc, and which Apple's SDK satisfies only from the separate
/// `libiconv.tbd` named here AFTER the archives. Apple's ld64 would accept any order; the
/// Linux CI shards would not.
fn push_xml_native_archives(
    plan: &mut elephc::link_plan::LinkPlan,
    package: &XmlNativePackage,
    platform: Platform,
) {
    use elephc::link_plan::LinkItem;

    plan.push(LinkItem::SearchPath(package.library_dir.clone()));
    for archive in &package.archives {
        plan.push(LinkItem::managed_archive(archive, XML_NATIVE_PACKAGE));
    }
    if platform == Platform::MacOS {
        for library in XML_APPLE_LIBRARIES {
            plan.push(LinkItem::named_runtime(*library));
        }
    }
}

/// Appends every typed search path before archive and named-library inputs.
fn append_test_search_paths(command: &mut Command, plan: &elephc::link_plan::LinkPlan) {
    for item in plan.items() {
        if let elephc::link_plan::LinkItem::SearchPath(path) = item {
            command.arg(format!("-L{}", path.display()));
        }
    }
}

/// Returns named-library inputs from a typed test plan in semantic order.
fn named_libraries(plan: &elephc::link_plan::LinkPlan) -> Vec<&str> {
    plan.items()
        .iter()
        .filter_map(|item| match item {
            elephc::link_plan::LinkItem::NamedLibrary { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

/// Appends exact archives and named libraries in plan order to a test linker command.
fn append_test_link_inputs(
    command: &mut Command,
    plan: &elephc::link_plan::LinkPlan,
    platform: Platform,
) {
    use elephc::link_plan::LinkItem;

    for item in plan.items() {
        match item {
            LinkItem::StaticArchive {
                path,
                whole_archive,
                ..
            } => match (platform, *whole_archive) {
                (Platform::MacOS, true) => {
                    command.arg("-force_load").arg(path);
                }
                (Platform::Linux, true) => {
                    command.arg("-Wl,--whole-archive").arg(path).arg("-Wl,--no-whole-archive");
                }
                (_, false) => {
                    command.arg(path);
                }
                (Platform::Windows, _) => {
                    panic!("Windows target is not yet supported (see issue #379)")
                }
            },
            LinkItem::NamedLibrary { name, .. } => {
                command.arg(format!("-l{name}"));
            }
            LinkItem::UndefinedSymbol { name, .. } => {
                command.arg("-u").arg(if platform == Platform::MacOS {
                    format!("_{name}")
                } else {
                    name.clone()
                });
            }
            LinkItem::SearchPath(_) | LinkItem::Framework(_) => {}
        }
    }
}

/// Appends macOS frameworks from a typed plan after all archive/library inputs.
fn append_test_frameworks(command: &mut Command, plan: &elephc::link_plan::LinkPlan) {
    for item in plan.items() {
        if let elephc::link_plan::LinkItem::Framework(framework) = item {
            command.args(["-framework", framework]);
        }
    }
}

/// Runs a compiled binary directly, using qemu on Linux x86_64 to emulate ARM64.
/// On other platform/arch combinations, execs the binary natively.
/// Used for post-link execution of already-assembled test binaries.
pub(crate) fn run_binary(bin_path: &Path, dir: &Path) -> Output {
    run_binary_with_env(bin_path, dir, &[])
}

/// Runs a compiled binary with stderr redirected onto stdout, preserving write order.
///
/// Used only by PHPT fixtures, whose expected output is PHP's single displayed stream.
pub(crate) fn run_binary_merged(bin_path: &Path, dir: &Path) -> Output {
    let mut cmd = if target().platform == Platform::Linux
        && target().arch == Arch::AArch64
        && cfg!(target_arch = "x86_64")
    {
        let mut command = Command::new("/bin/sh");
        let mut script = String::from("exec qemu-aarch64-static");
        if let Some(sysroot) = qemu_sysroot() {
            script.push_str(&format!(" -L {}", sysroot));
        }
        script.push_str(" \"$0\" \"$@\" 2>&1");
        command.arg("-c").arg(script).arg(bin_path);
        command
    } else {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg("exec \"$0\" \"$@\" 2>&1").arg(bin_path);
        command
    };
    cmd.current_dir(dir);
    run_command_with_timeout(cmd)
}

/// Runs a compiled binary with isolated environment overrides, using qemu for
/// cross-architecture Linux AArch64 fixtures when required.
pub(crate) fn run_binary_with_env(
    bin_path: &Path,
    dir: &Path,
    env: &[(&str, &std::ffi::OsStr)],
) -> Output {
    run_binary_with_env_and_args(bin_path, dir, env, &[])
}

/// Runs a compiled binary with extra command-line arguments after the program name, so the
/// program starts with `$argc == 1 + args.len()`.
pub(crate) fn run_binary_with_args(bin_path: &Path, dir: &Path, args: &[&str]) -> Output {
    run_binary_with_env_and_args(bin_path, dir, &[], args)
}

/// Runs a compiled binary with environment overrides and extra command-line arguments, using
/// qemu for cross-architecture Linux AArch64 fixtures when required.
fn run_binary_with_env_and_args(
    bin_path: &Path,
    dir: &Path,
    env: &[(&str, &std::ffi::OsStr)],
    args: &[&str],
) -> Output {
    let _phase = fixture_phase_timing("run");
    let mut output = if target().platform == Platform::Linux
        && target().arch == Arch::AArch64
        && cfg!(target_arch = "x86_64")
    {
        let mut cmd = Command::new("qemu-aarch64-static");
        if let Some(sysroot) = qemu_sysroot() {
            cmd.args(["-L", sysroot]);
        }
        cmd.arg(bin_path).args(args).current_dir(dir).envs(env.iter().copied());
        run_command_with_timeout(cmd)
    } else {
        let mut cmd = Command::new(bin_path);
        cmd.args(args).current_dir(dir).envs(env.iter().copied());
        run_command_with_timeout(cmd)
    };
    append_macos_signal_diagnostics(&mut output, bin_path, dir, env, args);
    #[cfg(target_os = "linux")]
    append_linux_property_signal_diagnostics(&mut output, bin_path, dir, env, args);
    output
}

/// Replays focused property and Fiber bridge regressions after a native Linux signal.
#[cfg(target_os = "linux")]
fn append_linux_property_signal_diagnostics(
    output: &mut Output,
    bin_path: &Path,
    dir: &Path,
    env: &[(&str, &std::ffi::OsStr)],
    args: &[&str],
) {
    use std::os::unix::process::ExitStatusExt as _;

    if target().platform != Platform::Linux || target().arch != Arch::X86_64
        || output.status.signal().is_none()
        || !std::thread::current().name().is_some_and(|name|
            name.contains("test_shared_property_read_owners_bundle")
            || name.contains("test_eval_callable_argument_owners_retire_abandoned_bridge_frames_bundle")
            || name.contains("test_eval_callable_argument_owner_fiber_cycle_is_collected"))
    { return; }
    let available = std::env::var_os("PATH").is_some_and(|paths|
        std::env::split_paths(&paths).any(|path| path.join("gdb").is_file()));
    if !available {
        output.stderr.extend_from_slice(b"\nGDB replay unavailable: gdb is not installed.\n");
        return;
    }
    let mut command = Command::new("gdb");
    command.current_dir(dir).envs(env.iter().copied()).args([
        "--batch", "-ex", "set pagination off", "-ex", "run", "-ex", "bt",
        "-ex", "info registers", "-ex", "x/32gx $rsp", "-ex", "x/16i $pc",
        "-ex", "disassemble __rt_throw_current", "--args",
    ]).arg(bin_path).args(args);
    let diagnostic = run_command_with_timeout(command);
    output.stderr.extend_from_slice(b"\nGDB replay after signal:\n");
    output.stderr.extend_from_slice(&diagnostic.stdout);
    output.stderr.extend_from_slice(&diagnostic.stderr);
}

/// Replays a signalled native macOS fixture under LLDB and appends its crash context.
#[cfg(target_os = "macos")]
fn append_macos_signal_diagnostics(
    output: &mut Output,
    bin_path: &Path,
    dir: &Path,
    env: &[(&str, &std::ffi::OsStr)],
    args: &[&str],
) {
    use std::os::unix::process::ExitStatusExt as _;

    if target().platform != Platform::MacOS || output.status.signal().is_none() {
        return;
    }

    // A damaged frame pointer can hide the native caller from LLDB's ordinary unwinder.
    // Resolve at most 32 executable addresses from a bounded stack snapshot in that case.
    let stack_symbols = concat!(
        "script t = lldb.debugger.GetSelectedTarget(); p = t.GetProcess(); ",
        "f = p.GetSelectedThread().GetFrameAtIndex(0); ",
        "s = f.FindRegister('sp').GetValueAsUnsigned(); e = lldb.SBError(); ",
        "b = p.ReadMemory(s, 16384, e) or b''; ",
        "a = [(i, int.from_bytes(b[i:i+8], 'little')) for i in range(0, len(b)-7, 8)]; ",
        "v = [(i, w, t.ResolveLoadAddress(w)) for i, w in a]; ",
        "v = [(i, w, x.GetSymbol().GetName() or x.GetFunction().GetName() or '?') ",
        "for i, w, x in v if x.GetModule().IsValid() ",
        "and x.GetModule().GetFileSpec().GetFilename() == t.GetExecutable().GetFilename()]; ",
        "print('Bounded executable stack candidates (may include stale values):'); ",
        "[print('sp+%04x 0x%x %s' % (i, w, n[:240])) for i, w, n in v[:32]]"
    );
    let mut cmd = Command::new("lldb");
    let trace_spl_boundary = std::thread::current().name().is_some_and(|name|
        name.ends_with("test_opaque_eval_spl_nested_write_keeps_attached_storage_through_reentry")
            || name.ends_with("test_simplexml_eval_indirect_dimension_copies_bundle"));
    if trace_spl_boundary {
        // Inspect the linked runtime, since the user assembly artifact omits cached helpers.
        // Bound each disassembly and the raw stack dump even when the frame chain is damaged.
        cmd.args([
            "-o", "breakpoint set --skip-prologue false --name __elephc_eval_spl_storage_write_v1",
            "-k", "thread backtrace all",
            "-k", "register read",
            "-k", stack_symbols,
            "-k", "memory read --format x --size 8 --count 64 $sp",
            "-k", "disassemble --name __elephc_eval_spl_storage_write_v1 --count 128",
            "-k", "disassemble --name _rt_mixed_array_get_for_write --count 64",
            "-k", "disassemble --name _rt_mixed_array_get --count 32",
            "-k", "disassemble --name _rt_mixed_array_get_php_offset_get --count 80",
            "-k", "disassemble --name _rt_array_get_mixed_key --count 48",
            "-k", "disassemble --name _rt_array_get_mixed_key_detach_indexed --count 48",
            "-k", "disassemble --name _rt_array_ensure_unique --count 32",
            "-k", "disassemble --name _rt_mixed_clone --count 16",
        ]);
    }
    cmd.args([
        "--batch",
        "-o",
        "run",
        "-k",
        "thread backtrace all",
        "-k",
        "register read",
        "-k",
        stack_symbols,
        "-k",
        "disassemble --frame",
        "-k",
        "image lookup -n gc_application_started",
        "-k",
        "image lookup -n gc_collector_started",
        "-k",
        "image lookup -n gc_free_started",
        "-k",
        "image lookup -n gc_collector_time",
        "-k",
        "image lookup -n heap_buf",
        "-k",
        "image lookup -n heap_off",
        "-k",
        "memory read --format x --size 8 --count 16 '&gc_application_started'",
        "-k",
        "disassemble --name _rt_gc_request_start",
        "-k",
        "disassemble --name _rt_gc_collector_begin",
    ]);
    if trace_spl_boundary {
        // Stop at the exact return PC rather than trusting an already damaged frame chain.
        cmd.args([
            "-o", concat!(
                "script spl_frame = lldb.debugger.GetSelectedTarget().GetProcess().GetSelectedThread().GetFrameAtIndex(0); ",
                "spl_names = ['sp'] + ['x%d' % i for i in range(19, 30)]; ",
                "spl_before = {n: spl_frame.FindRegister(n).GetValueAsUnsigned() for n in spl_names}; ",
                "print('SPL C ABI entry:', spl_before); ",
                "spl_return = spl_frame.FindRegister('lr').GetValueAsUnsigned(); ",
                "lldb.debugger.HandleCommand('breakpoint disable'); ",
                "lldb.debugger.HandleCommand('breakpoint set --one-shot true --address 0x%x' % spl_return)",
            ),
            "-o", "continue",
            "-o", concat!(
                "script spl_frame = lldb.debugger.GetSelectedTarget().GetProcess().GetSelectedThread().GetFrameAtIndex(0); ",
                "spl_after = {n: spl_frame.FindRegister(n).GetValueAsUnsigned() for n in spl_names}; ",
                "print('SPL C ABI return mismatches:', [(n, hex(spl_before[n]), hex(spl_after[n])) ",
                "for n in spl_names if spl_before[n] != spl_after[n]])",
            ),
            "-o", "continue",
        ]);
    }
    cmd.arg("--").arg(bin_path)
    .args(args)
    .current_dir(dir)
    .envs(env.iter().copied());
    let diagnostic = run_command_with_timeout(cmd);

    output
        .stderr
        .extend_from_slice(b"\nLLDB replay after signal:\n");
    output.stderr.extend_from_slice(&diagnostic.stdout);
    output.stderr.extend_from_slice(&diagnostic.stderr);
}

/// Leaves non-macOS fixture output unchanged because LLDB replay is unavailable.
#[cfg(not(target_os = "macos"))]
fn append_macos_signal_diagnostics(
    _output: &mut Output,
    _bin_path: &Path,
    _dir: &Path,
    _env: &[(&str, &std::ffi::OsStr)],
    _args: &[&str],
) {
}

/// Runs a child command with a timeout and captures stdout/stderr separately.
fn run_command_with_timeout(cmd: Command) -> Output {
    run_command_with_capture(cmd, None)
}

/// Uses the ordinary executable watchdog while preserving merged stdout/stderr ordering.
pub(crate) fn run_command_with_merged_output(cmd: Command, log: &Path) -> Output {
    run_command_with_capture(cmd, Some(log))
}

/// Captures a command with either pipes or one shared log and the same deadline.
fn run_command_with_capture(mut cmd: Command, merged_log: Option<&Path>) -> Output {
    let label = format!("{:?}", cmd);
    if let Some(path) = merged_log {
        let log = fs::File::create(path).expect("merged command log");
        cmd.stdout(Stdio::from(log.try_clone().expect("merged log handle")));
        cmd.stderr(Stdio::from(log));
    } else {
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
    }
    // The compiled program is CPU work of this test: hold a token while it runs. Fixtures
    // that sleep or wait on the network do so inside the binary, within its own deadline.
    let _cpu_token = super::machine_slots::acquire();
    let mut child = cmd.spawn()
        .unwrap_or_else(|err| panic!("failed to run compiled binary {label}: {err}"));
    let stdout_reader = child.stdout.take().map(|mut pipe| std::thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).expect("compiled binary stdout");
        bytes
    }));
    let stderr_reader = child.stderr.take().map(|mut pipe| std::thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).expect("compiled binary stderr");
        bytes
    }));
    let timeout = codegen_binary_timeout();
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()
            .unwrap_or_else(|err| panic!("failed to wait for compiled binary {label}: {err}"))
        {
            break Some(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = match merged_log {
        Some(path) => fs::read(path).expect("merged command output"),
        None => stdout_reader.expect("stdout reader").join().expect("stdout reader panicked"),
    };
    let stderr = stderr_reader.map(|reader| reader.join().expect("stderr reader panicked"))
        .unwrap_or_default();
    let status = status.unwrap_or_else(|| panic!(
        "compiled binary timed out after {}s: {}\nstdout:\n{}\nstderr:\n{}",
        timeout.as_secs(), label,
        String::from_utf8_lossy(&stdout), String::from_utf8_lossy(&stderr),
    ));
    Output { status, stdout, stderr }
}

/// Returns the per-binary timeout for codegen fixtures.
fn codegen_binary_timeout() -> Duration {
    std::env::var("ELEPHC_TEST_BINARY_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .map(Duration::from_secs)
        .unwrap_or_else(|| Duration::from_secs(DEFAULT_BINARY_TIMEOUT_SECS))
}

/// Assembles user assembly, links it with a runtime object, runs the binary,
/// and returns stdout. Asserts the binary exits successfully. Used for happy-path codegen tests.
pub(crate) fn assemble_and_run(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) -> String {
    let raw = assemble_and_run_raw(
        user_asm,
        runtime_obj,
        dir,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );
    split_display_diagnostics(raw, String::new()).0
}

/// Assembles, links, and runs a happy-path fixture with per-process environment
/// overrides, returning its UTF-8 stdout.
pub(crate) fn assemble_and_run_with_env(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
    env: &[(&str, &std::ffi::OsStr)],
) -> String {
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    assemble_from_stdin(user_asm, &obj_path);
    link_binary(
        &obj_path,
        runtime_obj,
        &bin_path,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );
    let output = run_binary_with_env(&bin_path, dir, env);
    assert!(
        output.status.success(),
        "binary exited with error: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    split_display_diagnostics(
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
    .0
}

// Captures stdout and stderr from a compiled binary, along with its exit status.
// Used by tests that need to inspect both output streams without asserting success,
// or by error/regression tests that need to validate stderr without requiring exit failure.
pub(crate) struct ProgramOutput {
    // Raw stdout bytes decoded as UTF-8.
    pub(crate) stdout: String,
    // Raw stderr bytes decoded as UTF-8.
    pub(crate) stderr: String,
    // true if the process exited with a successful (zero) exit code.
    pub(crate) success: bool,
    // Preserves the exit code or terminating signal for failure diagnostics.
    pub(crate) status: std::process::ExitStatus,
}


/// Assembles, links, and runs a happy-path fixture, returning its UTF-8 stdout.
///
/// The raw variant skips the diagnostic split: callers that already separated the display
/// copies (`split_display_diagnostics`) use it to keep the program output pristine.
pub(crate) fn assemble_and_run_raw(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) -> String {
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    assemble_from_stdin(user_asm, &obj_path);

    link_binary(
        &obj_path,
        runtime_obj,
        &bin_path,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );

    let output = run_binary(&bin_path, dir);
    super::diagnostics::preserve_native_fixture_failure(user_asm, &output);
    assert!(
        output.status.success(),
        "binary exited with status {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8(output.stdout).unwrap()
}

/// Splits php CLI display diagnostics back onto the diagnostic stream.
///
/// `display_errors=1` is php's CLI default, so the released binary writes
/// `Warning:` / `Notice:` / `Deprecated:` / `Strict Standards:` lines through the output
/// layer, interleaved with program output exactly as php does. The AOT unit suite keeps its
/// historical split (program output on stdout, diagnostics on stderr) so a fixture can assert
/// either surface without the other leaking in.
pub(crate) fn split_display_diagnostics(stdout: String, stderr: String) -> (String, String) {
    const LEVELS: [&str; 6] = [
        "Warning: ",
        "Notice: ",
        "Deprecated: ",
        "Strict Standards: ",
        "Fatal error: ",
        "Parse error: ",
    ];
    let mut program = String::with_capacity(stdout.len());
    let mut diagnostics = String::new();
    let mut cursor = 0;
    while cursor < stdout.len() {
        let rest = &stdout[cursor..];
        // A diagnostic can start anywhere: php writes it at the current output position, so
        // an `echo` that already emitted a partial line leaves it mid-line. The display copy
        // still covers the rest of that line plus its terminating newline.
        let next = LEVELS
            .iter()
            .filter_map(|prefix| rest.find(prefix))
            .min()
            .map(|offset| cursor + offset);
        let Some(start) = next else {
            program.push_str(rest);
            break;
        };
        program.push_str(&stdout[cursor..start]);
        // php writes one separator newline immediately before every display line. It is
        // part of the diagnostic rendering, not program output, so move it from the
        // historical program stream onto the diagnostic stream.
        if program.ends_with('\n') {
            program.pop();
        }
        diagnostics.push('\n');
        let mut end = stdout[start..]
            .find('\n')
            .map_or(stdout.len(), |offset| start + offset + 1);
        // An uncaught throwable is one report: php prints the warning, the trace and the
        // closing `Fatal error:`/`__debuginfo()` line together. Move the whole block so a
        // test that asserts the uncaught report on stderr sees every line, not just the
        // first one.
        if stdout[start..].starts_with("Warning: Uncaught ") {
            if let Some(relative) = stdout[start..].find("\nFatal error: ") {
                let fatal = start + relative + 1;
                end = stdout[fatal..]
                    .find('\n')
                    .map_or(stdout.len(), |offset| fatal + offset + 1);
            } else {
                end = stdout.len();
            }
        } else if stdout[start..].starts_with("Fatal error: Allowed memory size of ") {
            // The memory-exhausted fatal is one report as well: the message line, `Stack trace:`
            // and every frame up to the closing `#<n> {main}` line belong on the diagnostic stream.
            if let Some(relative) = stdout[start..].find(" {main}\n") {
                end = start + relative + " {main}\n".len();
            } else {
                end = stdout.len();
            }
        } else if stdout[start..].starts_with("Fatal error: Uncaught ") {
            // An uncaught fatal is one report too: the message line, the trace, and the
            // closing `thrown in` line all belong on the diagnostic stream.
            if let Some(relative) = stdout[start..].find("\n  thrown in ") {
                let thrown = start + relative + 1;
                end = stdout[thrown..]
                    .find('\n')
                    .map_or(stdout.len(), |offset| thrown + offset + 1);
            } else {
                end = stdout.len();
            }
        }
        diagnostics.push_str(&stdout[start..end]);
        cursor = end;
    }
    // The moved display copy runs DURING the program, while `stderr` is usually the
    // exit-time heap report, so it belongs before the captured stderr to keep the
    // historical warning-then-heap-report order.
    diagnostics.push_str(&stderr);
    (program, diagnostics)
}

/// Normalizes php's display copy in place for fixtures that keep diagnostics interleaved
/// with program stdout, but historically dropped the CLI separator and location tail.
pub(crate) fn normalize_display_stdout(stdout: String) -> String {
    const LEVELS: [&str; 4] = [
        "Warning: ",
        "Notice: ",
        "Deprecated: ",
        "Strict Standards: ",
    ];
    let mut out = String::with_capacity(stdout.len());
    let mut chunks = stdout.split_inclusive('\n').peekable();
    while let Some(chunk) = chunks.next() {
        let text = chunk.trim_end_matches('\n');
        let separator = text.is_empty()
            && chunks.peek().is_some_and(|next| {
                let next = next.trim_end_matches('\n');
                LEVELS.iter().any(|level| next.starts_with(level))
            });
        if separator {
            continue;
        }
        if LEVELS.iter().any(|level| text.starts_with(level)) {
            out.push_str(strip_display_location(text));
            out.push('\n');
        } else if chunk.ends_with('\n')
            && chunks.peek().is_some_and(|next| {
                let next = next.trim_end_matches('\n');
                LEVELS.iter().any(|level| next.starts_with(level))
            })
        {
            // The separator newline can be the trailing byte of the preceding program
            // chunk rather than its own chunk; drop it so the historical inline display
            // assertions see `textWarning:` exactly as before.
            out.push_str(chunk.trim_end_matches('\n'));
        } else {
            out.push_str(chunk);
        }
    }
    out
}

/// Removes php's ` in <file> on line <n>` tail from one display line, when present.
fn strip_display_location(line: &str) -> &str {
    let Some(on_line) = line.rfind(" on line ") else {
        return line;
    };
    if !line[on_line + " on line ".len()..]
        .bytes()
        .all(|byte| byte.is_ascii_digit())
    {
        return line;
    }
    let Some(in_file) = line[..on_line].rfind(" in ") else {
        return line;
    };
    &line[..in_file]
}

/// Moves php's display diagnostics from stdout to stderr for the codegen test harness.
///
/// The compiled program keeps php's real surface (a display copy on stdout). The codegen suites
/// were written against the historical split, where program output is stdout and diagnostics are
/// stderr, so every capture helper applies this translation before assertions.
fn split_program_output(output: ProgramOutput) -> ProgramOutput {
    let (stdout, stderr) = split_display_diagnostics(output.stdout, output.stderr);
    ProgramOutput { stdout, stderr, ..output }
}

/// Captures the compiled binary's raw output, leaving php's display copy on stdout.
pub(crate) fn assemble_and_run_capture_raw(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) -> ProgramOutput {
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    assemble_from_stdin(user_asm, &obj_path);

    link_binary(
        &obj_path,
        runtime_obj,
        &bin_path,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );

    let output = run_binary(&bin_path, dir);

    if std::str::from_utf8(&output.stdout).is_err() || std::str::from_utf8(&output.stderr).is_err() {
        super::diagnostics::preserve_invalid_utf8_output(user_asm, &output);
    }
    ProgramOutput {
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
        success: output.status.success(),
        status: output.status,
    }
}

/// Captures a fixture with php's display copy restored to the historical stderr test model.
pub(crate) fn assemble_and_run_capture(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) -> ProgramOutput {
    split_program_output(assemble_and_run_capture_raw(
        user_asm,
        runtime_obj,
        dir,
        requirements,
        extra_link_paths,
        extra_frameworks,
    ))
}

/// Assembles and runs one fixture with extra environment variables.
///
/// Used by tests that exercise a runtime policy switch (for example
/// `ELEPHC_PHAR_REQUIRE_HASH`) without changing the policy of the test process.
pub(crate) fn assemble_and_run_capture_with_env(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
    env: &[(&str, &std::ffi::OsStr)],
) -> ProgramOutput {
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    assemble_from_stdin(user_asm, &obj_path);

    link_binary(
        &obj_path,
        runtime_obj,
        &bin_path,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );

    let output = run_binary_with_env(&bin_path, dir, env);

    if std::str::from_utf8(&output.stdout).is_err() || std::str::from_utf8(&output.stderr).is_err() {
        super::diagnostics::preserve_invalid_utf8_output(user_asm, &output);
    }
    split_program_output(ProgramOutput {
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
        success: output.status.success(),
        status: output.status,
    })
}

/// Assembles and runs one fixture with stderr merged into stdout at the OS level.
///
/// PHP's CLI writes `display_errors` diagnostics to stdout, and PHPT `--EXPECT--`
/// records them interleaved with program output. elephc writes runtime diagnostics to
/// stderr, so a PHPT runner must merge the two file descriptors before reading them;
/// concatenating captured streams afterwards would lose the source order.
pub(crate) fn assemble_and_run_capture_merged(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) -> ProgramOutput {
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    assemble_from_stdin(user_asm, &obj_path);
    link_binary(
        &obj_path,
        runtime_obj,
        &bin_path,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );

    let output = run_binary_merged(&bin_path, dir);
    ProgramOutput {
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::new(),
        success: output.status.success(),
        status: output.status,
    }
}

/// Assembles and links a fixture ONCE, then runs the binary once per argument vector and
/// captures every run, without asserting success.
///
/// Every other runner starts the program with no arguments, so `$argc` is always 1 and a fixture
/// whose control flow branches on `$argc` executes only one of its arms. Running the same binary
/// again with extra arguments executes the others.
pub(crate) fn assemble_and_run_capture_per_argv(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
    argvs: &[&[&str]],
) -> Vec<ProgramOutput> {
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    assemble_from_stdin(user_asm, &obj_path);
    link_binary(
        &obj_path,
        runtime_obj,
        &bin_path,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );

    argvs
        .iter()
        .map(|args| {
            let output = run_binary_with_args(&bin_path, dir, args);
            split_program_output(ProgramOutput {
                stdout: String::from_utf8(output.stdout).unwrap(),
                stderr: String::from_utf8(output.stderr).unwrap(),
                success: output.status.success(),
                status: output.status,
            })
        })
        .collect()
}

/// Assembles user assembly, links it with a runtime object, runs the binary,
/// and returns stderr. Asserts the binary exits with failure. Used for error/regression tests.
pub(crate) fn assemble_and_run_expect_failure(
    user_asm: &str,
    runtime_obj: &Path,
    dir: &Path,
    requirements: &TestLinkRequirements,
    extra_link_paths: &[String],
    extra_frameworks: &[String],
) -> String {
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");

    assemble_from_stdin(user_asm, &obj_path);

    link_binary(
        &obj_path,
        runtime_obj,
        &bin_path,
        requirements,
        extra_link_paths,
        extra_frameworks,
    );

    let output = run_binary(&bin_path, dir);
    assert!(!output.status.success(), "binary unexpectedly succeeded");

    // BOTH streams. PHP writes its uncaught-exception report to STDOUT — measured against 8.5 with
    // the two streams captured to separate files — and elephc now does the same, so a helper that
    // read only stderr would hand every failure assertion an empty string. Compiler diagnostics
    // still arrive on stderr, so both are returned rather than either one.
    let mut combined = String::from_utf8(output.stdout).unwrap();
    combined.push_str(&String::from_utf8(output.stderr).unwrap());
    combined
}

/// The V8 flag that ungates WebAssembly's exception-handling proposal on an engine that has it
/// but has not stabilized it.
///
/// The wasm32-wasi backend emits the FINAL encoding — `try_table` with an `exnref` catch clause —
/// so a module whose program contains a `try` needs the proposal enabled. Node stabilized it at
/// some point between the versions a developer may have installed, and an engine that gates it
/// rejects the module at COMPILE time with `Invalid opcode 0x1f (enable with
/// --experimental-wasm-exnref)`. The flag names the proposal the module already uses.
const WASM_EXNREF_FLAG: &str = "--experimental-wasm-exnref";

/// The extra arguments every `node` this suite spawns is given, probed once.
///
/// The probe asks whether the engine ACCEPTS the flag, not whether it needs it: an engine with
/// the proposal on by default still takes it as a no-op, while one that dropped the flag rejects
/// it — and passing a flag the engine does not know is a startup error on every run, which is
/// the failure mode this avoids. `node --<flag> -e "0"` exits zero exactly when the flag is
/// understood.
///
/// Probed rather than assumed because the alternative is a parity number that silently tracks
/// whichever node is installed: the same example corpus scored nine fewer matches on an engine
/// that gates the proposal, with no change to the compiler.
fn node_extra_args() -> &'static [&'static str] {
    static ARGS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    ARGS.get_or_init(|| {
        let accepted = Command::new("node")
            .arg(WASM_EXNREF_FLAG)
            .arg("-e")
            .arg("0")
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false);
        if accepted {
            vec![WASM_EXNREF_FLAG]
        } else {
            Vec::new()
        }
    })
}

/// A `node` command already carrying whatever this engine needs to run an elephc module.
///
/// Every spawn in the codegen suite goes through here — including the `--version` probes, for
/// which the extra arguments are inert — so no test has to know which proposals its program
/// reaches or which engine is installed.
pub(crate) fn node_command() -> Command {
    let mut command = Command::new("node");
    command.args(node_extra_args());
    command
}

/// Reports whether `node` cannot be started, printing the skip reason when it cannot.
///
/// With `ELEPHC_TEST_REQUIRE_WASM_HOSTS` set (CI installs both hosts and sets it) a missing
/// `node` fails the test instead.
///
/// The WASM tests compile first and only then run the module under `node`; returning silently
/// without it would let them pass as if they had checked the output. The message names the
/// running test so a skipped run is visible with `--nocapture` and in a failing-job log.
pub(crate) fn node_missing_skips_test() -> bool {
    if node_command().arg("--version").output().is_ok() {
        return false;
    }
    let thread = std::thread::current();
    let test = thread.name().unwrap_or("<unnamed test>");
    assert!(
        std::env::var_os("ELEPHC_TEST_REQUIRE_WASM_HOSTS").is_none(),
        "{test}: `node` cannot be started although ELEPHC_TEST_REQUIRE_WASM_HOSTS is set"
    );
    eprintln!(
        "SKIPPED {test}: `node` is not installed or not on PATH, so the compiled wasm32-wasi \
         module was not executed"
    );
    true
}
