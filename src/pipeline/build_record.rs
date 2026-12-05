//! Purpose:
//! Assembles the canonical build record from the finalized OPcache source
//! manifest, the read-time input snapshot, and the effective build options.
//!
//! Called from:
//! - `crate::pipeline::compile_config()` when `--emit-record` is requested.
//!
//! Key details:
//! - Every manifest source must have a read-time hash; a missing one fails the
//!   record instead of omitting it silently.
//! - Paths are relative to the canonical source root and contain no absolute
//!   component or `..`.
//! - The record has no artifact hash and no timestamp.

use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::attestation::input_hash::Snapshot;
use crate::attestation::record::{
    self, BuildOption, BuildRecord, CompilerInfo, Coverage, InputFile, LinkedComponent,
    RecordDraft, RuntimeInfo, RECORD_SCHEMA, SOURCE_ROOT_LABEL,
};
use crate::native_deps::ResolvedNativePackage;
use crate::opcache_prelude::ScriptEntry;

/// Everything the pipeline knows that the record needs.
pub(super) struct RecordInputs<'a> {
    pub(super) filename: &'a str,
    pub(super) source_root: &'a Path,
    pub(super) manifest: &'a [ScriptEntry],
    pub(super) snapshot: Snapshot,
    pub(super) compiler_build_id: Option<String>,
    pub(super) compiler_sha256: Option<String>,
    pub(super) target: &'a str,
    pub(super) emit: &'a str,
    pub(super) php_version: &'a str,
    pub(super) options: Vec<BuildOption>,
    pub(super) linked: Vec<LinkedComponent>,
}

/// Builds the record draft, failing on any missing or out-of-root input.
pub(super) fn build(inputs: RecordInputs<'_>) -> Result<RecordDraft, String> {
    let mut sources = Vec::with_capacity(inputs.manifest.len());
    for entry in inputs.manifest {
        let input = inputs.snapshot.sources.get(&entry.path).ok_or_else(|| {
            format!(
                "compiled source '{}' has no read-time hash; refusing to emit an incomplete record",
                entry.path
            )
        })?;
        sources.push(InputFile {
            path: record::relative_input_path(Path::new(&entry.path), inputs.source_root)?,
            sha256: input.sha256.clone(),
            size: input.size,
        });
    }
    sources.sort_by(|left, right| left.path.cmp(&right.path));
    sources.dedup_by(|left, right| left.path == right.path);

    let mut config = Vec::with_capacity(inputs.snapshot.config.len() + 1);
    for input in inputs.snapshot.config.values() {
        config.push(InputFile {
            path: record::relative_input_path(Path::new(&input.path), inputs.source_root)?,
            sha256: input.sha256.clone(),
            size: input.size,
        });
    }
    // A direct pipeline caller may not have gone through `project_ini`, so the
    // manifest may not be in the read-time snapshot. Include it explicitly.
    let project_manifest = inputs.source_root.join("elephc.toml");
    if project_manifest.is_file() {
        let canonical = fs::canonicalize(&project_manifest).map_err(|error| {
            format!(
                "cannot canonicalize '{}': {error}",
                project_manifest.display()
            )
        })?;
        let relative = record::relative_input_path(&canonical, inputs.source_root)?;
        if !config.iter().any(|file| file.path == relative) {
            let bytes = fs::read(&canonical).map_err(|error| {
                format!("cannot read '{}': {error}", canonical.display())
            })?;
            config.push(InputFile {
                path: relative,
                sha256: record::sha256_hex(&bytes),
                size: bytes.len() as u64,
            });
        }
    }
    config.sort_by(|left, right| left.path.cmp(&right.path));
    config.dedup_by(|left, right| left.path == right.path);

    let entry = record::relative_input_path(Path::new(inputs.filename), inputs.source_root)?;
    if !sources.iter().any(|source| source.path == entry) {
        return Err(format!(
            "entry file '{entry}' is missing from the compiled source manifest"
        ));
    }

    let mut linked = inputs.linked;
    linked.sort_by(|left, right| left.name.cmp(&right.name));
    linked.dedup_by(|left, right| left.name == right.name);

    let record = BuildRecord {
        schema: RECORD_SCHEMA.to_string(),
        source_root: SOURCE_ROOT_LABEL.to_string(),
        entry,
        sources,
        config,
        compiler: CompilerInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            build_id: inputs.compiler_build_id,
            sha256: inputs.compiler_sha256,
        },
        target: inputs.target.to_string(),
        emit: inputs.emit.to_string(),
        php_version: inputs.php_version.to_string(),
        options: inputs.options,
        linked,
        runtime: None,
        coverage: Coverage {
            sources: "read-time".to_string(),
            config: "read-time".to_string(),
            native_archives: "names-only".to_string(),
            host_toolchain: "not-covered".to_string(),
            compiler: "self-asserted".to_string(),
            runtime: String::new(),
        },
    };
    Ok(RecordDraft {
        record,
        snapshot: inputs.snapshot,
    })
}

