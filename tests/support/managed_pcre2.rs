//! Purpose:
//! Builds shared managed-PCRE2 fixtures for integration tests that invoke the CLI.
//! Supplies exact cache metadata around a target-aligned system PCRE2 test provider.
//!
//! Called from:
//! - Codegen and standalone integration-test helpers whose programs require PCRE2.
//!
//! Key details:
//! - Fixtures use the production cache key and receipt schema without downloading sources.
//! - Recipe and source identity come from the catalog, not a separately pinned revision.
//! - System PCRE2 archives are admitted only inside this test provider; production resolution
//!   remains fail-closed and never falls back to system libraries.
//! - Provider and shim results, including a miss, are cached per target. Each target has
//!   its own `OnceLock`, so one thread builds or searches that target while another target
//!   proceeds independently.
//! - `managed_pcre2_execution_skip_reason` skips only where a missing provider is expected.
//!   Linux, macOS, and any process with `CI` set panic through `test_pcre2_provider` instead.
//!   That check runs when a regex fixture is prepared. The host self-test lives with the
//!   regex capacity tests, not in every binary that includes this module.
//!   A later compile or link failure must still fail the caller.

#![allow(dead_code)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use elephc::codegen::platform::{Arch, Platform, Target};
use serde_json::json;
use sha2::{Digest, Sha256};

const PCRE2_VERSION: &str = "10.47";

/// Reads the fixture's recipe and source identity from the production catalog.
///
/// The catalog identity (recipe revision and source SHA-256) and the project files embedded
/// below are canonicalized by `examples/date-json-regex/elephc.toml` and
/// `examples/date-json-regex/elephc.lock`; reading the catalog keeps them from drifting.
fn fixture_pcre2_version() -> &'static elephc::native_deps::PackageVersion {
    elephc::native_deps::packages()
        .iter()
        .find(|package| package.name == "pcre2")
        .expect("managed-PCRE2 fixture package must exist")
        .versions
        .iter()
        .find(|version| version.version == PCRE2_VERSION)
        .expect("managed-PCRE2 fixture version must exist")
}

/// Tool identity fields needed to reproduce the production native cache key.
struct TestNativeToolchain {
    target: String,
    abi: String,
    fingerprint: String,
    compiler_command: String,
    compiler_version: String,
    archiver_command: String,
    archiver_version: String,
    ranlib_command: String,
    ranlib_version: String,
}

/// Header/library pair selected for one supported test target.
pub(crate) struct TestPcre2Provider {
    target: String,
    include_dir: PathBuf,
    library_dir: PathBuf,
}

/// Configures a CLI child process with an isolated host-target managed-PCRE2 project.
pub(crate) fn configure_host_managed_pcre2(command: &mut Command, dir: &Path) {
    let cache = prepare_managed_pcre2_cli_project(dir, Target::detect_host());
    command.env("ELEPHC_NATIVE_CACHE", cache);
}

/// Counts completed attempts to compile the embedded shim in this process.
static SHIM_BUILD_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Returns how many times this process has started compiling the embedded shim.
///
/// Callers use this to show that concurrent requests for one target share one build.
pub(crate) fn test_pcre2_shim_build_count() -> usize {
    SHIM_BUILD_COUNT.load(Ordering::SeqCst)
}

/// Returns the cached shim archive for `target`, compiling it on the first request.
///
/// Each target has its own `OnceLock`. The map mutex only publishes that slot; the
/// slot then lets one thread run `gcc` and `ar` while every other caller for the
/// same target waits and receives the same archive path.
pub(crate) fn test_pcre2_shim_archive(target: Target) -> &'static Path {
    type ShimSlot = Arc<Mutex<Option<&'static Path>>>;
    static SHIMS: LazyLock<Mutex<HashMap<&'static str, ShimSlot>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));

    let slot = {
        let mut cache = lock_test_cache(&SHIMS);
        cache
            .entry(target.as_str())
            .or_insert_with(|| Arc::new(Mutex::new(None)))
            .clone()
    };
    // The slot lock serializes the build, so concurrent callers still share one. The archive is
    // checked on every use: a temp-dir cleanup that removed it mid-run (it once cost 246 false
    // failures) makes the next caller rebuild it instead of linking against a vanished file.
    let mut published = lock_test_cache(&slot);
    if let Some(path) = *published {
        if path.exists() {
            return path;
        }
    }
    let path: &'static Path = Box::leak(Box::new(compile_test_pcre2_shim(target)));
    *published = Some(path);
    path
}

