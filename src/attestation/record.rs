//! Purpose:
//! Defines the canonical build record, its input files, compiler identity, options,
//! and the path helpers shared by `build --emit-record`, `attest sign`, and
//! `attest verify`.
//!
//! Called from:
//! - `crate::pipeline` when emitting a record.
//! - `crate::attestation::attest` and `crate::attestation::verify`.
//!
//! Key details:
//! - The canonical bytes are compact `serde_json::to_vec` of the typed structs,
//!   with fixed field order, no maps and no trailing newline.
//! - A record contains no artifact digest and no timestamp; the attestation
//!   supplies both.
//! - Relative paths only: absolute paths and `..` are rejected on both sides.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256, Sha384};

use crate::cli::CliConfig;
use crate::codegen::Emit;

use super::input_hash::Snapshot;

/// Versioned record schema emitted by `build --emit-record`.
pub(crate) const RECORD_SCHEMA: &str = "elephc.build-record/v3";
/// The dependency-provenance schema, still accepted and canonical.
pub(crate) const RECORD_SCHEMA_V2: &str = "elephc.build-record/v2";
/// The first record schema, still accepted and canonical.
pub(crate) const RECORD_SCHEMA_V1: &str = "elephc.build-record/v1";
/// The logical root recorded in every record; paths are relative to it.
pub(crate) const SOURCE_ROOT_LABEL: &str = ".";
/// Sidecar suffix for the unsigned record.
pub(crate) const RECORD_SUFFIX: &str = "build.json";
/// Sidecar suffix for the signed DSSE envelope.
pub(crate) const ATTESTATION_SUFFIX: &str = "attest.json";

/// One source or config input, identified by its relative path and content hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InputFile {
    pub(crate) path: String,
    pub(crate) sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sha384: Option<String>,
    pub(crate) size: u64,
}

/// The compiler that produced the record.
///
/// `build_id` is the build label (`ELEPHC_BUILD_ID`, else the short git commit
/// of the tree containing the entry), not necessarily the compiler's own
/// repository commit; `sha256` identifies the exact compiler executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompilerInfo {
    pub(crate) version: String,
    pub(crate) build_id: Option<String>,
    pub(crate) sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sha384: Option<String>,
}

/// One informative build option, sorted by key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BuildOption {
    pub(crate) key: String,
    pub(crate) value: String,
}

/// One linked bridge/native component. The P1 fields are optional so v1
/// records remain canonical and verifiable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LinkedComponent {
    pub(crate) name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<String>,
    pub(crate) version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sha384: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<u64>,
}

/// The runtime object linked into the artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RuntimeInfo {
    pub(crate) sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sha384: Option<String>,
    pub(crate) size: u64,
}

/// Explicit statement of what the record covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Coverage {
    pub(crate) sources: String,
    pub(crate) config: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) digests: Option<String>,
    pub(crate) native_archives: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) user_archives: Option<String>,
    pub(crate) host_toolchain: String,
    pub(crate) compiler: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) runtime: String,
}

/// The deterministic, unsigned build record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BuildRecord {
    pub(crate) schema: String,
    pub(crate) source_root: String,
    pub(crate) entry: String,
    pub(crate) sources: Vec<InputFile>,
    pub(crate) config: Vec<InputFile>,
    pub(crate) compiler: CompilerInfo,
    pub(crate) target: String,
    pub(crate) emit: String,
    pub(crate) php_version: String,
    pub(crate) options: Vec<BuildOption>,
    pub(crate) linked: Vec<LinkedComponent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) runtime: Option<RuntimeInfo>,
    pub(crate) coverage: Coverage,
}

/// A record plus the absolute inputs needed to re-hash it at emission.
pub(crate) struct RecordDraft {
    pub(crate) record: BuildRecord,
    pub(crate) snapshot: Snapshot,
}

impl BuildRecord {
    /// Serializes the record to its canonical compact bytes.
    pub(crate) fn canonical_bytes(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(self).map_err(|error| format!("cannot serialize build record: {error}"))
    }

