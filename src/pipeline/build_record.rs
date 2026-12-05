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

use sha2::{Digest, Sha256, Sha384};

use crate::attestation::input_hash::{Input, Snapshot};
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
    pub(super) compiler_sha384: Option<String>,
    pub(super) target: &'a str,
    pub(super) emit: &'a str,
    pub(super) php_version: &'a str,
    pub(super) options: Vec<BuildOption>,
}

/// Builds the record draft, failing on any missing or out-of-root input.
pub(super) fn build(inputs: RecordInputs<'_>) -> Result<RecordDraft, String> {
    let mut snapshot = inputs.snapshot;
    // The manifest names the files compiled into the artifact. Every one of
    // them must have a read-time hash; the snapshot may also hold sources that
    // were read for Composer's classmap without being compiled, and those are
    // part of the input set too.
    for entry in inputs.manifest {
        let canonical = fs::canonicalize(&entry.path).map_err(|error| {
            format!(
                "cannot canonicalize compiled source '{}': {error}",
                entry.path
            )
        })?;
        let key = canonical.to_string_lossy().into_owned();
        if !snapshot.sources.contains_key(&key) {
            return Err(format!(
                "compiled source '{}' has no read-time hash; refusing to emit an incomplete record",
                entry.path
            ));
        }
    }
    let mut sources = snapshot
        .sources
        .values()
        .map(|input| {
            Ok(InputFile {
                path: record::relative_input_path(Path::new(&input.path), inputs.source_root)?,
                sha256: input.sha256.clone(),
                sha384: Some(input.sha384.clone()),
                size: input.size,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    sources.sort_by(|left, right| left.path.cmp(&right.path));
    sources.dedup_by(|left, right| left.path == right.path);

    let mut config = Vec::with_capacity(snapshot.config.len() + 1);
    for input in snapshot.config.values() {
        config.push(InputFile {
            path: record::relative_input_path(Path::new(&input.path), inputs.source_root)?,
            sha256: input.sha256.clone(),
            sha384: Some(input.sha384.clone()),
            size: input.size,
        });
    }
    // A direct pipeline caller may not have gone through `project_ini`, so the
    // manifest may not be in the read-time snapshot. Include it explicitly and
    // add it to the snapshot so emission re-hashes it like every other input.
    // If the build already read a manifest (possibly a nearer one before the
    // root was widened), never add a different root manifest that influenced
    // nothing.
    let has_manifest = snapshot.config.keys().any(|path| {
        Path::new(path).file_name().and_then(|name| name.to_str()) == Some("elephc.toml")
    });
    let mut config_backfilled = false;
    let project_manifest = inputs.source_root.join("elephc.toml");
    if !has_manifest && project_manifest.is_file() {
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
            let sha256 = record::sha256_hex(&bytes);
            let sha384 = record::sha384_hex(&bytes);
            let size = bytes.len() as u64;
            snapshot.config.insert(
                canonical.to_string_lossy().into_owned(),
                Input {
                    path: canonical.to_string_lossy().into_owned(),
                    sha256: sha256.clone(),
                    sha384: sha384.clone(),
                    size,
                },
            );
            config.push(InputFile {
                path: relative,
                sha256,
                sha384: Some(sha384),
                size,
            });
            config_backfilled = true;
        }
    }
    config.sort_by(|left, right| left.path.cmp(&right.path));
    config.dedup_by(|left, right| left.path == right.path);
    let config_coverage = if config_backfilled {
        "read-time+backfill"
    } else {
        "read-time"
    };

    let entry = record::relative_input_path(Path::new(inputs.filename), inputs.source_root)?;
    if !sources.iter().any(|source| source.path == entry) {
        return Err(format!(
            "entry file '{entry}' is missing from the compiled source manifest"
        ));
    }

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
            sha384: inputs.compiler_sha384,
        },
        target: inputs.target.to_string(),
        emit: inputs.emit.to_string(),
        php_version: inputs.php_version.to_string(),
        options: inputs.options,
        linked: Vec::new(),
        runtime: None,
        coverage: Coverage {
            sources: "read-time".to_string(),
            config: config_coverage.to_string(),
            digests: Some("sha256+sha384".to_string()),
            native_archives: "names-only".to_string(),
            user_archives: None,
            host_toolchain: "not-covered".to_string(),
            compiler: "self-asserted".to_string(),
            runtime: String::new(),
        },
    };
    Ok(RecordDraft { record, snapshot })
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
            let (sha256, sha384, size) = digest_archives(&package.archives)?;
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
                sha384: Some(sha384),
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
                sha384: Some(record::sha384_hex(&bytes)),
                size: Some(bytes.len() as u64),
            });
        }
    }
    linked.sort_by(|left, right| {
        (
            left.kind.as_deref(),
            left.name.as_str(),
            left.sha256.as_deref(),
            left.sha384.as_deref(),
        )
            .cmp(&(
                right.kind.as_deref(),
                right.name.as_str(),
                right.sha256.as_deref(),
                right.sha384.as_deref(),
            ))
    });
    linked.dedup_by(|left, right| {
        left.kind == right.kind
            && left.name == right.name
            && left.sha256 == right.sha256
            && left.sha384 == right.sha384
    });
    draft.record.linked = linked;
    draft.record.schema = RECORD_SCHEMA.to_string();
    draft.record.coverage.native_archives = if include_linked {
        "hashes".to_string()
    } else {
        "not-included".to_string()
    };
    draft.record.coverage.user_archives = Some(
        if include_linked {
            "not-covered"
        } else {
            "not-included"
        }
        .to_string(),
    );
    draft.record.coverage.runtime = "hash".to_string();

    let runtime = fs::read(runtime_path).map_err(|error| {
        format!(
            "cannot read runtime object '{}': {error}",
            runtime_path.display()
        )
    })?;
    draft.record.runtime = Some(RuntimeInfo {
        sha256: record::sha256_hex(&runtime),
        sha384: Some(record::sha384_hex(&runtime)),
        size: runtime.len() as u64,
    });
    Ok(())
}