/// Compiles and archives the embedded shim against the selected target's PCRE2 headers.
///
/// `test_pcre2_shim_archive` calls this from one `OnceLock` per target, so concurrent
/// callers do not share the object file or the `ar rcs` destination.
fn compile_test_pcre2_shim(target: Target) -> PathBuf {
    SHIM_BUILD_COUNT.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "elephc_test_pcre2_shim_{}_{}",
        std::process::id(),
        target.as_str()
    ));
    fs::create_dir_all(&dir).expect("failed to create PCRE2 shim test directory");
    let source = dir.join("elephc_pcre2_shim.c");
    let object = dir.join("elephc_pcre2_shim.o");
    let archive = dir.join("libelephc_pcre2_shim.a");
    fs::write(
        &source,
        include_str!("../../src/native_deps/recipes/pcre2_shim.c"),
    )
    .expect("failed to write embedded PCRE2 shim source");

    let compiler = test_c_compiler(target);
    let mut compile = Command::new(compiler);
    compile.args(["-c", "-fPIC", "-DPCRE2_STATIC"]);
    if target.platform == Platform::MacOS {
        compile.args(["-arch", target.darwin_arch_name()]);
    }
    compile.arg(format!(
        "-I{}",
        test_pcre2_provider(target).include_dir.display()
    ));
    let output = compile
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("failed to run C compiler for PCRE2 shim test provider");
    assert!(
        output.status.success(),
        "PCRE2 shim test-provider compilation failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let archiver = compiler
        .strip_suffix("gcc")
        .map(|prefix| format!("{prefix}ar"))
        .unwrap_or_else(|| "ar".to_string());
    let output = Command::new(archiver)
        .arg("rcs")
        .arg(&archive)
        .arg(&object)
        .output()
        .expect("failed to archive PCRE2 shim test provider");
    assert!(
        output.status.success(),
        "PCRE2 shim test-provider archive failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    archive
}

/// Locks a process-wide test cache, recovering the map if an earlier caller panicked.
fn lock_test_cache<T>(cache: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Returns the target-aware C compiler used by the system-aligned shim test provider.
fn test_c_compiler(target: Target) -> &'static str {
    match target.platform {
        Platform::MacOS => "cc",
        Platform::Linux => target.linker_cmd(),
        Platform::Windows => panic!("managed native fixtures do not support Windows"),
    }
}

/// Returns the cached static PCRE2 provider for `target`, searching each target once.
///
/// A miss is cached as `None` for that target only. The map mutex only publishes the
/// target's `OnceLock`; that slot runs the directory search once, including when
/// several threads ask for the same target together.
pub(crate) fn find_test_pcre2_provider(target: Target) -> Option<&'static TestPcre2Provider> {
    static CACHED: LazyLock<
        Mutex<HashMap<&'static str, Arc<OnceLock<Option<&'static TestPcre2Provider>>>>>,
    > = LazyLock::new(|| Mutex::new(HashMap::new()));

    let slot = {
        let mut cache = lock_test_cache(&CACHED);
        cache
            .entry(target.as_str())
            .or_insert_with(|| Arc::new(OnceLock::new()))
            .clone()
    };
    *slot.get_or_init(|| {
        locate_test_pcre2_provider(target).map(|provider| &*Box::leak(Box::new(provider)))
    })
}