    /// Parses a record and rejects any bytes that are not its canonical form.
    pub(crate) fn parse_canonical(bytes: &[u8]) -> Result<Self, String> {
        let record: Self = serde_json::from_slice(bytes)
            .map_err(|error| format!("invalid build record JSON: {error}"))?;
        if !schema_is_supported(&record.schema) {
            return Err(format!(
                "unsupported build record schema '{}'; expected '{RECORD_SCHEMA_V1}', '{RECORD_SCHEMA_V2}' or '{RECORD_SCHEMA}'",
                record.schema
            ));
        }
        if record.source_root != SOURCE_ROOT_LABEL {
            return Err(format!(
                "invalid build record source_root '{}'; expected '{SOURCE_ROOT_LABEL}'",
                record.source_root
            ));
        }
        validate_relative_path(&record.entry)?;
        if record.sources.is_empty() {
            return Err("build record has no source files".to_string());
        }
        for file in record.sources.iter().chain(record.config.iter()) {
            validate_relative_path(&file.path)?;
        }
        if record.schema == RECORD_SCHEMA {
            validate_v3_digests(&record)?;
        }
        let canonical = record.canonical_bytes()?;
        if canonical != bytes {
            return Err(
                "build record is not canonical; regenerate it with `build --emit-record`"
                    .to_string(),
            );
        }
        Ok(record)
    }
}

/// Returns whether one record schema is accepted by the current verifier.
pub(crate) fn schema_is_supported(schema: &str) -> bool {
    matches!(schema, RECORD_SCHEMA_V1 | RECORD_SCHEMA_V2 | RECORD_SCHEMA)
}

/// Requires both digests for every v3 input and linked component.
fn validate_v3_digests(record: &BuildRecord) -> Result<(), String> {
    for file in record.sources.iter().chain(record.config.iter()) {
        if !is_lower_hex(&file.sha256, 64)
            || file
                .sha384
                .as_deref()
                .is_none_or(|hash| !is_lower_hex(hash, 96))
        {
            return Err(format!(
                "v3 build record input '{}' has an invalid SHA-256/SHA-384 digest",
                file.path
            ));
        }
    }
    for component in &record.linked {
        let valid = !component.name.is_empty()
            && component.kind.as_deref().is_some_and(|kind| !kind.is_empty())
            && component.size.is_some()
            && component
                .sha256
                .as_deref()
                .is_some_and(|hash| is_lower_hex(hash, 64))
            && component
                .sha384
                .as_deref()
                .is_some_and(|hash| is_lower_hex(hash, 96));
        if !valid {
            return Err(format!(
                "v3 build record component '{}' has incomplete provenance",
                component.name
            ));
        }
    }
    let Some(runtime) = &record.runtime else {
        return Err("v3 build record has no runtime digest".to_string());
    };
    if !is_lower_hex(&runtime.sha256, 64)
        || runtime
            .sha384
            .as_deref()
            .is_none_or(|hash| !is_lower_hex(hash, 96))
    {
        return Err("v3 build record runtime has an invalid SHA-256/SHA-384 digest".to_string());
    }
    match (&record.compiler.sha256, &record.compiler.sha384) {
        (None, None) => {}
        (Some(sha256), Some(sha384))
            if is_lower_hex(sha256, 64) && is_lower_hex(sha384, 96) => {}
        _ => {
            return Err(
                "v3 build record compiler must carry a valid SHA-256/SHA-384 digest pair"
                    .to_string(),
            );
        }
    }
    if record.coverage.digests.as_deref() != Some("sha256+sha384") {
        return Err("v3 build record coverage.digests must be 'sha256+sha384'".to_string());
    }
    Ok(())
}

/// Returns whether `value` is lowercase hexadecimal of exactly `length` chars.
fn is_lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Returns the canonical record path for a binary path.
///
/// The suffix is appended rather than replacing the last extension: `app` and
/// `app.bin` are distinct binaries and must not share one sidecar path.
pub(crate) fn record_path(bin: &Path) -> PathBuf {
    path_with_appended_suffix(bin, RECORD_SUFFIX)
}

