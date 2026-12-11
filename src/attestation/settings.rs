//! Purpose:
//! Resolves the signing key, trusted keys and required-key/algorithm policy for the
//! attestation commands and for `build --sign`, applying one precedence everywhere:
//! command-line flag, then environment, then the project's `[attestation]` table.
//!
//! Called from:
//! - `crate::attestation::{cli, attest, verify, external}` and
//!   `crate::entry::apply_project_attestation`.
//!
//! Key details:
//! - `ELEPHC_SIGNING_KEY` is a path, or an inline PEM when the value (after trimming leading
//!   whitespace) starts with `-----BEGIN`. Inline PEM is kept in a `Zeroizing` buffer and its
//!   Debug form is redacted, so it cannot leak through an error or a log line.
//! - `ELEPHC_TRUST` is a path list split with the platform path-list separator.
//! - For lists (`trust`, `require_key`, `require_algorithm`) the first non-empty source wins
//!   entirely; sources are never merged.
//! - An inline key skips the file-permission check, because there is no file to inspect.
//! - Standalone attestation commands read the manifest only from the invoking directory's
//!   project: an artifact's own directory never supplies its own trust.

use std::fmt;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::crypto;
use crate::project_attestation::{self, StringOrList};

/// The hint printed when no signing key is configured anywhere.
pub(crate) const MISSING_SIGNING_KEY_HINT: &str = super::report::MISSING_SIGNING_KEY_HINT;

/// One resolved signing key: a file on disk or an inline PEM from the environment.
pub(crate) enum SigningKeySource {
    /// A PKCS#8 private key file.
    File(PathBuf),
    /// An inline PKCS#8 PEM held in zeroizing memory.
    Inline(Zeroizing<String>),
}

impl SigningKeySource {
    /// Builds a source from an `ELEPHC_SIGNING_KEY` value.
    ///
    /// Leading whitespace decides between an inline PEM and a path; an inline value loses that
    /// leading whitespace only, while a path is trimmed at both ends.
    pub(crate) fn from_env_value(value: &str) -> Self {
        let trimmed = value.trim_start();
        if trimmed.starts_with("-----BEGIN") {
            Self::Inline(Zeroizing::new(trimmed.to_string()))
        } else {
            Self::File(PathBuf::from(value.trim()))
        }
    }

    /// Returns the key file, when this source is one.
    pub(crate) fn path(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Inline(_) => None,
        }
    }

    /// Reads the PKCS#8 PEM text, cloning an inline value into another zeroizing buffer.
    pub(crate) fn read_pem(&self) -> Result<Zeroizing<String>, String> {
        match self {
            Self::File(path) => crypto::read_private_key(path),
            Self::Inline(pem) => Ok(Zeroizing::new(pem.to_string())),
        }
    }

    /// Names the source without exposing inline key material.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::File(path) => format!("'{}'", path.display()),
            Self::Inline(_) => "inline PEM from ELEPHC_SIGNING_KEY".to_string(),
        }
    }
}

impl fmt::Debug for SigningKeySource {
    /// Redacts inline PEM so `{:?}` can never print the key.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => formatter.debug_tuple("SigningKeySource::File").field(path).finish(),
            Self::Inline(_) => formatter.write_str("SigningKeySource::Inline(<redacted>)"),
        }
    }
}

/// The signing-related environment values, read once per command.
#[derive(Default)]
pub(crate) struct Environment {
    /// `ELEPHC_SIGNING_KEY`, when set and non-empty, held in zeroizing memory.
    pub(crate) signing_key: Option<Zeroizing<String>>,
    /// `ELEPHC_TRUST`, when set and non-empty.
    pub(crate) trust: Option<String>,
}

impl Environment {
    /// Reads the signing environment from this process.
    pub(crate) fn from_process() -> Self {
        Self {
            signing_key: non_empty_secret_env("ELEPHC_SIGNING_KEY"),
            trust: non_empty_env("ELEPHC_TRUST"),
        }
    }
}

/// Reads one environment variable, treating an empty value as unset.
fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.trim().is_empty())
}

