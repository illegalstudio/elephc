//! Purpose:
//! Owns the most-secure default location for generated key pairs and the shared
//! "is this path inside a project" check used to keep private keys out of repositories.
//!
//! Called from:
//! - `crate::attestation::keygen` for `--out` defaulting, directory preparation and the
//!   in-project refusal.
//! - `crate::attestation::settings` for the sign-time in-project warning.
//!
//! Key details:
//! - The key directory is `$ELEPHC_KEY_DIR`, else `$XDG_CONFIG_HOME/elephc/keys` when
//!   `XDG_CONFIG_HOME` is absolute, else `$HOME/.config/elephc/keys` on every platform.
//! - The directory is created with mode 0700, and an existing directory writable by group or
//!   others is refused; a symlinked directory is refused.
//! - Resolution takes the environment values as parameters so unit tests never mutate the
//!   process environment.
//! - Nothing here creates a directory: validation and creation are separate steps, so a
//!   refused keygen leaves no empty directory behind.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::report;

/// The environment values the default key location reads.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct KeyEnv {
    /// `ELEPHC_KEY_DIR`, when set and non-empty.
    pub(crate) key_dir: Option<String>,
    /// `XDG_CONFIG_HOME`, when set and non-empty.
    pub(crate) xdg_config_home: Option<String>,
    /// `HOME`, when set and non-empty.
    pub(crate) home: Option<String>,
}

impl KeyEnv {
    /// Reads the key-location environment variables from this process.
    pub(crate) fn from_process() -> Self {
        Self {
            key_dir: non_empty_env("ELEPHC_KEY_DIR"),
            xdg_config_home: non_empty_env("XDG_CONFIG_HOME"),
            home: non_empty_env("HOME"),
        }
    }
}

/// Reads one environment variable, treating an empty value as unset.
fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Resolves the default key directory from the environment values.
///
/// `ELEPHC_KEY_DIR` wins when set. Otherwise `XDG_CONFIG_HOME` is used only when it is an
/// absolute path, as the XDG base-directory specification requires; the fallback is
/// `$HOME/.config/elephc/keys` on every supported platform, macOS included.
pub(crate) fn key_directory(env: &KeyEnv) -> Result<PathBuf, String> {
    if let Some(directory) = &env.key_dir {
        return Ok(PathBuf::from(directory));
    }
    if let Some(xdg) = &env.xdg_config_home {
        let xdg = Path::new(xdg);
        if xdg.is_absolute() {
            return Ok(xdg.join("elephc").join("keys"));
        }
    }
    if let Some(home) = &env.home {
        return Ok(Path::new(home).join(".config").join("elephc").join("keys"));
    }
    Err(
        "cannot determine the key directory: set ELEPHC_KEY_DIR, or XDG_CONFIG_HOME (absolute) \
         or HOME"
            .to_string(),
    )
}

/// Refuses a key name that is not a plain, portable file stem.
///
/// The name becomes `NAME.key` and `NAME.pub` inside the key directory, so it must be usable
/// as one file name everywhere: a path separator would escape the directory, a hidden name
/// would be easy to miss, and the characters Windows reserves (`:*?"<>|`) or a control
/// character would produce a file some tools cannot address at all.
pub(crate) fn validate_key_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("keygen NAME must not be empty".to_string());
    }
    if name.starts_with('.') {
        return Err(format!(
            "keygen NAME '{name}' must be a plain file stem, not a hidden name"
        ));
    }
    if name.chars().any(|c| is_path_separator(c) || c == '\\') {
        return Err(format!(
            "keygen NAME '{name}' must be a plain file stem, without a path separator"
        ));
    }
    if name.chars().any(is_reserved_file_name_char) {
        return Err(format!(
            "keygen NAME '{name}' must not contain ':', '*', '?', '\"', '<', '>' or '|'"
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(format!(
            "keygen NAME '{name}' must not contain control characters"
        ));
    }
    Ok(())
}

/// Returns whether `c` is one of the characters Windows reserves in a file name.
fn is_reserved_file_name_char(c: char) -> bool {
    matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')
}

/// Returns whether `c` is this platform's path separator.
fn is_path_separator(c: char) -> bool {
    std::path::is_separator(c)
}

/// Ensures the default key directory exists with mode 0700.
///
/// Refuses a symlink and an existing directory that group or others can write to. Any
/// directory this call creates is appended to `created`, in creation order, so the caller can
/// remove it again when keygen is refused later.
pub(crate) fn ensure_key_directory(
    directory: &Path,
    created: &mut Vec<PathBuf>,
) -> Result<(), String> {
    match fs::symlink_metadata(directory) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(format!(
                "key directory '{}' is a symbolic link; refusing to use it",
                directory.display()
            ));
        }
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!(
                "key directory '{}' exists and is not a directory",
                directory.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            create_tracked(directory, Some(0o700), created)
                .map_err(|error| format!("cannot create '{}': {error}", directory.display()))?;
        }
        Err(error) => {
            return Err(format!(
                "cannot inspect '{}': {error}",
                directory.display()
            ));
        }
    }
    check_key_directory_permissions(directory)?;
    Ok(())
}