/// Adds the resolved runtime, native and bridge digests to a record draft.
///
/// Runs after the link plan has resolved exact archives and before the record
/// is written. Native packages are identified by package name and catalog
/// version; bridges by name and archive digest. User/extern archives are left
/// out unless they are actual managed or bridge inputs.
pub(super) fn enrich_dependencies(
    draft: &mut RecordDraft,
    native: &[ResolvedNativePackage],
    bridge_inputs: &[(PathBuf, Option<String>)],
    runtime_path: &Path,
    include_linked: bool,
) -> Result<(), String> {
    let mut linked = Vec::new();
    if include_linked {
        for package in native {
            let (sha256, size) = digest_archives(&package.archives)?;
            linked.push(LinkedComponent {
                name: package.package.clone(),
                kind: Some(
                    if package.package.starts_with("extension:") {
                        "extension"
                    } else {
                        "native"
                    }
                    .to_string(),
                ),
                version: package.version.clone(),
                sha256: Some(sha256),
                size: Some(size),
            });
        }
        for (path, bridge) in bridge_inputs {
            let Some(name) = bridge else {
                continue;
            };
            let bytes = fs::read(path).map_err(|error| {
                format!("cannot read bridge archive '{}': {error}", path.display())
            })?;
            linked.push(LinkedComponent {
                name: name.clone(),
                kind: Some("bridge".to_string()),
                version: None,
                sha256: Some(record::sha256_hex(&bytes)),
                size: Some(bytes.len() as u64),
            });
        }
    }
    linked.sort_by(|left, right| {
        (left.kind.as_deref(), left.name.as_str(), left.sha256.as_deref()).cmp(&(
            right.kind.as_deref(),
            right.name.as_str(),
            right.sha256.as_deref(),
        ))
    });
    linked.dedup_by(|left, right| {
        left.kind == right.kind && left.name == right.name && left.sha256 == right.sha256
    });
    draft.record.linked = linked;
    draft.record.schema = RECORD_SCHEMA.to_string();
    draft.record.coverage.native_archives = if include_linked {
        "hashes".to_string()
    } else {
        "not-included".to_string()
    };
    draft.record.coverage.runtime = "hash".to_string();

    let runtime = fs::read(runtime_path).map_err(|error| {
        format!(
            "cannot read runtime object '{}': {error}",
            runtime_path.display()
        )
    })?;
    draft.record.runtime = Some(RuntimeInfo {
        sha256: record::sha256_hex(&runtime),
        size: runtime.len() as u64,
    });
    Ok(())
}

/// Hashes ordered archives as one stream and returns their total size.
fn digest_archives(archives: &[PathBuf]) -> Result<(String, u64), String> {
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    for archive in archives {
        let bytes = fs::read(archive).map_err(|error| {
            format!("cannot read native archive '{}': {error}", archive.display())
        })?;
        hasher.update(&bytes);
        size += bytes.len() as u64;
    }
    let digest = hasher.finalize();
    let mut text = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    Ok((text, size))
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the P1 dependency enrichment: native versions, archive digests and
    //! the runtime object hash.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Fixtures use process-unique scratch directories and synthetic archives.

    use super::*;
    use crate::attestation::input_hash::Snapshot;
    use crate::attestation::record::{BuildRecord, CompilerInfo, Coverage, RuntimeInfo};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Returns a process-unique scratch directory.
    fn scratch(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_deps_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Builds a minimal record whose dependency fields the enrichment replaces.
    fn empty_record() -> BuildRecord {
        BuildRecord {
            schema: RECORD_SCHEMA.to_string(),
            source_root: SOURCE_ROOT_LABEL.to_string(),
            entry: "main.php".to_string(),
            sources: Vec::new(),
            config: Vec::new(),
            compiler: CompilerInfo {
                version: "test".to_string(),
                build_id: None,
                sha256: None,
            },
            target: "macos-aarch64".to_string(),
            emit: "executable".to_string(),
            php_version: "8.5".to_string(),
            options: Vec::new(),
            linked: Vec::new(),
            runtime: None,
            coverage: Coverage {
                sources: "read-time".to_string(),
                config: "read-time".to_string(),
                native_archives: "names-only".to_string(),
                host_toolchain: "not-covered".to_string(),
                compiler: "self-asserted".to_string(),
                runtime: String::new(),
            },
        }
    }

    /// Verifies native packages record their catalog version and archive digest.
    #[test]
    fn native_dependency_hash_and_version_are_recorded() {
        let dir = scratch("native");
        let archive = dir.join("libdemo.a");
        fs::write(&archive, b"static archive bytes").expect("write archive");
        let runtime = dir.join("runtime.o");
        fs::write(&runtime, b"runtime bytes").expect("write runtime");
        let package = ResolvedNativePackage {
            package: "demo".to_string(),
            version: Some("1.2.3".to_string()),
            artifact_root: dir.clone(),
            archives: vec![archive],
            system_libraries: Vec::new(),
            library_paths: Vec::new(),
            frameworks: Vec::new(),
        };
        let mut draft = RecordDraft {
            record: empty_record(),
            snapshot: Snapshot::default(),
        };
        enrich_dependencies(&mut draft, &[package], &[], &runtime, true).expect("enrich");
        assert_eq!(draft.record.schema, RECORD_SCHEMA);
        let linked = draft.record.linked.first().expect("linked entry");
        assert_eq!(linked.name, "demo");
        assert_eq!(linked.kind.as_deref(), Some("native"));
        assert_eq!(linked.version.as_deref(), Some("1.2.3"));
        let archive_hash = record::sha256_hex(b"static archive bytes");
        assert_eq!(linked.sha256.as_deref(), Some(archive_hash.as_str()));
        assert_eq!(linked.size, Some(20));
        assert_eq!(
            draft.record.runtime,
            Some(RuntimeInfo {
                sha256: record::sha256_hex(b"runtime bytes"),
                size: 13,
            })
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