/// Reads one secret environment variable straight into a zeroizing buffer.
///
/// The value is moved into `Zeroizing` on read and emptiness is checked through a borrowed
/// `&str`, so no second plain `String` holding key material exists in this process.
fn non_empty_secret_env(name: &str) -> Option<Zeroizing<String>> {
    std::env::var(name)
        .map(Zeroizing::new)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

/// Reads the nearest `elephc.toml` above the current directory.
///
/// The standalone `attest sign`, `attest verify` and `attest verify-statement` commands use
/// this: the artifact and its record may live outside the project, and a hostile artifact
/// directory must never supply the trust that approves its own bytes. An unreadable current
/// directory has no project, as for `[ini]`.
pub(crate) fn current_project() -> Result<Option<project_attestation::Found>, String> {
    let Ok(directory) = std::env::current_dir() else {
        return Ok(None);
    };
    project_attestation::discover_from_dir(&directory)
}

/// Where one resolved trusted-key list came from, for the human verify summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrustOrigin {
    /// Explicit `--trust` flags.
    CommandLine,
    /// The `ELEPHC_TRUST` environment variable.
    Environment,
    /// The `[attestation] trust` table, carried as the manifest path that supplied it.
    Project(PathBuf),
    /// No source configured a trusted key.
    Unconfigured,
}

impl TrustOrigin {
    /// Returns the one-line provenance suffix used by the human verify summaries.
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::CommandLine => "via --trust".to_string(),
            Self::Environment => "via ELEPHC_TRUST".to_string(),
            Self::Project(manifest) => format!("via elephc.toml {}", manifest.display()),
            Self::Unconfigured => String::new(),
        }
    }
}

/// One resolved trusted-key list and where it came from.
pub(crate) struct ResolvedTrust {
    /// The trusted public-key PEM or keyring paths, in source order.
    pub(crate) paths: Vec<String>,
    /// Which precedence source supplied `paths`.
    pub(crate) origin: TrustOrigin,
}

/// Resolves the signing key, in precedence order: command line, environment, project table.
///
/// `root` is the directory holding the `elephc.toml` that supplied `config_key`; it is required
/// only when that config value is the one selected.
pub(crate) fn resolve_signing_key(
    cli: Option<&str>,
    environment: Option<&str>,
    config_key: Option<&str>,
    root: Option<&Path>,
) -> Result<Option<SigningKeySource>, String> {
    if let Some(path) = cli.map(str::trim).filter(|path| !path.is_empty()) {
        return Ok(Some(SigningKeySource::File(PathBuf::from(path))));
    }
    if let Some(value) = environment.filter(|value| !value.trim().is_empty()) {
        return Ok(Some(SigningKeySource::from_env_value(value)));
    }
    if let Some(value) = config_key {
        let root = root.ok_or_else(|| {
            "[attestation] key is relative to the project manifest, but no manifest was found"
                .to_string()
        })?;
        return Ok(Some(SigningKeySource::File(
            project_attestation::resolve_value(root, value)?,
        )));
    }
    Ok(None)
}

/// Resolves the trusted-key list, first non-empty source wins: command line, environment,
/// project table.
pub(crate) fn resolve_trust(
    cli: &[String],
    environment: Option<&str>,
    config: Option<&StringOrList>,
    root: Option<&Path>,
) -> Result<ResolvedTrust, String> {
    if !cli.is_empty() {
        return Ok(ResolvedTrust {
            paths: cli.to_vec(),
            origin: TrustOrigin::CommandLine,
        });
    }
    if let Some(value) = environment.filter(|value| !value.trim().is_empty()) {
        let paths: Vec<String> = std::env::split_paths(value)
            .map(|path| path.to_string_lossy().into_owned())
            .filter(|path| !path.is_empty())
            .collect();
        if !paths.is_empty() {
            return Ok(ResolvedTrust {
                paths,
                origin: TrustOrigin::Environment,
            });
        }
    }
    let Some(list) = config else {
        return Ok(ResolvedTrust {
            paths: Vec::new(),
            origin: TrustOrigin::Unconfigured,
        });
    };
    let root = root.ok_or_else(|| {
        "[attestation] trust is relative to the project manifest, but no manifest was found"
            .to_string()
    })?;
    Ok(ResolvedTrust {
        paths: resolve_values(root, list)?,
        origin: TrustOrigin::Project(root.join("elephc.toml")),
    })
}