/// Refuses a key directory group or others can write to.
fn check_key_directory_permissions(directory: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let metadata = fs::metadata(directory)
            .map_err(|error| format!("cannot inspect '{}': {error}", directory.display()))?;
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o022 != 0 {
            return Err(format!(
                "key directory '{}' is writable by group or others (mode {mode:o}); run `chmod 700 '{}'`",
                directory.display(),
                directory.display()
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

/// Creates a directory and every missing parent, recording each new directory.
///
/// Only the final component is created with `mode`; parents keep the usual umask defaults.
pub(crate) fn create_tracked(
    directory: &Path,
    mode: Option<u32>,
    created: &mut Vec<PathBuf>,
) -> io::Result<()> {
    let mut missing = Vec::new();
    let mut current = Some(directory);
    while let Some(path) = current {
        if path.as_os_str().is_empty() {
            break;
        }
        match fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => break,
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("'{}' is not a directory", path.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(path.to_path_buf());
                current = path.parent();
            }
            Err(error) => return Err(error),
        }
    }
    for path in missing.iter().rev() {
        create_directory(path, if path == directory { mode } else { None })?;
        created.push(path.clone());
    }
    Ok(())
}

/// Creates one directory, with an explicit mode on Unix when given.
fn create_directory(path: &Path, mode: Option<u32>) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = fs::DirBuilder::new();
        if let Some(mode) = mode {
            builder.mode(mode);
        }
        builder.create(path)
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
        fs::create_dir(path)
    }
}

/// Removes the directories a failed keygen created, deepest first.
///
/// `fs::remove_dir` only removes empty directories, so a directory that received another
/// file is left alone. A removal error is ignored: this is cleanup after an error already
/// being reported.
pub(crate) fn remove_created_directories(created: &[PathBuf]) {
    for directory in created.iter().rev() {
        let _ = fs::remove_dir(directory);
    }
}

/// Returns the nearest directory at or above `path`'s parent that looks like a project root.
///
/// A project root is a directory holding `elephc.toml`, `composer.json` or `.git` (the last one
/// is often a file in a worktree, so existence is what counts). The warning fires when EITHER
/// the lexical key path or its resolved (canonical) location is inside a project:
///
/// - The resolved location is checked first. It is the canonical spelling of an existing key
///   (following a final-component symlink) or the canonical nearest existing ancestor of a
///   destination not created yet, so `/tmp/link -> /repo` is detected as inside the repository.
/// - The lexical spelling is checked second. A key symlinked out of a repository
///   (`/repo/release.key -> /tmp/release.key`) still names a key from inside `/repo`, so it
///   warns even though the resolved target is outside the project.
///
/// The returned path is canonicalized so both spellings name the same project directory.
pub(crate) fn project_root_for(path: &Path) -> Option<PathBuf> {
    let absolute = absolute_lexical(path)?;
    let parent = absolute.parent()?;
    let resolved = match fs::canonicalize(&absolute) {
        Ok(canonical) => canonical.parent().map(Path::to_path_buf),
        Err(_) => canonical_existing_ancestor(parent),
    };
    if let Some(root) = resolved.and_then(|start| project_root_above(&start)) {
        return Some(root);
    }
    project_root_above(parent)
}

/// Returns the nearest project root at or above `start`, with a canonical spelling.
///
/// Existence checks use `symlink_metadata` so a `.git` file (worktrees) counts, and the
/// match is canonicalized so a lexical path through `/var` and its `/private/var` target
/// return the same directory.
fn project_root_above(start: &Path) -> Option<PathBuf> {
    for directory in start.ancestors() {
        for marker in ["elephc.toml", "composer.json", ".git"] {
            if fs::symlink_metadata(directory.join(marker)).is_ok() {
                return Some(
                    fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf()),
                );
            }
        }
    }
    None
}