/// Returns the default attestation path for a binary path.
pub(crate) fn attestation_path(bin: &Path) -> PathBuf {
    path_with_appended_suffix(bin, ATTESTATION_SUFFIX)
}

/// Appends one sidecar suffix to the full file name of `path`.
fn path_with_appended_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

/// Hashes bytes as lowercase hexadecimal SHA-256.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex_digest(Sha256::digest(bytes).as_slice())
}

/// Hashes bytes as lowercase hexadecimal SHA-384.
pub(crate) fn sha384_hex(bytes: &[u8]) -> String {
    hex_digest(Sha384::digest(bytes).as_slice())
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

/// Reads the running compiler executable once and returns both digests.
pub(crate) fn compiler_digests() -> (Option<String>, Option<String>) {
    let Some(bytes) = std::env::current_exe()
        .ok()
        .and_then(|path| fs::read(path).ok())
    else {
        return (None, None);
    };
    (Some(sha256_hex(&bytes)), Some(sha384_hex(&bytes)))
}

/// Returns the attestation timestamp: `SOURCE_DATE_EPOCH` when valid, else now.
pub(crate) fn created_at_unix() -> u64 {
    std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        })
}

/// Resolves the base source root from the entry and an optional override.
///
/// An explicit override wins. Otherwise the root is the higher of the nearest
/// `elephc.toml` and `composer.json` ancestors, so a typical Composer project
/// with an entry under `src/` keeps its root `composer.json` inside the record.
/// With neither file, the entry file's directory is used. The result is
/// canonicalized so `/tmp` and `/private/tmp` cannot disagree. Use
/// [`source_root_for_snapshot`] to widen a default root over ancestor config
/// inputs the build actually read.
pub(crate) fn source_root_for(entry: &Path, override_root: Option<&Path>) -> Result<PathBuf, String> {
    let root = match override_root {
        Some(root) => root.to_path_buf(),
        None => project_root(entry).unwrap_or_else(|| {
            entry
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_path_buf()
        }),
    };
    fs::canonicalize(&root).map_err(|error| {
        format!(
            "cannot canonicalize source root '{}': {error}",
            root.display()
        )
    })
}

/// Resolves the source root and widens it to contain every config input read.
///
/// The nearest `elephc.toml`/`composer.json` ancestor can sit below a
/// `.php-version` or another `composer.json` the build actually read. The
/// explicit override is authoritative and is never widened; a default root is
/// raised to the common ancestor of those config inputs.
pub(crate) fn source_root_for_snapshot(
    entry: &Path,
    override_root: Option<&Path>,
    config_paths: &[String],
) -> Result<PathBuf, String> {
    let root = source_root_for(entry, override_root)?;
    if override_root.is_some() {
        return Ok(root);
    }
    let original = root.clone();
    let mut root = root;
    for path in config_paths {
        let path = Path::new(path);
        while !path.starts_with(&root) {
            if !root.pop() {
                break;
            }
        }
    }
    if root != original && root.parent().is_none() {
        return Err(
            "project config inputs span unrelated directories; rerun with --source-root <root \
             containing every source and config input the build reads>"
                .to_string(),
        );
    }
    Ok(root)
}

/// Returns the higher of the nearest `elephc.toml` and `composer.json` ancestors.
fn project_root(entry: &Path) -> Option<PathBuf> {
    let parent = entry
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let start = fs::canonicalize(parent).ok()?;
    let elephc = nearest_ancestor(&start, "elephc.toml");
    let composer = nearest_ancestor(&start, "composer.json");
    match (elephc, composer) {
        (Some(elephc), Some(composer)) => Some(
            if elephc.components().count() <= composer.components().count() {
                elephc
            } else {
                composer
            },
        ),
        (Some(root), None) | (None, Some(root)) => Some(root),
        (None, None) => None,
    }
}

/// Returns the nearest ancestor directory containing `file`.
fn nearest_ancestor(start: &Path, file: &str) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|directory| directory.join(file).is_file())
        .map(Path::to_path_buf)
}

