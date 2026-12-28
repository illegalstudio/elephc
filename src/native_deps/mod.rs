//! Purpose:
//! Exposes curated native dependency commands, immutable catalog types, and read-only compilation resolution.
//!
//! Called from:
//! - Top-level CLI dispatch, compiler pipeline integration, tests, and future curated package recipes.
//!
//! Key details:
//! - Native commands own materialization; compilation resolution is read-only and never falls back to system libraries.

pub(crate) mod archive;
pub(crate) mod cache;
mod catalog;
mod cli;
mod doctor;
mod download;
mod error;
mod lockfile;
mod manifest;
mod materialize;
mod orchestration;
mod prune;
pub(crate) mod project;
mod receipt;
mod recipe;
mod recipes;
mod requirements;
mod resolver;
pub(crate) mod toolchain;
mod util;
pub(crate) use util::atomic_write;

use std::collections::HashSet;
use std::path::Path;

use crate::codegen::platform::Target;

pub use catalog::{packages, version, ArchiveFormat, PackageSpec, PackageVersion, SourceArchive};
pub use cli::{native_help, parse_native_args, NativeCommand, NativeOptions, NativeParseOutcome};
pub use error::{NativeError, NativeErrorKind};
pub(crate) use error::recovery_from_project;
pub use orchestration::NativeRunOutput;
pub use project::{discover_for_source, ProjectPaths};
pub use requirements::NativeRequirement;
pub use resolver::{resolve_for_compilation, resolve_for_compilation_in_cache, ResolvedNativePackage};
pub use toolchain::NativeToolchain;

/// Native packages a project manifest already declares, plus whether its lock still
/// matches that manifest. A scan uses this to avoid demanding a package forever.
#[derive(Debug, Default)]
pub(crate) struct DeclaredPackages {
    pub(crate) packages: HashSet<String>,
    /// Declared packages whose target artifact receipt and link inputs are present and valid.
    pub(crate) ready: HashSet<String>,
    /// Declared package -> the package in its transitive closure that failed verification.
    pub(crate) failed_packages: std::collections::HashMap<String, String>,
    pub(crate) lock_fresh: bool,
}

/// Reads the manifest/lock nearest `source`. Returns `None` when there is no project,
/// and an error when a present manifest cannot be parsed: silently disabling the
/// declared-package filter would make the scan demand a package the build already has.
/// A declared package is ready only when the selected target's receipt and link inputs
/// verify, so a fresh checkout with an empty cache stays a finding.
pub(crate) fn declared_packages(
    source: &Path,
    target: Target,
) -> Result<Option<DeclaredPackages>, String> {
    declared_packages_with(source, target, |source, target, requirements| {
        resolve_for_compilation(source, target, requirements).map(|_| ()).map_err(|error| {
            error.package.unwrap_or_else(|| requirements[0].package_name().to_string())
        })
    })
}