/// Makes `path` absolute without requiring it to exist.
fn absolute_lexical(path: &Path) -> Option<PathBuf> {
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    std::env::current_dir().ok().map(|cwd| cwd.join(path))
}

/// Resolves the deepest existing ancestor of `path`, following symbolic links.
///
/// Canonicalizing the first ancestor that exists is what makes the later ancestor walk
/// truthful: every component below it is missing, and every component above it is the real
/// directory a symlink points into.
fn canonical_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut current = path.to_path_buf();
    loop {
        match fs::canonicalize(&current) {
            Ok(canonical) => return Some(canonical),
            Err(_) => {
                let parent = current.parent()?;
                if parent.as_os_str().is_empty() {
                    return fs::canonicalize(".").ok();
                }
                current = parent.to_path_buf();
            }
        }
    }
}

/// Returns the sign-time warning when a private key file lives inside a project.
///
/// The key is "inside a project" when either its lexical path or its resolved location sits
/// under a project root (see `project_root_for`), so a key symlinked into or out of a
/// repository is warned about in both directions.
/// This is a warning, not an error: a CI mount can be inside the checkout on purpose, and the
/// key still signs. It names the key but never reads it.
pub(crate) fn inside_project_warning(key: &Path) -> Option<String> {
    project_root_for(key).map(|_| {
        format!(
            "{} the signing key '{}' is inside the project directory; keep private keys out of the repository",
            report::stderr_label(report::Status::Warning),
            key.display()
        )
    })
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins key-directory resolution, NAME validation, 0700 creation and refusals, and
    //! in-project detection.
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
            "elephc_key_location_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Returns an explicit environment with only the values given.
    fn env(
        key_dir: Option<&str>,
        xdg: Option<&str>,
        home: Option<&str>,
    ) -> KeyEnv {
        KeyEnv {
            key_dir: key_dir.map(str::to_string),
            xdg_config_home: xdg.map(str::to_string),
            home: home.map(str::to_string),
        }
    }

    /// ELEPHC_KEY_DIR wins, then an absolute XDG_CONFIG_HOME, then HOME.
    #[test]
    fn the_key_directory_has_a_fixed_precedence() {
        assert_eq!(
            key_directory(&env(Some("/keys"), Some("/xdg"), Some("/home/me")))
                .expect("key dir"),
            PathBuf::from("/keys")
        );
        assert_eq!(
            key_directory(&env(None, Some("/xdg"), Some("/home/me"))).expect("xdg"),
            PathBuf::from("/xdg/elephc/keys")
        );
        assert_eq!(
            key_directory(&env(None, Some("relative"), Some("/home/me"))).expect("home"),
            PathBuf::from("/home/me/.config/elephc/keys")
        );
        assert_eq!(
            key_directory(&env(None, None, Some("/home/me"))).expect("home only"),
            PathBuf::from("/home/me/.config/elephc/keys")
        );
        assert!(key_directory(&env(None, None, None)).is_err());
    }

    /// A NAME is a plain file stem, never a path, a hidden name or a reserved character.
    #[test]
    fn key_names_must_be_plain_file_stems() {
        assert!(validate_key_name("release").is_ok());
        assert!(validate_key_name("release-2026").is_ok());
        for invalid in ["", ".hidden", "dir/release", "dir\\release", ".."] {
            assert!(validate_key_name(invalid).is_err(), "{invalid} must be refused");
        }
        for invalid in [
            "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "a\nb", "a\tb", "a\u{7f}b",
        ] {
            assert!(
                validate_key_name(invalid).is_err(),
                "{invalid:?} must be refused"
            );
        }
    }

    /// A new key directory is created with mode 0700.
    #[test]
    fn a_new_key_directory_is_private() {
        let root = scratch("create");
        let directory = root.join("nested/keys");
        let mut created = Vec::new();
        ensure_key_directory(&directory, &mut created).expect("create key dir");
        assert!(directory.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&directory)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }
        remove_created_directories(&created);
        assert!(!directory.exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// An existing group- or world-writable key directory is refused with the chmod hint.
    #[test]
    fn a_writable_key_directory_is_refused() {
        let root = scratch("writable");
        let directory = root.join("keys");
        fs::create_dir(&directory).expect("create key dir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&directory, fs::Permissions::from_mode(0o777))
                .expect("chmod 0777");
        }
        #[cfg(unix)]
        {
            let error = ensure_key_directory(&directory, &mut Vec::new())
                .expect_err("writable directory must be refused");
            assert!(error.contains("chmod 700"), "{error}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// A symlinked key directory is refused.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_key_directory_is_refused() {
        let root = scratch("symlink-dir");
        let target = root.join("target");
        fs::create_dir(&target).expect("create target");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o700))
                .expect("chmod 0700");
        }
        let link = root.join("keys");
        std::os::unix::fs::symlink(&target, &link).expect("create symlink");
        let error = ensure_key_directory(&link, &mut Vec::new())
            .expect_err("symlink must be refused");
        assert!(error.contains("symbolic link"), "{error}");
        let _ = fs::remove_dir_all(&root);
    }

    /// A path below `elephc.toml`, `composer.json` or `.git` is detected as in-project.
    #[test]
    fn project_markers_are_detected_in_ancestors() {
        let root = scratch("project");
        let nested = root.join("sub/dir");
        fs::create_dir_all(&nested).expect("create nested");
        assert!(project_root_for(&nested.join("release.key")).is_none());
        for marker in ["elephc.toml", "composer.json", ".git"] {
            fs::write(root.join(marker), "").expect("write marker");
            assert_eq!(
                project_root_for(&nested.join("release.key")),
                Some(fs::canonicalize(&root).expect("canonical project")),
                "{marker}"
            );
            fs::remove_file(root.join(marker)).expect("remove marker");
        }
        let _ = fs::remove_dir_all(&root);
    }

    /// A key reached through a symlink into a project is detected as inside that project.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_key_path_is_detected_as_in_project() {
        let root = scratch("symlink-project");
        let project = root.join("project");
        let keys = project.join("keys");
        fs::create_dir_all(&keys).expect("create keys directory");
        fs::write(project.join(".git"), "").expect("write marker");
        let link = root.join("key-link");
        std::os::unix::fs::symlink(&keys, &link).expect("create symlink");
        let key = link.join("release.key");
        assert_eq!(
            project_root_for(&key),
            Some(fs::canonicalize(&project).expect("canonical project"))
        );
        assert!(
            inside_project_warning(&key).is_some(),
            "the symlinked key must still warn"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A key file symlinked to a key inside a project is detected as inside that project.
    #[cfg(unix)]
    #[test]
    fn a_key_file_symlink_into_a_project_is_detected() {
        let root = scratch("key-file-symlink");
        let project = root.join("project");
        fs::create_dir_all(&project).expect("create project");
        fs::write(project.join("composer.json"), "").expect("write marker");
        let target = project.join("release.key");
        fs::write(&target, "").expect("write target");
        let link = root.join("release.key");
        std::os::unix::fs::symlink(&target, &link).expect("create key symlink");
        assert_eq!(
            project_root_for(&link),
            Some(fs::canonicalize(&project).expect("canonical project"))
        );
        assert!(
            inside_project_warning(&link).is_some(),
            "the key file symlink must still warn"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// A key symlinked out of a project still warns: its lexical path is inside the project.
    #[cfg(unix)]
    #[test]
    fn a_key_symlink_inside_a_project_pointing_outside_still_warns() {
        let root = scratch("symlink-out-of-project");
        let project = root.join("project");
        let outside = root.join("outside");
        fs::create_dir_all(&project).expect("create project");
        fs::create_dir_all(&outside).expect("create outside directory");
        fs::write(project.join(".git"), "").expect("write marker");
        let target = outside.join("release.key");
        fs::write(&target, "").expect("write the outside key");
        let link = project.join("release.key");
        std::os::unix::fs::symlink(&target, &link).expect("create key symlink");
        assert_eq!(
            project_root_for(&link),
            Some(fs::canonicalize(&project).expect("canonical project")),
            "the lexical path is inside the project even though the target is outside"
        );
        assert!(
            inside_project_warning(&link).is_some(),
            "a key symlinked out of a project must still warn"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The sign-time warning names the key without reading it.
    #[test]
    fn the_inside_project_warning_names_the_key() {
        let root = scratch("warning");
        fs::create_dir_all(root.join(".git")).expect("create git dir");
        let key = root.join("release.key");
        let warning = inside_project_warning(&key).expect("in project");
        assert!(warning.contains(&key.display().to_string()), "{warning}");
        assert!(warning.contains("keep private keys out of the repository"), "{warning}");
        let _ = fs::remove_dir_all(&root);
    }
}