/// Hashes ordered archives as one stream and returns SHA-256, SHA-384 and size.
fn digest_archives(archives: &[PathBuf]) -> Result<(String, String, u64), String> {
    let mut sha256 = Sha256::new();
    let mut sha384 = Sha384::new();
    let mut size = 0u64;
    for archive in archives {
        let bytes = fs::read(archive).map_err(|error| {
            format!("cannot read native archive '{}': {error}", archive.display())
        })?;
        // Length-frame each archive so `[a, b]` cannot collide with a single
        // archive containing the concatenation `a || b`.
        let length = (bytes.len() as u64).to_le_bytes();
        sha256.update(length);
        sha256.update(&bytes);
        sha384.update(length);
        sha384.update(&bytes);
        size += bytes.len() as u64;
    }
    Ok((
        hex_digest(&sha256.finalize()),
        hex_digest(&sha384.finalize()),
        size,
    ))
}

/// Formats one digest as lowercase hexadecimal.
fn hex_digest(digest: &[u8]) -> String {
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    text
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
    use crate::attestation::record::{BuildRecord, CompilerInfo, Coverage, RuntimeInfo};
    use crate::opcache_prelude::ScriptEntry;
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
                sha384: None,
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
                digests: Some("sha256+sha384".to_string()),
                native_archives: "names-only".to_string(),
                user_archives: None,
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
        let (archive_hash, archive_sha384, archive_size) =
            digest_archives(std::slice::from_ref(&archive)).expect("digest archive");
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
        assert_eq!(linked.sha256.as_deref(), Some(archive_hash.as_str()));
        assert_eq!(linked.sha384.as_deref(), Some(archive_sha384.as_str()));
        assert_eq!(linked.size, Some(archive_size));
        assert_eq!(
            draft.record.runtime,
            Some(RuntimeInfo {
                sha256: record::sha256_hex(b"runtime bytes"),
                sha384: Some(record::sha384_hex(b"runtime bytes")),
                size: 13,
            })
        );
        assert_eq!(
            draft.record.coverage.user_archives.as_deref(),
            Some("not-covered")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies archive digests distinguish `[a, b]` from the concatenation `a || b`.
    #[test]
    fn archive_digest_is_unambiguous() {
        let dir = scratch("digest");
        let first = dir.join("first.a");
        let second = dir.join("second.a");
        let combined = dir.join("combined.a");
        fs::write(&first, b"ab").expect("write first archive");
        fs::write(&second, b"c").expect("write second archive");
        fs::write(&combined, b"abc").expect("write combined archive");

        let split = digest_archives(&[first, second]).expect("digest split archives");
        let joined = digest_archives(&[combined]).expect("digest combined archive");
        assert_ne!(
            split.0, joined.0,
            "archive boundaries must be part of the SHA-256 digest"
        );
        assert_ne!(
            split.1, joined.1,
            "archive boundaries must be part of the SHA-384 digest"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Verifies a widened root does not backfill an unrelated root manifest.
    #[test]
    fn widened_root_does_not_add_a_manifest_the_build_did_not_read() {
        let dir = scratch("manifest");
        let root = fs::canonicalize(&dir).expect("canonical root");
        let nested = root.join("sub");
        fs::create_dir_all(&nested).expect("create nested project");
        fs::write(root.join("elephc.toml"), "# unrelated\n").expect("write root manifest");
        let manifest = nested.join("elephc.toml");
        fs::write(&manifest, "# read by the build\n").expect("write nested manifest");
        let main = nested.join("main.php");
        fs::write(&main, "<?php echo 1;").expect("write main");
        let main_text = main.to_string_lossy().into_owned();
        let manifest_text = manifest.to_string_lossy().into_owned();
        let mut snapshot = Snapshot::default();
        snapshot.sources.insert(
            main_text.clone(),
            Input {
                path: main_text.clone(),
                sha256: record::sha256_hex(b"<?php echo 1;"),
                sha384: record::sha384_hex(b"<?php echo 1;"),
                size: 13,
            },
        );
        snapshot.config.insert(
            manifest_text.clone(),
            Input {
                path: manifest_text,
                sha256: record::sha256_hex(b"# read by the build\n"),
                sha384: record::sha384_hex(b"# read by the build\n"),
                size: 20,
            },
        );
        let entries = vec![ScriptEntry {
            path: main_text.clone(),
            timestamp: 0,
            memory_consumption: 0,
        }];
        let draft = build(RecordInputs {
            filename: &main_text,
            source_root: &root,
            manifest: &entries,
            snapshot,
            compiler_build_id: None,
            compiler_sha256: None,
            compiler_sha384: None,
            target: "macos-aarch64",
            emit: "executable",
            php_version: "8.5",
            options: Vec::new(),
        })
        .expect("build record");
        let config_paths = draft
            .record
            .config
            .iter()
            .map(|input| input.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(config_paths, vec!["sub/elephc.toml"]);
        assert_eq!(draft.record.coverage.config, "read-time");
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies read-time sources outside the manifest are still recorded.
    #[test]
    fn read_sources_outside_the_manifest_are_recorded() {
        let dir = scratch("sources");
        let root = fs::canonicalize(&dir).expect("canonical root");
        let main = root.join("main.php");
        let extra = root.join("extra.php");
        fs::write(&main, "<?php echo 1;").expect("write main");
        fs::write(&extra, "<?php class Extra {}").expect("write extra");
        let main_text = main.to_string_lossy().into_owned();
        let extra_text = extra.to_string_lossy().into_owned();
        let mut snapshot = Snapshot::default();
        snapshot.sources.insert(
            main_text.clone(),
            Input {
                path: main_text.clone(),
                sha256: record::sha256_hex(b"<?php echo 1;"),
                sha384: record::sha384_hex(b"<?php echo 1;"),
                size: 13,
            },
        );
        snapshot.sources.insert(
            extra_text.clone(),
            Input {
                path: extra_text,
                sha256: record::sha256_hex(b"<?php class Extra {}"),
                sha384: record::sha384_hex(b"<?php class Extra {}"),
                size: 20,
            },
        );
        let manifest = vec![ScriptEntry {
            path: main_text.clone(),
            timestamp: 0,
            memory_consumption: 0,
        }];
        let draft = build(RecordInputs {
            filename: &main_text,
            source_root: &root,
            manifest: &manifest,
            snapshot,
            compiler_build_id: None,
            compiler_sha256: None,
            compiler_sha384: None,
            target: "macos-aarch64",
            emit: "executable",
            php_version: "8.5",
            options: Vec::new(),
        })
        .expect("build record");
        let paths = draft
            .record
            .sources
            .iter()
            .map(|source| source.path.as_str())
            .collect::<Vec<_>>();
        assert_eq!(paths, vec!["extra.php", "main.php"]);
        let _ = fs::remove_dir_all(&dir);
    }
}