/// Resolves the required-key list, first non-empty source wins: command line, project table.
///
/// Config values that are key ids (`ML-DSA-87:...`) stay verbatim; a path resolves against the
/// manifest directory and is then loaded to its id, exactly like a command-line `--require-key`
/// path.
pub(crate) fn resolve_required_keys(
    cli: &[String],
    config: Option<&StringOrList>,
    root: Option<&Path>,
) -> Result<Vec<String>, String> {
    if !cli.is_empty() {
        return Ok(cli.to_vec());
    }
    let Some(list) = config else {
        return Ok(Vec::new());
    };
    let root = root.ok_or_else(|| {
        "[attestation] require_key is relative to the project manifest, but no manifest was found"
            .to_string()
    })?;
    list.values()
        .iter()
        .map(|value| required_key_id(value, Some(root)))
        .collect()
}

/// Resolves the required-algorithm list, first non-empty source wins: command line, project
/// table.
pub(crate) fn resolve_required_algorithms(
    cli: &[String],
    config: Option<&[String]>,
) -> Vec<String> {
    if !cli.is_empty() {
        return cli.to_vec();
    }
    config.map(<[String]>::to_vec).unwrap_or_default()
}

/// Resolves every entry of one `[attestation]` path list against the manifest directory.
fn resolve_values(root: &Path, list: &StringOrList) -> Result<Vec<String>, String> {
    list.values()
        .iter()
        .map(|value| {
            if value.trim().is_empty() {
                return Err("[attestation] trust has an empty path".to_string());
            }
            project_attestation::resolve_value(root, value)
                .map(|path| path.to_string_lossy().into_owned())
        })
        .collect()
}

