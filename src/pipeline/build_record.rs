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
use std::path::Path;

use crate::attestation::input_hash::Snapshot;
use crate::attestation::record::{
    self, BuildOption, BuildRecord, CompilerInfo, Coverage, InputFile, LinkedComponent,
    RecordDraft, RECORD_SCHEMA, SOURCE_ROOT_LABEL,
};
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
        coverage: Coverage {
            sources: "read-time".to_string(),
            config: "read-time".to_string(),
            native_archives: "names-only".to_string(),
            host_toolchain: "not-covered".to_string(),
            compiler: "self-asserted".to_string(),
        },
    };
    Ok(RecordDraft {
        record,
        snapshot: inputs.snapshot,
    })
}