/// Converts an absolute input path to a validated path relative to `root`.
pub(crate) fn relative_input_path(path: &Path, root: &Path) -> Result<String, String> {
    let path = fs::canonicalize(path)
        .map_err(|error| format!("cannot canonicalize '{}': {error}", path.display()))?;
    let root = fs::canonicalize(root)
        .map_err(|error| format!("cannot canonicalize '{}': {error}", root.display()))?;
    let relative = path.strip_prefix(&root).map_err(|_| {
        format!(
            "'{}' is outside the source root '{}'; rerun with --source-root <root containing \
             every source and config input the build reads>",
            path.display(),
            root.display()
        )
    })?;
    let text = if cfg!(windows) {
        relative.to_string_lossy().replace('\\', "/")
    } else {
        relative.to_string_lossy().into_owned()
    };
    validate_relative_path(&text)?;
    Ok(text)
}

/// Rejects an absolute path, `.`/`..` components, and non-normal components.
pub(crate) fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("empty input path in build record".to_string());
    }
    let candidate = Path::new(path);
    if candidate.is_absolute() {
        return Err(format!(
            "absolute input path '{path}' is not allowed in a build record"
        ));
    }
    for component in candidate.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir | Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "input path '{path}' must be a normalized relative path without '.' or '..'"
                ));
            }
        }
    }
    Ok(())
}

/// Returns whether two paths name the same output destination.
///
/// Existing paths are canonicalized; for a not-yet-created file, the parent is
/// canonicalized so `app` and `./app` (or a symlinked directory) still compare
/// equal. A lexical fallback covers a missing parent directory.
pub(crate) fn same_destination(left: &Path, right: &Path) -> bool {
    normalized_destination(left) == normalized_destination(right)
}