/// Validates one `--require-key` value: a key id or a public key PEM path.
///
/// A config value resolves against the manifest directory before it is loaded.
pub(crate) fn required_key_id(value: &str, root: Option<&Path>) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("--require-key requires a non-empty value".to_string());
    }
    if let Some(error) = crypto::legacy_key_id_error(value) {
        return Err(error);
    }
    if value.starts_with("ML-DSA-87:") {
        return Ok(value.to_string());
    }
    let path = match root {
        Some(root) => project_attestation::resolve_value(root, value)?,
        None => PathBuf::from(value),
    };
    let public = crypto::load_public_key(&path)
        .map_err(|error| format!("--require-key {value}: {error}"))?;
    Ok(public.key_id())
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins key resolution precedence, inline-PEM detection and redaction, trust splitting and
    //! required-key resolution.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Returns a process-unique scratch directory.
    fn scratch(label: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc_attestation_settings_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// The command line wins over the environment, which wins over the project table.
    #[test]
    fn signing_key_precedence_is_cli_then_env_then_config() {
        let root = Path::new("/project");
        let cli = resolve_signing_key(Some("cli.key"), Some("env.key"), Some("keys/config.key"), Some(root))
            .expect("resolve")
            .expect("a key");
        assert_eq!(cli.path(), Some(Path::new("cli.key")));

        let env = resolve_signing_key(None, Some("env.key"), Some("keys/config.key"), Some(root))
            .expect("resolve")
            .expect("a key");
        assert_eq!(env.path(), Some(Path::new("env.key")));

        let config = resolve_signing_key(None, None, Some("keys/config.key"), Some(root))
            .expect("resolve")
            .expect("a key");
        assert_eq!(config.path(), Some(Path::new("/project/keys/config.key")));

        assert!(resolve_signing_key(None, None, None, None).expect("none").is_none());
    }

    /// An inline PEM is detected after leading whitespace and never appears in Debug.
    #[test]
    fn inline_pem_is_detected_and_redacted() {
        let pem = "  -----BEGIN PRIVATE KEY-----\nsecret\n-----END PRIVATE KEY-----\n";
        let key = SigningKeySource::from_env_value(pem);
        assert!(matches!(key, SigningKeySource::Inline(_)));
        assert!(key.path().is_none());
        assert_eq!(
            key.read_pem().expect("inline pem").as_str(),
            "-----BEGIN PRIVATE KEY-----\nsecret\n-----END PRIVATE KEY-----\n"
        );
        let debug = format!("{key:?}");
        assert!(!debug.contains("secret"), "{debug}");
        assert!(debug.contains("redacted"), "{debug}");
    }

    /// The `ELEPHC_SIGNING_KEY` environment field is a zeroizing buffer from the first read.
    #[test]
    fn the_signing_key_environment_field_is_zeroizing() {
        let environment = Environment {
            signing_key: Some(Zeroizing::new(
                "-----BEGIN PRIVATE KEY-----\nsecret\n".to_string(),
            )),
            trust: None,
        };
        let key: &Zeroizing<String> = environment.signing_key.as_ref().expect("a key");
        assert!(key.starts_with("-----BEGIN"));
    }

    /// A non-PEM environment value is a path, trimmed.
    #[test]
    fn a_plain_environment_value_is_a_path() {
        let key = SigningKeySource::from_env_value("  keys/release.key  ");
        assert_eq!(key.path(), Some(Path::new("keys/release.key")));
        assert!(format!("{key:?}").contains("release.key"));
    }

    /// `ELEPHC_TRUST` is split on the platform path-list separator.
    #[test]
    fn trust_splits_the_environment_path_list() {
        let joined = std::env::join_paths([Path::new("a.pub"), Path::new("b.pub")])
            .expect("join path list")
            .to_string_lossy()
            .into_owned();
        let paths = resolve_trust(&[], Some(&joined), None, None).expect("resolve");
        assert_eq!(paths.paths, vec!["a.pub".to_string(), "b.pub".to_string()]);
        assert_eq!(paths.origin, TrustOrigin::Environment);
    }

    /// The first non-empty trust source wins entirely, never merged across sources.
    #[test]
    fn trust_sources_do_not_merge() {
        let config = StringOrList::Many(vec!["config.pub".to_string()]);
        let cli = vec!["cli.pub".to_string()];
        let from_cli =
            resolve_trust(&cli, Some("env.pub"), Some(&config), Some(Path::new("/project")))
                .expect("cli");
        assert_eq!(from_cli.paths, vec!["cli.pub".to_string()]);
        assert_eq!(from_cli.origin, TrustOrigin::CommandLine);
        let from_env =
            resolve_trust(&[], Some("env.pub"), Some(&config), Some(Path::new("/project")))
                .expect("env");
        assert_eq!(from_env.paths, vec!["env.pub".to_string()]);
        assert_eq!(from_env.origin, TrustOrigin::Environment);
        let from_config =
            resolve_trust(&[], None, Some(&config), Some(Path::new("/project")))
                .expect("config");
        assert_eq!(from_config.paths, vec!["/project/config.pub".to_string()]);
        assert_eq!(
            from_config.origin,
            TrustOrigin::Project(PathBuf::from("/project/elephc.toml"))
        );
        assert_eq!(
            from_config.origin.describe(),
            "via elephc.toml /project/elephc.toml"
        );
    }

    /// A config `require_key` path resolves against the manifest and becomes its key id.
    #[test]
    fn a_config_require_key_path_resolves_to_its_id() {
        let dir = scratch("require-key");
        let private = crypto::PrivateKey::generate();
        let public = private.to_public_key_pem().expect("public pem");
        std::fs::write(dir.join("release.pub"), public).expect("write public");
        let config = StringOrList::One("release.pub".to_string());
        let ids = resolve_required_keys(&[], Some(&config), Some(&dir)).expect("resolve");
        assert_eq!(ids, vec![private.key_id()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `require_algorithm` never merges: the first non-empty source wins.
    #[test]
    fn required_algorithms_do_not_merge() {
        let config = vec!["SLH-DSA".to_string()];
        let cli = vec!["ML-DSA-87".to_string()];
        assert_eq!(resolve_required_algorithms(&cli, Some(&config)), cli);
        assert_eq!(resolve_required_algorithms(&[], Some(&config)), config);
        assert!(resolve_required_algorithms(&[], None).is_empty());
    }
}