/// Shared manifest/lock/receipt inspection with an injected readiness predicate, so tests can
/// exercise a real cache without mutating the process environment.
fn declared_packages_with(
    source: &Path,
    target: Target,
    mut is_ready: impl FnMut(&Path, Target, &[NativeRequirement]) -> Result<(), String>,
) -> Result<Option<DeclaredPackages>, String> {
    let project = match project::discover_for_source(source) {
        Ok(Some(project)) => project,
        Ok(None) => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !project.manifest.exists() {
        return Ok(None);
    }
    let manifest = manifest::ManifestDocument::load(&project.manifest).map_err(|error| {
        format!(
            "cannot parse native manifest '{}': {error}",
            project.manifest.display()
        )
    })?;
    let packages: HashSet<String> = manifest.dependencies().keys().cloned().collect();
    let lock_fresh = lockfile::NativeLock::load(&project.lock)
        .ok()
        .map(|lock| lock.validate_current(&manifest).is_ok())
        .unwrap_or(false);
    let mut ready = HashSet::new();
    let mut failed_packages = std::collections::HashMap::new();
    for package in &packages {
        let requirements = [NativeRequirement::package(package.clone())];
        match is_ready(source, target, &requirements) {
            Ok(()) => {
                ready.insert(package.clone());
            }
            Err(failed) => {
                failed_packages.insert(package.clone(), failed);
            }
        }
    }
    Ok(Some(DeclaredPackages {
        packages,
        ready,
        failed_packages,
        lock_fresh,
    }))
}

/// Test-only variant of [`declared_packages`] that resolves artifacts from an explicit cache root.
#[cfg(test)]
fn declared_packages_in_cache(
    source: &Path,
    target: Target,
    cache_root: &Path,
) -> Result<Option<DeclaredPackages>, String> {
    declared_packages_with(source, target, |source, target, requirements| {
        resolve_for_compilation_in_cache(source, target, requirements, cache_root)
            .map(|_| ())
            .map_err(|error| {
                error
                    .package
                    .unwrap_or_else(|| requirements[0].package_name().to_string())
            })
    })
}

/// Shared with `php_ext`, which compiles hosted extensions with the same target
/// toolchain. Re-exported rather than reimplemented so both paths keep the same
/// environment hygiene and exit-code checking.
pub(crate) use toolchain::run_checked;

/// Executes a native command with the production HTTPS, curated recipe, and system toolchain services.
pub fn run_native_command(command: &NativeCommand, cwd: &Path) -> Result<NativeRunOutput, NativeError> {
    let downloader = download::HttpsDownloader::new()?;
    orchestration::run_native_command_with(
        command,
        cwd,
        &downloader,
        &recipe::CuratedRecipes,
        &toolchain::SystemToolchains,
    )
}

#[cfg(test)]
mod tests {
    use super::{declared_packages, declared_packages_in_cache};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A malformed project manifest must surface an error instead of silently turning
    /// off the scanner's declared-package filter.
    #[test]
    fn declared_packages_reports_a_malformed_manifest() {
        let root = std::env::temp_dir().join(format!(
            "elephc-native-declared-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("elephc.toml"),
            "[native]\nschema = 1\ndependencies = { curl = \"8.11.1\" }\n",
        )
        .unwrap();
        assert!(declared_packages(
            &root.join("main.php"),
            crate::codegen::platform::Target::detect_host()
        )
        .is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Fabricates one complete, verifiable artifact for a catalog package in `cache` so a
    /// declared package can be observed moving from ready to not-ready as its receipt changes.
    fn fabricate_artifact(
        cache: &super::cache::CacheLayout,
        package: &str,
        toolchain: &super::toolchain::NativeToolchain,
        target: crate::codegen::platform::Target,
    ) -> std::path::PathBuf {
        let version = super::catalog::version(package, None).expect("catalog package");
        let key = super::cache::ArtifactKey {
            package,
            version: version.version,
            recipe: version.recipe_revision,
            source_sha256: version.source.sha256,
            target: target.as_str(),
            abi: &toolchain.abi,
            toolchain_fingerprint: &toolchain.fingerprint,
        };
        let root = cache.artifact_path(&key).expect("artifact path");
        let retained: Vec<&str> = version
            .retained_headers
            .iter()
            .chain(version.ordered_link_outputs.iter())
            .copied()
            .collect();
        for relative in &retained {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().expect("catalog output parent")).unwrap();
            std::fs::write(&path, b"fixture").unwrap();
        }
        let outputs = super::receipt::collect_outputs(&root, &retained).unwrap();
        let identity = super::receipt::ToolIdentity {
            command: "fixture".into(),
            version: "fixture".into(),
        };
        let receipt = super::receipt::ArtifactReceipt {
            schema: 1,
            package: package.to_string(),
            version: version.version.to_string(),
            recipe: version.recipe_revision,
            source_sha256: version.source.sha256.to_string(),
            target: target.as_str().to_string(),
            abi: toolchain.abi.clone(),
            compiler: identity.clone(),
            archiver: identity.clone(),
            ranlib: identity,
            toolchain_fingerprint: toolchain.fingerprint.clone(),
            outputs,
            created_by: "test".to_string(),
        };
        receipt.write(&root).unwrap();
        root
    }

    /// A real manifest, fresh lock, and verified receipt mark the declared package ready;
    /// a missing artifact, a foreign-target receipt, or a stale lock each clear the matching
    /// state, and `filter_declared_packages` keeps the `--locked` remediation for a miss.
    #[test]
    fn declared_packages_verifies_real_lock_and_target_receipts() {
        use super::toolchain::ToolchainProvider;

        let root = std::env::temp_dir().join(format!(
            "elephc-native-declared-ready-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let manifest_text =
            "[native]\nschema = 1\n[native.dependencies]\npcre2 = \"10.47\"\n";
        std::fs::write(root.join("elephc.toml"), manifest_text).unwrap();
        let manifest = super::manifest::ManifestDocument::parse(manifest_text).unwrap();
        let lock_text = super::lockfile::NativeLock::from_manifest(&manifest)
            .unwrap()
            .render()
            .unwrap();
        std::fs::write(root.join("elephc.lock"), &lock_text).unwrap();
        let cache_root = root.join("cache");
        let cache = super::cache::CacheLayout::from_values(
            &root,
            Some(cache_root.as_os_str()),
            None,
            None,
        )
        .unwrap();
        let source = root.join("main.php");
        let target = crate::codegen::platform::Target::detect_host();
        let toolchain = super::toolchain::SystemToolchains
            .resolve(target)
            .expect("host toolchain");
        let artifact = fabricate_artifact(&cache, "pcre2", &toolchain, target);

        let declared = declared_packages_in_cache(&source, target, &cache_root)
            .unwrap()
            .expect("manifest present");
        assert!(declared.packages.contains("pcre2"));
        assert!(declared.ready.contains("pcre2"), "verified receipt must be ready");
        assert!(declared.lock_fresh, "matching lock must be fresh");
        let mut ready_findings = vec![crate::scanner::Finding {
            tier: crate::scanner::Tier::Package,
            site: None,
            symbol: "pcre2".to_string(),
            message: "pcre2 requires the managed package(s): pcre2".to_string(),
            remediation: crate::scanner::Remediation::Package {
                packages: vec!["pcre2"],
                flag: None,
            },
            vendor_only: false,
        }];
        crate::scanner::filter_declared_packages_for_test(
            &mut ready_findings,
            &declared,
            target.as_str(),
            "main.php",
        );
        assert!(
            ready_findings.is_empty(),
            "a declared ready package must be suppressed: {ready_findings:?}"
        );

        let receipt_path = artifact.join("receipt.json");
        let valid_receipt = std::fs::read_to_string(&receipt_path).unwrap();
        let mut tampered: serde_json::Value = serde_json::from_str(&valid_receipt).unwrap();
        let other_target = if target.as_str() == "macos-aarch64" {
            "linux-x86_64"
        } else {
            "macos-aarch64"
        };
        tampered["target"] = serde_json::Value::String(other_target.to_string());
        std::fs::write(&receipt_path, serde_json::to_vec(&tampered).unwrap()).unwrap();
        let cross_target = declared_packages_in_cache(&source, target, &cache_root)
            .unwrap()
            .expect("manifest present");
        assert!(cross_target.packages.contains("pcre2"));
        assert!(
            !cross_target.ready.contains("pcre2"),
            "receipt for another target must not count as ready"
        );
        assert!(cross_target.lock_fresh);

        std::fs::write(&receipt_path, &valid_receipt).unwrap();
        std::fs::remove_dir_all(&artifact).unwrap();
        let missing = declared_packages_in_cache(&source, target, &cache_root)
            .unwrap()
            .expect("manifest present");
        assert!(!missing.ready.contains("pcre2"), "missing artifact is not ready");
        let mut findings = vec![crate::scanner::Finding {
            tier: crate::scanner::Tier::Package,
            site: None,
            symbol: "pcre2".to_string(),
            message: "pcre2 requires the managed package(s): pcre2".to_string(),
            remediation: crate::scanner::Remediation::Package {
                packages: vec!["pcre2"],
                flag: None,
            },
            vendor_only: false,
        }];
        crate::scanner::filter_declared_packages_for_test(
            &mut findings,
            &missing,
            target.as_str(),
            "main.php",
        );
        assert!(
            findings.iter().any(|finding| finding.message.contains("--locked")),
            "missing artifact must keep the --locked remediation: {findings:?}"
        );

        std::fs::write(root.join("elephc.lock"), "schema = 1\n").unwrap();
        let stale = declared_packages_in_cache(&source, target, &cache_root)
            .unwrap()
            .expect("manifest present");
        assert!(!stale.lock_fresh, "truncated lock must be stale");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A declared package with a missing transitive dependency names the failing package,
    /// not just the top-level declaration whose closure could not be verified.
    #[test]
    fn declared_packages_names_missing_transitive_package() {
        use super::toolchain::ToolchainProvider;

        let root = std::env::temp_dir().join(format!(
            "elephc-native-declared-transitive-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let manifest_text =
            "[native]\nschema = 1\n[native.dependencies]\nlibmagic = \"5.46\"\npcre2 = \"10.47\"\n";
        std::fs::write(root.join("elephc.toml"), manifest_text).unwrap();
        let manifest = super::manifest::ManifestDocument::parse(manifest_text).unwrap();
        let lock_text = super::lockfile::NativeLock::from_manifest(&manifest)
            .unwrap()
            .render()
            .unwrap();
        std::fs::write(root.join("elephc.lock"), &lock_text).unwrap();
        let cache_root = root.join("cache");
        let cache = super::cache::CacheLayout::from_values(
            &root,
            Some(cache_root.as_os_str()),
            None,
            None,
        )
        .unwrap();
        let source = root.join("main.php");
        let target = crate::codegen::platform::Target::detect_host();
        let toolchain = super::toolchain::SystemToolchains
            .resolve(target)
            .expect("host toolchain");
        fabricate_artifact(&cache, "libmagic", &toolchain, target);

        let declared = declared_packages_in_cache(&source, target, &cache_root)
            .unwrap()
            .expect("manifest present");
        assert!(
            !declared.ready.contains("libmagic"),
            "libmagic closure is incomplete without its pcre2 artifact"
        );
        assert_eq!(
            declared.failed_packages.get("libmagic").map(String::as_str),
            Some("pcre2"),
            "missing transitive artifact must be attributed to pcre2"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
