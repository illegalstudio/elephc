//! Purpose:
//! Reads the `[attestation]` table of the project's `elephc.toml`: the signing key,
//! trusted public keys and required key/algorithm policy a project states once instead of
//! repeating `--sign`, `--trust`, `--require-key` and `--require-algorithm` on every command.
//!
//! Called from:
//! - `crate::entry::apply_project_attestation` on the build/run path.
//! - `crate::attestation::{cli, settings}` for `attest sign`, `attest verify` and
//!   `attest verify-statement`.
//!
//! Key details:
//! - The manifest is the one native dependencies and `[ini]` use, found the same way: the
//!   nearest `elephc.toml` walking up from a directory. Build commands start from the entry
//!   file's directory; attestation commands start from the current directory.
//! - An unknown key is refused: a misspelt `trsut` must not silently drop a trusted key.
//! - Relative paths resolve against the directory holding that `elephc.toml`; a leading `~/`
//!   expands to `$HOME`. Key ids (`ML-DSA-87:...`) stay verbatim.
//! - `trust` and `require_key` accept one string or an array of strings.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// `[attestation]`: how a project signs and verifies its builds.
#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct AttestationTable {
    /// Private key path (`--key` / `--sign`).
    pub(crate) key: Option<String>,
    /// Trusted public key PEMs or TOML keyrings (`--trust`).
    pub(crate) trust: Option<StringOrList>,
    /// Required verified key ids or public key PEMs (`--require-key`).
    pub(crate) require_key: Option<StringOrList>,
    /// Required, declared and verified algorithms (`--require-algorithm`).
    pub(crate) require_algorithm: Option<Vec<String>>,
}

/// One string or an array of strings, as TOML allows either spelling.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub(crate) enum StringOrList {
    /// `key = "value"`
    One(String),
    /// `key = ["a", "b"]`
    Many(Vec<String>),
}

impl StringOrList {
    /// Returns the values this spelling carries.
    pub(crate) fn values(&self) -> Vec<String> {
        match self {
            Self::One(value) => vec![value.clone()],
            Self::Many(values) => values.clone(),
        }
    }
}

/// The manifest found for a source, and what it says about attestation.
pub(crate) struct Found {
    /// Its directory, which relative paths resolve against.
    pub(crate) root: PathBuf,
    /// Its `[attestation]` table.
    pub(crate) settings: AttestationTable,
}

/// Parses the `[attestation]` table of one manifest's text; the manifest's other tables
/// (native dependencies, `[ini]`, `[monitoring]`) are another reader's.
pub(crate) fn parse(text: &str) -> Result<AttestationTable, String> {
    let document: toml::Table =
        toml::from_str(text).map_err(|error| format!("invalid TOML: {error}"))?;
    let Some(value) = document.get("attestation") else {
        return Ok(AttestationTable::default());
    };
    let table: AttestationTable = value
        .clone()
        .try_into()
        .map_err(|error| format!("[attestation]: {error}"))?;
    if let Some(key) = &table.key {
        if key.trim().is_empty() {
            return Err("[attestation] key must name a private key file".to_string());
        }
    }
    Ok(table)
}

/// The nearest `elephc.toml` above `source`'s directory, read, or `None` when there is none.
///
/// This is how the build commands locate the project: the entry file decides which
/// `elephc.toml` supplies `[attestation] key`, the same manifest that supplies `[ini]`.
pub(crate) fn discover(source: &Path) -> Result<Option<Found>, String> {
    let directory = source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if std::fs::canonicalize(directory).is_err() {
        return Ok(None);
    }
    let Some(project) =
        crate::native_deps::discover_for_source(source).map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    read_found(project.manifest, project.root)
}

/// The nearest `elephc.toml` above `directory`, read, or `None` when there is none.
///
/// This is how the standalone `attest sign`, `attest verify` and `attest verify-statement`
/// commands locate the project: they walk up from the current working directory, because the
/// artifact and its record may live outside the project tree.
pub(crate) fn discover_from_dir(directory: &Path) -> Result<Option<Found>, String> {
    if std::fs::canonicalize(directory).is_err() {
        return Ok(None);
    }
    let Some(project) =
        crate::native_deps::project::discover_for_native(directory, None, false)
            .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    read_found(project.manifest, project.root)
}

/// Reads one discovered manifest into its `[attestation]` table.
fn read_found(manifest: PathBuf, root: PathBuf) -> Result<Option<Found>, String> {
    let text = std::fs::read_to_string(&manifest)
        .map_err(|error| format!("cannot read {}: {error}", manifest.display()))?;
    let settings =
        parse(&text).map_err(|message| format!("{}: {message}", manifest.display()))?;
    Ok(Some(Found { root, settings }))
}

