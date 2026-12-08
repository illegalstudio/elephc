//! Purpose:
//! Rejects scan report destinations that would overwrite a source file, another report,
//! or a non-regular filesystem entry.
//!
//! Called from:
//! - `crate::scanner::run()` for the early entry collision check.
//! - `crate::scanner::finish()` for the authoritative closure destination check.
//!
//! Key details:
//! - Path identity follows symlinks, hardlinks, case-only aliases and lexical aliases.

use std::path::{Path, PathBuf};

/// Rejects report destinations that would overwrite the entry, an included/autoloaded
/// source, or each other. Canonical paths make symlinks and relative spellings compare.
pub(super) fn validate_report_destinations(
    entry: &str,
    json: Option<&str>,
    html: Option<&str>,
    included: &[PathBuf],
    autoloaded: &[PathBuf],
    discovered: &[String],
) -> Result<(), String> {
    let json_path = match json {
        Some(path) if path.is_empty() => return Err("--json needs a file path".to_string()),
        Some(path) => Some(PathBuf::from(path)),
        None => None,
    };
    let html_path = match html {
        Some(path) if path.is_empty() => return Err("--html needs a file path".to_string()),
        Some(path) => Some(PathBuf::from(path)),
        None => None,
    };
    if let (Some(json), Some(html)) = (&json_path, &html_path) {
        if crate::pipeline::artifact_io::same_file(json, html) {
            return Err("--json and --html must use different paths".to_string());
        }
    }
    let mut protected: Vec<PathBuf> = vec![PathBuf::from(entry)];
    protected.extend(included.iter().cloned());
    protected.extend(autoloaded.iter().cloned());
    protected.extend(discovered.iter().map(PathBuf::from));
    for (flag, path) in [("--json", &json_path), ("--html", &html_path)] {
        if let Some(path) = path {
            if protected
                .iter()
                .any(|source| crate::pipeline::artifact_io::same_file(path, source))
            {
                return Err(format!("{flag} would overwrite a source file"));
            }
            reject_unsafe_report_destination(flag, path)?;
        }
    }
    Ok(())
}

/// Refuses a destination that is a symbolic link or an existing non-regular file (FIFO,
/// device, directory), matching the compiler artifact writer's policy.
fn reject_unsafe_report_destination(flag: &str, path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(format!(
            "{flag} must not be a symbolic link: writing through it would overwrite its target"
        )),
        Ok(metadata) if !metadata.file_type().is_file() => {
            Err(format!("{flag} must name a regular file"))
        }
        Ok(_) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(())
        }
        Err(error) => Err(format!(
            "{flag} destination could not be inspected: {error}"
        )),
    }
}