/// Returns one path with its existing prefix canonicalized and `.`/`..` removed.
fn normalized_destination(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file = path.file_name().unwrap_or_default();
    if let Ok(parent) = fs::canonicalize(parent) {
        return parent.join(file);
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_default()
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Returns a portable linked-component name without an absolute build path.
pub(crate) fn link_name(name: &str) -> String {
    Path::new(name)
        .file_name()
        .and_then(|file| file.to_str())
        .unwrap_or(name)
        .to_string()
}

/// Returns the stable name of an output kind for the record.
pub(crate) fn emit_name(emit: Emit) -> &'static str {
    match emit {
        Emit::Executable => "executable",
        Emit::Cdylib => "cdylib",
        Emit::Staticlib => "staticlib",
        Emit::Phpext => "phpext",
    }
}

/// Builds the sorted, informative option list without leaking INI values or paths.
pub(crate) fn options_from_config(config: &CliConfig) -> Vec<BuildOption> {
    let mut values: Vec<(String, String)> = Vec::new();
    let mut push = |key: &str, value: String| values.push((key.to_string(), value));

    push("heap_size", config.heap_size.to_string());
    push("null_repr", match config.null_repr {
        crate::codegen::NullRepr::Tagged => "tagged".to_string(),
        crate::codegen::NullRepr::Sentinel => "sentinel".to_string(),
    });
    push(
        "regalloc",
        if config.regalloc_linear { "linear" } else { "stack" }.to_string(),
    );
    push("ir_opt", config.ir_opt.to_string());
    push("gc_stats", config.gc_stats.to_string());
    push("counters", config.counters.to_string());
    push(
        "instrument",
        match &config.instrument {
            crate::codegen::Instrumentation::Off => "off".to_string(),
            crate::codegen::Instrumentation::All => "all".to_string(),
            crate::codegen::Instrumentation::Only(names) => {
                format!("only:{}", names.join(","))
            }
        },
    );
    push("heap_debug", config.heap_debug.to_string());
    push("strict_opcache", config.strict_opcache.to_string());
    push("strict_php", config.strict_php.to_string());
    push("strict_locals", config.strict_locals.to_string());
    push("web", config.web.to_string());
    push(
        "web_isolation",
        match config.web_isolation {
            crate::codegen::WebIsolation::Worker => "worker",
            crate::codegen::WebIsolation::Pool => "pool",
            crate::codegen::WebIsolation::Request => "request",
        }
        .to_string(),
    );
    push("web_application", config.web_application.to_string());
    push("emit_debug_info", config.emit_debug_info.to_string());
    push("keep_symbols", config.keep_symbols.to_string());
    push("emit_source_map", config.emit_source_map.to_string());
    push("report_generics", config.report_generics.to_string());
    push(
        "php_version_source",
        format!("{:?}", config.php_version_provenance).to_lowercase(),
    );
    push("defines", sorted_join(config.defines.iter().cloned()));
    push("with_crates", sorted_join(config.with_crates.iter().cloned()));
    push(
        "export_constants",
        sorted_join(config.export_constants.iter().cloned()),
    );
    push(
        "extra_link_libs",
        sorted_join(config.extra_link_libs.iter().map(|name| link_name(name))),
    );
    push(
        "extra_frameworks",
        sorted_join(config.extra_frameworks.iter().cloned()),
    );
    push(
        "apm_collector_sha256",
        config
            .apm_collector
            .as_deref()
            .map_or_else(String::new, |value| sha256_hex(value.as_bytes())),
    );
    push(
        "apm_transactions",
        sorted_join(config.apm_transactions.iter().cloned()),
    );
    push("apm_include", sorted_join(config.apm_include.iter().cloned()));
    push("apm_exclude", sorted_join(config.apm_exclude.iter().cloned()));
    push(
        "ini_keys",
        sorted_join(config.ini_overrides.iter().map(|(key, _)| key.clone())),
    );
    let mut ini = config
        .ini_overrides
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>();
    ini.sort();
    push("ini_sha256", sha256_hex(ini.join("\n").as_bytes()));
    let mut link_paths = config.extra_link_paths.clone();
    link_paths.sort();
    push("link_paths_sha256", sha256_hex(link_paths.join("\n").as_bytes()));

    values.sort_by(|left, right| left.0.cmp(&right.0));
    values
        .into_iter()
        .map(|(key, value)| BuildOption { key, value })
        .collect()
}

/// Joins a string set in sorted order, dropping duplicates.
fn sorted_join<I>(items: I) -> String
where
    I: IntoIterator<Item = String>,
{
    let set: BTreeSet<String> = items.into_iter().collect();
    set.into_iter().collect::<Vec<_>>().join(",")
}

/// Re-hashes the draft's inputs and writes the canonical record next to the binary.
pub(crate) fn write_record(draft: &RecordDraft, bin: &Path) -> Result<(), String> {
    super::input_hash::verify_unchanged(&draft.snapshot)?;
    let bytes = draft.record.canonical_bytes()?;
    let path = record_path(bin);
    crate::pipeline::write_artifact(&path, &bytes)
        .map_err(|error| format!("cannot write '{}': {error}", path.display()))
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins canonical record bytes, path safety, and the shared path helpers.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Temp fixtures use process-unique directories; no test depends on the
    //!   developer's checkout.

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Returns a process-unique scratch directory.
    fn scratch(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_record_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Builds a minimal record with one source and one config file.
    fn fixture_record() -> BuildRecord {
        BuildRecord {
            schema: RECORD_SCHEMA.to_string(),
            source_root: SOURCE_ROOT_LABEL.to_string(),
            entry: "src/app.php".to_string(),
            sources: vec![InputFile {
                path: "src/app.php".to_string(),
                sha256: sha256_hex(b"<?php echo 1;"),
                sha384: Some(sha384_hex(b"<?php echo 1;")),
                size: 12,
            }],
            config: vec![InputFile {
                path: "elephc.toml".to_string(),
                sha256: sha256_hex(b"[ini]\n"),
                sha384: Some(sha384_hex(b"[ini]\n")),
                size: 6,
            }],
            compiler: CompilerInfo {
                version: "0.0.0".to_string(),
                build_id: Some("test".to_string()),
                sha256: None,
                sha384: None,
            },
            target: "macos-aarch64".to_string(),
            emit: "executable".to_string(),
            php_version: "8.5".to_string(),
            options: vec![BuildOption {
                key: "ir_opt".to_string(),
                value: "true".to_string(),
            }],
            linked: vec![LinkedComponent {
                name: "elephc_pcre2".to_string(),
                kind: Some("bridge".to_string()),
                version: None,
                sha256: Some(sha256_hex(b"archive")),
                sha384: Some(sha384_hex(b"archive")),
                size: Some(7),
            }],
            runtime: Some(RuntimeInfo {
                sha256: sha256_hex(b"runtime"),
                sha384: Some(sha384_hex(b"runtime")),
                size: 7,
            }),
            coverage: Coverage {
                sources: "read-time".to_string(),
                config: "read-time".to_string(),
                digests: Some("sha256+sha384".to_string()),
                native_archives: "hashes".to_string(),
                user_archives: Some("not-covered".to_string()),
                host_toolchain: "not-covered".to_string(),
                compiler: "self-asserted".to_string(),
                runtime: "hash".to_string(),
            },
        }
    }

    /// Verifies canonical bytes are compact and have no trailing newline.
    #[test]
    fn canonical_record_bytes_are_compact_without_trailing_newline() {
        let bytes = fixture_record().canonical_bytes().expect("serialize");
        assert!(!bytes.ends_with(b"\n"));
        assert!(!bytes.contains(&b'\n'));
        assert_eq!(
            BuildRecord::parse_canonical(&bytes).expect("parse canonical"),
            fixture_record()
        );
    }

    /// Verifies a v1 record with no P1 fields remains canonical and parseable.
    #[test]
    fn v1_records_remain_canonical() {
        let mut record = fixture_record();
        record.schema = RECORD_SCHEMA_V1.to_string();
        record.linked = vec![LinkedComponent {
            name: "elephc_pcre2".to_string(),
            kind: None,
            version: None,
            sha256: None,
            sha384: None,
            size: None,
        }];
        record.sources[0].sha384 = None;
        record.config[0].sha384 = None;
        record.runtime = None;
        record.coverage.digests = None;
        record.coverage.native_archives = "names-only".to_string();
        record.coverage.user_archives = None;
        record.coverage.runtime.clear();
        let bytes = record.canonical_bytes().expect("serialize v1");
        let text = String::from_utf8(bytes.clone()).expect("utf8");
        assert!(!text.contains("\"kind\""));
        assert!(!text.contains("\"runtime\""));
        assert_eq!(
            BuildRecord::parse_canonical(&bytes).expect("parse v1"),
            record
        );
    }

    /// Verifies a v2 record without SHA-384 fields remains canonical and parseable.
    #[test]
    fn v2_records_remain_canonical() {
        let mut record = fixture_record();
        record.schema = RECORD_SCHEMA_V2.to_string();
        record.sources[0].sha384 = None;
        record.config[0].sha384 = None;
        record.linked[0].sha384 = None;
        record.runtime.as_mut().expect("runtime").sha384 = None;
        record.coverage.digests = None;
        let bytes = record.canonical_bytes().expect("serialize v2");
        let text = String::from_utf8(bytes.clone()).expect("utf8");
        assert!(!text.contains("\"sha384\""));
        assert_eq!(
            BuildRecord::parse_canonical(&bytes).expect("parse v2"),
            record
        );
    }

    /// Verifies a v3 record missing SHA-384 is refused.
    #[test]
    fn v3_missing_sha384_is_refused() {
        let mut record = fixture_record();
        record.sources[0].sha384 = None;
        let bytes = record.canonical_bytes().expect("serialize v3");
        let error = BuildRecord::parse_canonical(&bytes).expect_err("missing sha384 must fail");
        assert!(error.contains("invalid SHA-256/SHA-384"), "{error}");
    }

    /// Verifies a v3 linked component must carry a digest and size.
    #[test]
    fn v3_linked_component_without_provenance_is_refused() {
        let mut record = fixture_record();
        record.linked[0].size = None;
        let bytes = record.canonical_bytes().expect("serialize v3");
        let error = BuildRecord::parse_canonical(&bytes).expect_err("missing size must fail");
        assert!(error.contains("incomplete provenance"), "{error}");

        let mut record = fixture_record();
        record.linked[0].sha384 = Some("not-a-digest".to_string());
        let bytes = record.canonical_bytes().expect("serialize v3");
        let error = BuildRecord::parse_canonical(&bytes).expect_err("bad digest must fail");
        assert!(error.contains("incomplete provenance"), "{error}");
    }

    /// Verifies a v3 record must carry runtime provenance.
    #[test]
    fn v3_missing_runtime_is_refused() {
        let mut record = fixture_record();
        record.runtime = None;
        let bytes = record.canonical_bytes().expect("serialize v3");
        let error = BuildRecord::parse_canonical(&bytes).expect_err("missing runtime must fail");
        assert!(error.contains("no runtime digest"), "{error}");
    }

    /// Verifies compiler digests are either absent together or a valid pair.
    #[test]
    fn v3_partial_compiler_digest_is_refused() {
        let mut record = fixture_record();
        record.compiler.sha256 = Some(sha256_hex(b"compiler"));
        let bytes = record.canonical_bytes().expect("serialize v3");
        let error = BuildRecord::parse_canonical(&bytes).expect_err("partial compiler must fail");
        assert!(error.contains("compiler"), "{error}");
    }

    /// Verifies a reformatted record is refused rather than silently re-canonicalized.
    #[test]
    fn parse_canonical_rejects_reformatted_bytes() {
        let bytes = fixture_record().canonical_bytes().expect("serialize");
        let mut pretty = serde_json::to_vec_pretty(&fixture_record()).expect("pretty");
        pretty.push(b'\n');
        assert!(BuildRecord::parse_canonical(&pretty).is_err());
        assert!(BuildRecord::parse_canonical(&bytes).is_ok());
    }

    /// Verifies unknown fields are refused by the typed record.
    #[test]
    fn parse_canonical_rejects_unknown_fields() {
        let bytes = fixture_record().canonical_bytes().expect("serialize");
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
        value["surprise"] = serde_json::Value::Bool(true);
        let with_extra = serde_json::to_vec(&value).expect("serialize");
        assert!(BuildRecord::parse_canonical(&with_extra).is_err());
    }

    /// Verifies absolute and parent components are refused.
    #[test]
    fn relative_path_validation_rejects_absolute_and_parent() {
        assert!(validate_relative_path("src/app.php").is_ok());
        assert!(validate_relative_path("/src/app.php").is_err());
        assert!(validate_relative_path("../app.php").is_err());
        assert!(validate_relative_path("src/../app.php").is_err());
        assert!(validate_relative_path("./app.php").is_err());
        assert!(validate_relative_path("").is_err());
    }

    /// Verifies a legal Unix filename containing a backslash is preserved.
    #[cfg(unix)]
    #[test]
    fn relative_input_path_preserves_unix_backslashes() {
        let root = scratch("backslash");
        let file = root.join("weird\\name.php");
        fs::write(&file, "<?php echo 1;").expect("write source");
        let relative = relative_input_path(&file, &root).expect("relative path");
        assert_eq!(relative, "weird\\name.php");
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies a file outside the root produces the actionable `--source-root` error.
    #[test]
    fn relative_input_path_rejects_outside_root() {
        let root = scratch("root");
        let outside = scratch("outside");
        let source = outside.join("app.php");
        fs::write(&source, "<?php echo 1;").expect("write source");
        let error = relative_input_path(&source, &root).expect_err("outside must fail");
        assert!(error.contains("--source-root"), "{error}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    /// Verifies SHA-256 hex output against known vectors.
    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// Verifies the sidecar names sit next to the binary.
    #[test]
    fn sidecar_paths_are_next_to_the_binary() {
        let bin = Path::new("/tmp/project/app");
        assert_eq!(record_path(bin), Path::new("/tmp/project/app.build.json"));
        assert_eq!(
            attestation_path(bin),
            Path::new("/tmp/project/app.attest.json")
        );
    }

    /// Verifies destination comparison normalizes `.` components.
    #[test]
    fn same_destination_normalizes_dot_components() {
        assert!(same_destination(Path::new("app"), Path::new("./app")));
        assert!(!same_destination(Path::new("app"), Path::new("other")));
    }

    /// Verifies a dotted binary keeps its full name in both sidecars.
    #[test]
    fn sidecar_paths_append_the_suffix_instead_of_replacing_an_extension() {
        let bin = Path::new("/tmp/project/app.bin");
        assert_eq!(
            record_path(bin),
            Path::new("/tmp/project/app.bin.build.json")
        );
        assert_eq!(
            attestation_path(bin),
            Path::new("/tmp/project/app.bin.attest.json")
        );
    }

    /// Verifies the source root prefers `elephc.toml` and is canonicalized.
    #[test]
    fn source_root_uses_the_manifest_ancestor() {
        let root = scratch("project");
        fs::write(root.join("elephc.toml"), "[ini]\n").expect("write manifest");
        let nested = root.join("src");
        fs::create_dir_all(&nested).expect("create src");
        let entry = nested.join("app.php");
        fs::write(&entry, "<?php echo 1;").expect("write entry");
        let resolved = source_root_for(&entry, None).expect("resolve root");
        assert_eq!(resolved, fs::canonicalize(&root).expect("canonical root"));
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies a Composer-only project keeps its root, even with an entry in `src/`.
    #[test]
    fn source_root_uses_the_composer_ancestor() {
        let root = scratch("composer-project");
        fs::write(root.join("composer.json"), "{}").expect("write composer.json");
        let nested = root.join("src");
        fs::create_dir_all(&nested).expect("create src");
        let entry = nested.join("app.php");
        fs::write(&entry, "<?php echo 1;").expect("write entry");
        let resolved = source_root_for(&entry, None).expect("resolve root");
        assert_eq!(resolved, fs::canonicalize(&root).expect("canonical root"));
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies an ancestor config input widens the default source root.
    #[test]
    fn source_root_covers_ancestor_config_inputs() {
        let root = scratch("config-root");
        let nested = root.join("sub");
        fs::create_dir_all(nested.join("src")).expect("create src");
        fs::write(root.join(".php-version"), "8.4\n").expect("write .php-version");
        fs::write(nested.join("composer.json"), "{}").expect("write composer.json");
        let entry = nested.join("src").join("app.php");
        fs::write(&entry, "<?php echo 1;").expect("write entry");

        let default_root = source_root_for(&entry, None).expect("default root");
        assert_eq!(default_root, fs::canonicalize(&nested).expect("nested root"));
        let config_paths = vec![
            fs::canonicalize(root.join(".php-version"))
                .expect("canonical .php-version")
                .to_string_lossy()
                .into_owned(),
            fs::canonicalize(nested.join("composer.json"))
                .expect("canonical composer.json")
                .to_string_lossy()
                .into_owned(),
        ];
        let resolved =
            source_root_for_snapshot(&entry, None, &config_paths).expect("resolve root");
        assert_eq!(resolved, fs::canonicalize(&root).expect("project root"));
        let _ = fs::remove_dir_all(&root);
    }

    /// Verifies options sort by key and redact INI values.
    #[test]
    fn options_sort_and_redact_ini_values() {
        let config = crate::cli::parse_compile_args(&[
            "elephc".to_string(),
            "app.php".to_string(),
            "--ini".to_string(),
            "secret=value".to_string(),
        ]);
        let options = options_from_config(&config);
        let keys = options.iter().map(|option| option.key.as_str()).collect::<Vec<_>>();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted);
        assert!(!options
            .iter()
            .any(|option| option.value.contains("secret=value")));
        assert!(options.iter().any(|option| option.key == "ini_sha256"));
    }
}