/// Resolves one `[attestation]` path against the manifest directory.
///
/// A leading `~/` expands to `$HOME`; an absolute path is kept as written. Key ids are not
/// paths and are left untouched.
pub(crate) fn resolve_value(root: &Path, value: &str) -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    resolve_value_with_home(root, value, home.as_deref())
}

/// Resolves one `[attestation]` path with an explicit home directory, for tests.
pub(crate) fn resolve_value_with_home(
    root: &Path,
    value: &str,
    home: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(rest) = value.strip_prefix("~/") {
        let home = home.ok_or_else(|| {
            format!("cannot expand '{value}': HOME is not set")
        })?;
        return Ok(home.join(rest));
    }
    if value == "~" {
        return home
            .map(Path::to_path_buf)
            .ok_or_else(|| "cannot expand '~': HOME is not set".to_string());
    }
    let path = Path::new(value);
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(root.join(path))
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the `[attestation]` shapes, unknown-key refusal and path resolution.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;

    /// Parses a manifest and returns its `[attestation]` table.
    fn table(text: &str) -> AttestationTable {
        parse(text).expect("the manifest should be accepted")
    }

    /// `key`, `trust` and `require_*` take their documented scalar and array forms.
    #[test]
    fn scalar_and_array_forms_are_read() {
        let settings = table(
            r#"
            [attestation]
            key = "keys/release.key"
            trust = "keys/release.pub"
            require_key = ["ML-DSA-87:SHA384:abc", "keys/release.pub"]
            require_algorithm = ["ML-DSA-87"]
            "#,
        );
        assert_eq!(settings.key.as_deref(), Some("keys/release.key"));
        assert_eq!(
            settings.trust.as_ref().expect("trust").values(),
            vec!["keys/release.pub".to_string()]
        );
        assert_eq!(
            settings.require_key.as_ref().expect("require_key").values().len(),
            2
        );
        assert_eq!(
            settings.require_algorithm,
            Some(vec!["ML-DSA-87".to_string()])
        );

        let array = table("[attestation]\ntrust = [\"a.pub\", \"b.pub\"]\n");
        assert_eq!(array.trust.expect("trust").values().len(), 2);
    }

    /// A manifest without `[attestation]` says nothing, and other tables are left alone.
    #[test]
    fn a_manifest_without_the_table_sets_nothing() {
        assert_eq!(table("[ini]\nmemory_limit = \"1G\"\n"), AttestationTable::default());
        assert_eq!(parse("").expect("empty"), AttestationTable::default());
    }

    /// A misspelt key is refused rather than silently ignored.
    #[test]
    fn an_unknown_key_is_refused() {
        let error = parse("[attestation]\ntrsut = [\"a.pub\"]\n").expect_err("unknown key");
        assert!(error.contains("[attestation]") && error.contains("trsut"), "{error}");
        assert!(parse("[attestation]\nkey = \"\"\n").is_err());
    }

    /// Relative paths join the manifest directory; `~/` expands to home; absolute stays.
    #[test]
    fn paths_resolve_against_the_manifest_and_home() {
        let root = Path::new("/project");
        let home = Path::new("/home/me");
        assert_eq!(
            resolve_value_with_home(root, "keys/release.pub", Some(home)).expect("relative"),
            PathBuf::from("/project/keys/release.pub")
        );
        assert_eq!(
            resolve_value_with_home(root, "~/keys/release.pub", Some(home)).expect("home"),
            PathBuf::from("/home/me/keys/release.pub")
        );
        assert_eq!(
            resolve_value_with_home(root, "/etc/keys/release.pub", Some(home)).expect("absolute"),
            PathBuf::from("/etc/keys/release.pub")
        );
        assert!(resolve_value_with_home(root, "~/keys/release.pub", None).is_err());
    }

    /// Discovery walks up from a directory to the nearest manifest.
    #[test]
    fn discovery_walks_up_from_a_directory() {
        let root = std::env::temp_dir().join(format!(
            "elephc-project-attestation-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.subsec_nanos())
        ));
        let nested = root.join("a/b");
        std::fs::create_dir_all(&nested).expect("create project");
        std::fs::write(
            root.join("elephc.toml"),
            "[attestation]\ntrust = [\"build.pub\"]\n",
        )
        .expect("write manifest");
        let found = discover_from_dir(&nested)
            .expect("discover")
            .expect("a manifest");
        assert_eq!(
            found.settings.trust.expect("trust").values(),
            vec!["build.pub".to_string()]
        );
        assert_eq!(found.root, std::fs::canonicalize(&root).expect("canonical root"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