/// Searches the target's static PCRE2 prefixes and returns the first complete one.
fn locate_test_pcre2_provider(target: Target) -> Option<TestPcre2Provider> {
    let candidates: Vec<(PathBuf, PathBuf)> = match target.platform {
        Platform::MacOS => {
            let mut candidates = Vec::new();
            if let Some(prefix) = std::env::var_os("HOMEBREW_PREFIX") {
                let pcre2 = PathBuf::from(prefix).join("opt/pcre2");
                candidates.push((pcre2.join("include"), pcre2.join("lib")));
            }
            candidates.extend([
                (
                    "/opt/homebrew/opt/pcre2/include".into(),
                    "/opt/homebrew/opt/pcre2/lib".into(),
                ),
                (
                    "/usr/local/opt/pcre2/include".into(),
                    "/usr/local/opt/pcre2/lib".into(),
                ),
            ]);
            candidates
        }
        Platform::Linux => {
            let tuple = match target.arch {
                Arch::AArch64 => "aarch64-linux-gnu",
                Arch::X86_64 => "x86_64-linux-gnu",
            };
            vec![
                ("/usr/include".into(), "/usr/lib".into()),
                ("/usr/local/include".into(), "/usr/local/lib".into()),
                ("/usr/include".into(), format!("/usr/lib/{tuple}").into()),
                ("/usr/include".into(), format!("/lib/{tuple}").into()),
            ]
        }
        Platform::Windows => return None,
    };
    for (include_dir, library_dir) in candidates {
        let has_headers = include_dir.join("pcre2.h").is_file()
            && include_dir.join("pcre2posix.h").is_file();
        let has_posix = library_dir.join("libpcre2-posix.a").is_file();
        let has_core = library_dir.join("libpcre2-8.a").is_file();
        if has_headers && has_posix && has_core {
            return Some(TestPcre2Provider {
                target: target.as_str().to_string(),
                include_dir,
                library_dir,
            });
        }
    }
    None
}

/// Reports whether `target` must have the static PCRE2 provider.
///
/// Linux and macOS are the hosts that execute these fixtures, and CI images install
/// the aligned archives. iOS device and Simulator targets do not execute the host
/// binary, so a missing provider is expected there unless `CI` is set.
fn provider_is_required(target: Target) -> bool {
    if std::env::var_os("CI").is_some() {
        return true;
    }
    matches!(target.platform, Platform::Linux | Platform::MacOS) && !target.is_ios()
}

/// Reports why `target` cannot execute a managed-PCRE2 CLI fixture.
///
/// `None` means the caller must compile and run. On Linux, macOS, or when `CI` is
/// set, a missing provider panics with the same message as `test_pcre2_provider`
/// instead of producing a skip. `Some` is an explicit supported skip for a host
/// that is not expected to have the archives: Windows, iOS (device or Simulator),
/// or another non-CI host whose prefixes are absent. Callers must not use this to
/// absorb a compile or link failure after the fixture has been prepared.
pub(crate) fn managed_pcre2_execution_skip_reason(target: Target) -> Option<String> {
    if provider_is_required(target) {
        let _provider = test_pcre2_provider(target);
        return None;
    }
    if target.platform == Platform::Windows || target.is_ios() {
        return Some(format!(
            "supported skip: managed PCRE2 capacity regressions execute on the host and do not run for {}",
            target.as_str()
        ));
    }
    if find_test_pcre2_provider(target).is_none() {
        return Some(format!(
            "supported skip: managed PCRE2 fixture is unavailable for {}: aligned pcre2.h, pcre2posix.h, libpcre2-posix.a, and libpcre2-8.a were not found",
            target.as_str()
        ));
    }
    None
}

/// Reports why the host under test cannot execute a managed-PCRE2 CLI fixture.
pub(crate) fn host_managed_pcre2_execution_skip_reason() -> Option<String> {
    managed_pcre2_execution_skip_reason(Target::detect_host())
}

/// Discovers one target-aligned system PCRE2 header/library prefix for integration tests.
///
/// Panics when the archives are missing. That is the same failure the regex capacity
/// regressions use on Linux, macOS, and CI; those hosts do not skip a missing provider.
fn test_pcre2_provider(target: Target) -> &'static TestPcre2Provider {
    if target.platform == Platform::Windows {
        panic!("managed native fixtures do not support Windows");
    }
    find_test_pcre2_provider(target).unwrap_or_else(|| {
        panic!(
            "integration regex tests require aligned pcre2.h, pcre2posix.h, \
             libpcre2-posix.a and libpcre2-8.a for {}",
            target.as_str()
        )
    })
}

/// Returns one header from the target-aligned PCRE2 test provider.
pub(crate) fn test_pcre2_header_path(target: Target, name: &str) -> PathBuf {
    test_pcre2_provider(target).include_dir.join(name)
}

/// Returns whether the aligned host PCRE2 provider declares the 10.43
/// `PCRE2_EXTRA_CASELESS_RESTRICT` extra option used by PHP's `/r` modifier.
pub(crate) fn pcre2_supports_caseless_restrict(target: Target) -> bool {
    fs::read_to_string(test_pcre2_header_path(target, "pcre2.h"))
        .is_ok_and(|header| header.contains("PCRE2_EXTRA_CASELESS_RESTRICT"))
}

/// Returns the library directory from the target-aligned PCRE2 test provider.
pub(crate) fn test_pcre2_library_dir(target: Target) -> PathBuf {
    test_pcre2_provider(target).library_dir.clone()
}

/// Returns one static archive from the target-aligned PCRE2 test provider.
pub(crate) fn test_pcre2_static_archive_path(target: Target, name: &str) -> PathBuf {
    test_pcre2_provider(target)
        .library_dir
        .join(format!("lib{name}.a"))
}

/// Creates a PCRE2 project and verified cache artifact for one isolated CLI test.
pub(crate) fn prepare_managed_pcre2_cli_project(dir: &Path, target: Target) -> PathBuf {
    fs::write(
        dir.join("elephc.toml"),
        include_bytes!("../../examples/date-json-regex/elephc.toml"),
    )
    .expect("failed to write managed-PCRE2 test manifest");
    fs::write(
        dir.join("elephc.lock"),
        include_bytes!("../../examples/date-json-regex/elephc.lock"),
    )
    .expect("failed to write managed-PCRE2 test lock");

    let cache = dir.join("managed-native-cache");
    populate_managed_pcre2_cache(&cache, target);
    cache
}

/// Populates an existing managed-native cache with the target-aligned PCRE2 fixture.
pub(crate) fn populate_managed_pcre2_cache(cache: &Path, target: Target) {
    let version = fixture_pcre2_version();
    let toolchain = resolve_test_native_toolchain(target);
    let artifact = cache
        .join("artifacts")
        .join("pcre2")
        .join(version.version)
        .join(format!("r{}", version.recipe_revision))
        .join(version.source.sha256)
        .join(&toolchain.target)
        .join(&toolchain.abi)
        .join(&toolchain.fingerprint);
    let include = artifact.join("include");
    let lib = artifact.join("lib");
    fs::create_dir_all(&include).expect("failed to create managed-PCRE2 include fixture");
    fs::create_dir_all(&lib).expect("failed to create managed-PCRE2 library fixture");

    copy_nonempty(
        &test_pcre2_header_path(target, "pcre2.h"),
        &include.join("pcre2.h"),
    );
    copy_nonempty(
        &test_pcre2_header_path(target, "pcre2posix.h"),
        &include.join("pcre2posix.h"),
    );
    copy_nonempty(
        test_pcre2_shim_archive(target),
        &lib.join("libelephc_pcre2_shim.a"),
    );
    copy_nonempty(
        &test_pcre2_static_archive_path(target, "pcre2-posix"),
        &lib.join("libpcre2-posix.a"),
    );
    copy_nonempty(
        &test_pcre2_static_archive_path(target, "pcre2-8"),
        &lib.join("libpcre2-8.a"),
    );

    let output_paths = [
        "include/pcre2.h",
        "include/pcre2posix.h",
        "lib/libelephc_pcre2_shim.a",
        "lib/libpcre2-posix.a",
        "lib/libpcre2-8.a",
    ];
    let outputs = output_paths
        .iter()
        .map(|relative| {
            let path = artifact.join(relative);
            let metadata = fs::metadata(&path).expect("failed to inspect managed-PCRE2 output");
            json!({
                "path": relative,
                "size": metadata.len(),
                "sha256": sha256_file(&path),
            })
        })
        .collect::<Vec<_>>();
    let receipt = json!({
        "schema": 1,
        "package": "pcre2",
        "version": version.version,
        "recipe": version.recipe_revision,
        "source_sha256": version.source.sha256,
        "target": toolchain.target,
        "abi": toolchain.abi,
        "compiler": {
            "command": toolchain.compiler_command,
            "version": toolchain.compiler_version,
        },
        "archiver": {
            "command": toolchain.archiver_command,
            "version": toolchain.archiver_version,
        },
        "ranlib": {
            "command": toolchain.ranlib_command,
            "version": toolchain.ranlib_version,
        },
        "toolchain_fingerprint": toolchain.fingerprint,
        "outputs": outputs,
        "created_by": "elephc-codegen-test-provider",
    });
    let mut encoded =
        serde_json::to_vec_pretty(&receipt).expect("failed to encode managed-PCRE2 receipt");
    encoded.push(b'\n');
    fs::write(artifact.join("receipt.json"), encoded)
        .expect("failed to write managed-PCRE2 receipt");
}

/// Resolves target tools and reproduces the production fingerprint payload.
fn resolve_test_native_toolchain(target: Target) -> TestNativeToolchain {
    // Keep this selection and payload synchronized with production fingerprint inputs.
    let suffix = target
        .as_str()
        .replace('-', "_")
        .to_ascii_uppercase();
    let cc = selected_native_tool("CC", &suffix);
    let ar = selected_native_tool("AR", &suffix);
    let ranlib = selected_native_tool("RANLIB", &suffix);
    let tuple = normalized_success(
        Command::new(&cc).arg("-dumpmachine").output(),
        "query native test compiler tuple",
    );
    let abi = native_test_abi(target, &tuple);
    let cc_version = normalized_success(
        Command::new(&cc).arg("--version").output(),
        "query native test compiler version",
    );
    let ar_version = native_tool_version(&ar, "archiver");
    let ranlib_version = native_tool_version(&ranlib, "ranlib");
    let sdk = if target.platform == Platform::MacOS {
        normalized_success(
            Command::new("xcrun")
                .args(["--sdk", "macosx", "--show-sdk-version"])
                .output(),
            "query native test SDK",
        )
    } else {
        String::new()
    };
    let cc_name = cc.to_string_lossy().into_owned();
    let ar_name = ar.to_string_lossy().into_owned();
    let ranlib_name = ranlib.to_string_lossy().into_owned();
    let environment = fingerprinted_test_environment();
    let payload = format!(
        "target={}\nabi={}\ntuple={}\ncc={}\ncc-version={}\nar={}\nar-version={}\nranlib={}\nranlib-version={}\nsdk={}\nCFLAGS=-fPIC\n{}",
        target.as_str(),
        abi,
        tuple,
        cc_name,
        cc_version,
        ar_name,
        ar_version,
        ranlib_name,
        ranlib_version,
        sdk,
        environment
    );
    TestNativeToolchain {
        target: target.as_str().to_string(),
        abi,
        fingerprint: sha256_bytes(payload.as_bytes()),
        compiler_command: cc_name,
        compiler_version: cc_version,
        archiver_command: ar_name,
        archiver_version: ar_version,
        ranlib_command: ranlib_name,
        ranlib_version,
    }
}

/// Applies the production target-specific, generic, then conventional tool precedence.
fn selected_native_tool(tool: &str, suffix: &str) -> PathBuf {
    for name in [
        format!("ELEPHC_NATIVE_{tool}_{suffix}"),
        format!("ELEPHC_NATIVE_{tool}"),
    ] {
        if let Some(value) = std::env::var_os(&name) {
            assert!(!value.is_empty(), "{name} must not be empty");
            return PathBuf::from(value);
        }
    }
    PathBuf::from(tool.to_ascii_lowercase())
}

/// Normalizes the host tuple into the ABI directory used by native resolution.
fn native_test_abi(target: Target, tuple: &str) -> String {
    let arch = match target.arch {
        Arch::AArch64 => "aarch64",
        Arch::X86_64 => "x86_64",
    };
    match target.platform {
        Platform::MacOS => format!("{arch}-apple-darwin"),
        Platform::Linux => {
            let lower = tuple.to_ascii_lowercase();
            let environment = if lower.contains("musl") {
                "musl"
            } else if lower.contains("gnu") {
                "gnu"
            } else if cfg!(target_env = "musl") {
                "musl"
            } else {
                "gnu"
            };
            format!("{arch}-unknown-linux-{environment}")
        }
        Platform::Windows => panic!("managed native fixtures do not support Windows"),
    }
}

/// Returns a normalized tool version using the production flag and hash fallback order.
fn native_tool_version(command: &Path, label: &str) -> String {
    for flag in ["--version", "-V"] {
        if let Ok(output) = Command::new(command).arg(flag).output() {
            if output.status.success() {
                let normalized = normalized_output(output);
                if !normalized.is_empty() {
                    return normalized;
                }
            }
        }
    }
    let executable = resolve_test_executable(command)
        .unwrap_or_else(|| panic!("cannot resolve native test {label} '{}'", command.display()));
    format!("binary-sha256={}", sha256_file(&executable))
}

/// Resolves a bare tool through PATH or canonicalizes an explicit executable path.
fn resolve_test_executable(command: &Path) -> Option<PathBuf> {
    if command.components().count() > 1 {
        return fs::canonicalize(command).ok();
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|directory| {
        let candidate = directory.join(command);
        fs::metadata(&candidate)
            .is_ok_and(|metadata| metadata.is_file())
            .then(|| fs::canonicalize(candidate).ok())
            .flatten()
    })
}

/// Requires a successful tool probe and returns its normalized output.
fn normalized_success(
    output: std::io::Result<Output>,
    action: &str,
) -> String {
    let output = output.unwrap_or_else(|error| panic!("{action}: {error}"));
    assert!(
        output.status.success(),
        "{action} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    normalized_output(output)
}

/// Collapses a tool's stdout or stderr whitespace exactly like the production resolver.
fn normalized_output(output: Output) -> String {
    let bytes = if output.stdout.is_empty() {
        output.stderr
    } else {
        output.stdout
    };
    String::from_utf8_lossy(&bytes)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Encodes PATH and SYSTEMROOT, matching `toolchain::fingerprinted_environment`.
///
/// Temporary directories are forwarded to recipe builds and are not hashed.
fn fingerprinted_test_environment() -> String {
    let mut output = String::new();
    for name in ["PATH", "SYSTEMROOT"] {
        let value = std::env::var_os(name)
            .unwrap_or_else(OsString::new)
            .to_string_lossy()
            .into_owned();
        output.push_str(&format!("{name}={value}\n"));
    }
    output.push_str("LC_ALL=C\nLANG=C\n");
    output
}

/// Copies one fixture file and rejects missing or empty provider outputs.
fn copy_nonempty(source: &Path, destination: &Path) {
    let metadata = fs::metadata(source)
        .unwrap_or_else(|error| panic!("missing native test provider '{}': {error}", source.display()));
    assert!(
        metadata.is_file() && metadata.len() > 0,
        "native test provider '{}' must be a non-empty file",
        source.display()
    );
    // `fs::copy` preserves the provider's mode. Homebrew archives are read-only, so a second
    // compile in the same isolated project cannot truncate the first cache copy. Removing only
    // this known fixture destination makes population repeatable without changing the provider
    // or production cache permissions.
    if let Err(error) = fs::remove_file(destination) {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::NotFound,
            "failed to replace native test provider destination '{}': {error}",
            destination.display()
        );
    }
    fs::copy(source, destination).unwrap_or_else(|error| {
        panic!(
            "failed to copy native test provider '{}' to '{}': {error}",
            source.display(),
            destination.display()
        )
    });
}

/// Computes a lowercase SHA-256 digest for one fixture output.
fn sha256_file(path: &Path) -> String {
    let bytes =
        fs::read(path).unwrap_or_else(|error| panic!("failed to hash '{}': {error}", path.display()));
    sha256_bytes(&bytes)
}

/// Computes a lowercase SHA-256 digest for an in-memory fingerprint payload.
fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Keeps the CLI fixture's catalog identity aligned with its embedded project lock.
#[test]
fn managed_pcre2_fixture_identity_matches_embedded_lock() {
    let lock: toml::Value = toml::from_str(
        include_str!("../../examples/date-json-regex/elephc.lock"),
    ).unwrap();
    let package = lock["package"].as_array().unwrap().iter()
        .find(|package| package["name"].as_str() == Some("pcre2"))
        .unwrap();
    let version = fixture_pcre2_version();
    assert_eq!(package["version"].as_str(), Some(version.version));
    assert_eq!(package["recipe"].as_integer(), Some(i64::from(version.recipe_revision)));
    assert_eq!(package["source"]["sha256"].as_str(), Some(version.source.sha256));
}
