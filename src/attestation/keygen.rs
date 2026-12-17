//! Purpose:
//! Generates the ML-DSA-87 key pair used by build attestations and writes it in
//! the PKCS#8/SPKI PEM forms the `attest sign` and `attest verify` commands
//! already load.
//!
//! Called from:
//! - `crate::attestation::cli::run_keygen`.
//!
//! Key details:
//! - Without `--out`, the pair goes to the key directory from `crate::attestation::location`,
//!   named after NAME (default `release`).
//! - The private key is staged with 0600 permissions; the public key is normal
//!   output and is safe to publish.
//! - A private key inside a project (`elephc.toml`, `composer.json` or `.git` above it) is
//!   refused unless `--allow-in-project` is explicit.
//! - Both destinations are validated WITHOUT creating directories first, so a refusal leaves
//!   no empty directory behind (bead elephc-djdy.7); directories a failed write did create are
//!   removed again.
//! - Existing destinations are refused unless `--force` is explicit. Both key files are
//!   staged before either is installed, and without `--force` each install is a no-clobber
//!   hard link, so a destination that appeared after the preflight is never replaced.
//! - Key material is zeroized; no passphrases or OpenSSL shell-outs are used.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::location;
use super::{crypto, record, report};
use super::{EXIT_OK, EXIT_USAGE};

/// Generates one key pair and returns its process exit code.
pub(crate) fn run(
    name: Option<&str>,
    out: Option<&str>,
    public_out: Option<&str>,
    force: bool,
    allow_in_project: bool,
) -> i32 {
    let (private_path, public_path, key_directory) =
        match resolve_paths(name, out, public_out) {
            Ok(paths) => paths,
            Err(error) => {
                report::print_failure(
                    &error,
                    "pass --out <private.pem> and --public-out <public.pem>, or set ELEPHC_KEY_DIR",
                    &[],
                );
                return EXIT_USAGE;
            }
        };
    if record::same_destination(&private_path, &public_path) {
        report::print_failure(
            "the private and public key paths must differ",
            "choose distinct --out and --public-out paths",
            &[],
        );
        return EXIT_USAGE;
    }
    if !allow_in_project {
        if let Some(root) = location::project_root_for(&private_path) {
            let message = format!(
                "refusing to write the private key inside the project directory '{}'",
                root.display()
            );
            report::print_failure(
                &message,
                "generate the key outside the repository, or pass --allow-in-project",
                &[],
            );
            return EXIT_USAGE;
        }
    }
    if let Err(error) = ensure_absent(&private_path, force) {
        report::print_failure(&error, "pass --force to replace existing key files", &[]);
        return EXIT_USAGE;
    }
    if let Err(error) = ensure_absent(&public_path, force) {
        report::print_failure(&error, "pass --force to replace existing key files", &[]);
        return EXIT_USAGE;
    }
    if let Err(error) = validate_destination(&private_path) {
        report::print_failure(
            &error,
            "choose a writable path for the private and public key files",
            &[],
        );
        return EXIT_USAGE;
    }
    if let Err(error) = validate_destination(&public_path) {
        report::print_failure(
            &error,
            "choose a writable path for the private and public key files",
            &[],
        );
        return EXIT_USAGE;
    }
    let mut created = Vec::new();
    if let Some(directory) = &key_directory {
        if let Err(error) = location::ensure_key_directory(directory, &mut created) {
            report::print_failure(
                &error,
                "set ELEPHC_KEY_DIR to a private directory you own, or chmod 700 it",
                &[],
            );
            location::remove_created_directories(&created);
            return EXIT_USAGE;
        }
    }
    for destination in [&private_path, &public_path] {
        let Some(parent) = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        else {
            continue;
        };
        if let Err(error) = location::create_tracked(parent, None, &mut created) {
            let message = format!("cannot create '{}': {error}", parent.display());
            report::print_failure(
                &message,
                "choose a path inside a directory you can create",
                &[],
            );
            location::remove_created_directories(&created);
            return EXIT_USAGE;
        }
    }
    let key_id = match write_pair(&private_path, &public_path, force) {
        Ok(key_id) => key_id,
        Err(error) => {
            report::print_failure(
                &error,
                "choose a writable --out and --public-out path",
                &[],
            );
            location::remove_created_directories(&created);
            return EXIT_USAGE;
        }
    };
    println!(
        "{} Generated ML-DSA-87 key pair",
        report::stdout_label(report::Status::Verified)
    );
    println!("  {:<10} {} (0600)", "private", private_path.display());
    println!("  {:<10} {}", "public", public_path.display());
    println!("  {:<10} {}", "key id", report::abbreviate_key_id(&key_id));
    println!();
    println!("Add this to elephc.toml:");
    print!(
        "{}",
        configuration_snippet(&absolute(&private_path), &absolute(&public_path))
    );
    println!(
        "Publish the public key out-of-band and never commit the private key."
    );
    EXIT_OK
}

/// Resolves the private and public destinations and the default key directory, if used.
///
/// Without `--out`, NAME (default `release`) names the pair inside the key directory.
fn resolve_paths(
    name: Option<&str>,
    out: Option<&str>,
    public_out: Option<&str>,
) -> Result<(PathBuf, PathBuf, Option<PathBuf>), String> {
    if let Some(out) = out {
        let private = PathBuf::from(out);
        let public = public_out
            .map(PathBuf::from)
            .unwrap_or_else(|| public_path_for(&private));
        return Ok((private, public, None));
    }
    let name = name.unwrap_or("release");
    location::validate_key_name(name)?;
    let directory = location::key_directory(&location::KeyEnv::from_process())?;
    let private = directory.join(format!("{name}.key"));
    let public = public_out
        .map(PathBuf::from)
        .unwrap_or_else(|| directory.join(format!("{name}.pub")));
    Ok((private, public, Some(directory)))
}

/// Writes the generated pair to the two destinations and returns its key id.
///
/// Both files are staged before either is installed: a staging failure leaves neither
/// destination touched. Without `--force` each install is a no-clobber hard link, so a file
/// that appeared after the preflight is refused; with `--force` the existing atomic
/// temp-and-rename replacement is kept.
fn write_pair(
    private_path: &Path,
    public_path: &Path,
    force: bool,
) -> Result<String, String> {
    write_pair_with(private_path, public_path, force, || {})
}

/// Writes the pair, running `between_stages_and_install` after both files are staged.
///
/// The hook is how a test simulates a destination appearing between preflight and install
/// without racing a real second process.
fn write_pair_with<F: FnOnce()>(
    private_path: &Path,
    public_path: &Path,
    force: bool,
    between_stages_and_install: F,
) -> Result<String, String> {
    let key = crypto::PrivateKey::generate();
    let private_pem = key.to_pkcs8_pem()?;
    let public_pem = key.to_public_key_pem()?;
    let mut private = crate::pipeline::stage_artifact(
        private_path,
        private_pem.as_bytes(),
        Some(0o600),
    )
    .map_err(|error| {
        format!(
            "cannot stage private key '{}': {error}",
            private_path.display()
        )
    })?;
    let mut public = crate::pipeline::stage_public_artifact(public_path, public_pem.as_bytes())
        .map_err(|error| {
            format!(
                "cannot stage public key '{}': {error}",
                public_path.display()
            )
        })?;
    between_stages_and_install();
    if force {
        private.install_replacing(private_path).map_err(|error| {
            format!(
                "cannot write private key '{}': {error}",
                private_path.display()
            )
        })?;
        if let Err(error) = public.install_replacing(public_path) {
            // The replaced private key is the NEW one and the old one is already gone, so
            // deleting it here would leave no usable pair at all. Say exactly what survived
            // and what the public destination actually holds relative to the new key.
            let state = stale_public_state(private_path, public_path, &public_pem);
            return Err(format!(
                "cannot write public key '{}': {error}; {state}",
                public_path.display()
            ));
        }
    } else {
        private.install_new(private_path).map_err(|error| {
            format!(
                "cannot write private key '{}': {}",
                private_path.display(),
                install_failure(private_path, &error)
            )
        })?;
        let identity = installed_identity(private_path);
        if let Err(error) = public.install_new(public_path) {
            let state = cleanup_state(private_path, identity.as_ref());
            return Err(format!(
                "cannot write public key '{}': {}; {state}",
                public_path.display(),
                install_failure(public_path, &error)
            ));
        }
    }
    Ok(key.key_id())
}

/// What cleanup found when trying to remove the private key this attempt installed.
#[derive(Debug)]
enum InstalledKeyCleanup {
    /// No file identity could be captured, so ownership cannot be attributed.
    Unattributable,
    /// The file this attempt installed is gone.
    Removed,
    /// The path now names another process's file, which is left untouched.
    InodeMismatch,
    /// Our file is still at the path and could not be removed.
    RemovalFailed(io::Error),
}

/// One destination path rendered for a recovery message.
///
/// A destination that is valid UTF-8 is quoted as-is, so the message stays copy-pasteable. A
/// path that is not valid UTF-8 cannot be printed losslessly by `display()`, which replaces
/// the offending bytes with U+FFFD, so it is rendered with `Debug` (byte escapes) and flagged
/// so the message can say it is shown escaped.
struct RenderedPath {
    /// The path text to embed in a message, already quoted.
    text: String,
    /// Whether `text` is the escaped `Debug` spelling of a non-UTF-8 path.
    escaped: bool,
}

/// Renders one destination path, escaping it when it is not valid UTF-8.
fn rendered_path(path: &Path) -> RenderedPath {
    match path.to_str() {
        Some(text) => RenderedPath {
            text: format!("'{text}'"),
            escaped: false,
        },
        None => RenderedPath {
            text: format!("{path:?}"),
            escaped: true,
        },
    }
}

/// Describes what survived a `--force` run whose public install failed.
///
/// The replaced private key is this attempt's NEW key and the previous private key is
/// already gone, so removing it would leave no pair at all. The message therefore reports
/// the new private key, the actual state of the public destination and the exact rerun that
/// repairs the pair. The rerun is printed only when both destinations are valid UTF-8; a
/// path that is not valid UTF-8 is shown escaped instead, because a command printed with the
/// replacement characters of `display()` would repair the wrong pair.
fn stale_public_state(private_path: &Path, public_path: &Path, new_public_pem: &str) -> String {
    let private = rendered_path(private_path);
    let public = rendered_path(public_path);
    let state = public_key_state(public_path, new_public_pem);
    let advice = match rerun_command(private_path, public_path) {
        Some(command) => format!("rerun {command}"),
        None => "the destinations are not valid UTF-8, so pass them explicitly with --out and --public-out"
            .to_string(),
    };
    let escaped = if private.escaped || public.escaped {
        "; paths that are not valid UTF-8 are shown escaped"
    } else {
        ""
    };
    format!(
        "new private key installed at {}; {state}; {advice}{escaped}",
        private.text
    )
}

/// Describes what is at the public destination relative to the key this attempt generated.
///
/// A regular file is read and parsed, so the message never calls an unrelated file the
/// previous pair's key. Absent, non-regular and unreadable destinations are reported without
/// claiming anything about their contents when nothing could be read.
fn public_key_state(public_path: &Path, new_public_pem: &str) -> String {
    let public = rendered_path(public_path);
    match fs::symlink_metadata(public_path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            format!("no public key was installed at {}", public.text)
        }
        Ok(metadata) if !metadata.is_file() => format!(
            "{} is not a regular file, so the public key was not installed",
            public.text
        ),
        Ok(_) => describe_public_file(public_path, new_public_pem),
        Err(error) => format!(
            "{} could not be inspected ({error}), so its state is unknown",
            public.text
        ),
    }
}

/// Compares the regular file at the public destination with the key this attempt generated.
///
/// Reading is bounded by the shared attestation input helper, and the comparison is between
/// the parsed keys (their key ids derive from the encoded verifying-key bytes), so equivalent
/// PEM spellings with different whitespace or line endings still count as the same key. A read
/// failure says nothing about the contents, so it is reported as an unknown state instead of
/// as an invalid key; only contents that were read and then failed to parse are called that.
fn describe_public_file(public_path: &Path, new_public_pem: &str) -> String {
    let public = rendered_path(public_path);
    let Ok(new_key) = crypto::parse_public_key(new_public_pem) else {
        // Unreachable: the caller just encoded this key from the generated private key.
        return format!(
            "the public key encoded for the new private key could not be compared (it did not parse), so the state of {} is unknown",
            public.text
        );
    };
    let pem = match super::input::read_regular_string(public_path) {
        Ok(pem) => pem,
        Err(error) => {
            return format!(
                "{} could not be read ({error}), so its state is unknown",
                public.text
            );
        }
    };
    let Ok(existing) = crypto::parse_public_key(&pem) else {
        return not_a_public_key(public_path);
    };
    if existing.key_id() == new_key.key_id() {
        return format!(
            "the public key at {} matches the new private key (pair consistent)",
            public.text
        );
    }
    format!(
        "the public key at {} does not match the new private key (stale); its key id is {}",
        public.text,
        existing.key_id()
    )
}

/// Renders the state for a destination whose read contents are not a valid ML-DSA-87 public key.
fn not_a_public_key(public_path: &Path) -> String {
    format!(
        "a file exists at {} that is not a valid public key; it was not replaced",
        rendered_path(public_path).text
    )
}

/// Renders the exact `attest keygen` command that reproduces this run's destinations.
///
/// The destinations are this run's resolved paths, printed absolute and shell-quoted, so
/// the advice cannot fall back to the default NAME pair or key directory. `--allow-in-project`
/// is added only when the private key really is inside a project, matching the run that
/// produced the message. Returns `None` when either absolute destination is not valid UTF-8:
/// a shell command cannot reproduce such a path, so printing one would silently repair the
/// wrong pair.
fn rerun_command(private_path: &Path, public_path: &Path) -> Option<String> {
    let private = absolute(private_path);
    let public = absolute(public_path);
    let private_text = private.to_str()?;
    let public_text = public.to_str()?;
    let allow_in_project = if location::project_root_for(private_path).is_some() {
        " --allow-in-project"
    } else {
        ""
    };
    Some(format!(
        "elephc attest keygen --force --out {} --public-out {}{allow_in_project}",
        shell_quoted(private_text),
        shell_quoted(public_text)
    ))
}

/// Shell-quotes one path so the printed rerun command reproduces it verbatim.
///
/// Single quotes keep spaces and shell metacharacters literal; an embedded single quote is
/// closed, escaped and reopened (`'\''`). Callers only pass valid UTF-8, because a shell
/// command cannot reproduce a path that is not.
fn shell_quoted(path: &str) -> String {
    format!("'{}'", path.replace('\'', r"'\''"))
}

/// Describes what happened to the private key this attempt installed after the public
/// key failed.
///
/// On Unix the inode identity says whether the surviving file is ours. Where no identity
/// can be captured (non-Unix), the file cannot be attributed at all, so the message says
/// only that it was left in place instead of blaming another process.
fn cleanup_state(private_path: &Path, identity: Option<&FileIdentity>) -> String {
    cleanup_message(private_path, installed_cleanup(private_path, identity))
}

/// Removes this attempt's private key when an identity is available and classifies the
/// outcome, so cleanup can never report a removal failure as another process's file.
fn installed_cleanup(private_path: &Path, identity: Option<&FileIdentity>) -> InstalledKeyCleanup {
    match identity {
        Some(identity) => remove_installed(private_path, identity),
        None => InstalledKeyCleanup::Unattributable,
    }
}

/// Renders one cleanup outcome for the public-key failure message.
fn cleanup_message(private_path: &Path, outcome: InstalledKeyCleanup) -> String {
    match outcome {
        InstalledKeyCleanup::Unattributable => format!(
            "the private key at '{}' could not be confirmed as this attempt's and was left in place",
            private_path.display()
        ),
        InstalledKeyCleanup::Removed => "removed the new private key".to_string(),
        InstalledKeyCleanup::InodeMismatch => {
            "left the private key that another process wrote".to_string()
        }
        InstalledKeyCleanup::RemovalFailed(error) => format!(
            "the private key at '{}' could not be removed: {error}; it may be left behind",
            private_path.display()
        ),
    }
}

/// Renders one install failure, naming `--force` when the destination appeared.
fn install_failure(path: &Path, error: &io::Error) -> String {
    if error.kind() == io::ErrorKind::AlreadyExists {
        format!("'{}' already exists; use --force to replace it", path.display())
    } else {
        format!("cannot write '{}': {error}", path.display())
    }
}

/// One installed file's Unix device and inode, used to remove only a file this attempt wrote.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct FileIdentity {
    /// The filesystem device holding the installed file.
    device: u64,
    /// The inode identifying the installed file within that device.
    inode: u64,
}

/// Captures the identity of a file this attempt installed, when it can be inspected.
#[cfg(unix)]
fn installed_identity(path: &Path) -> Option<FileIdentity> {
    use std::os::unix::fs::MetadataExt as _;
    fs::metadata(path).ok().map(|metadata| FileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
    })
}

/// Removes `path` only when it still names the file this attempt installed, and classifies
/// why it was or was not removed.
#[cfg(unix)]
fn remove_installed(path: &Path, identity: &FileIdentity) -> InstalledKeyCleanup {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        // The file is already gone: nothing this attempt installed survives.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return InstalledKeyCleanup::Removed;
        }
        // The path exists but cannot be inspected, so it cannot be removed either.
        Err(error) => return InstalledKeyCleanup::RemovalFailed(error),
    };
    if metadata.dev() != identity.device || metadata.ino() != identity.inode {
        return InstalledKeyCleanup::InodeMismatch;
    }
    match fs::remove_file(path) {
        Ok(()) => InstalledKeyCleanup::Removed,
        Err(error) if error.kind() == io::ErrorKind::NotFound => InstalledKeyCleanup::Removed,
        Err(error) => InstalledKeyCleanup::RemovalFailed(error),
    }
}

/// Non-Unix platforms cannot name an inode, so cleanup never removes an installed file.
#[cfg(not(unix))]
#[derive(Clone, Copy)]
struct FileIdentity;

/// Non-Unix platforms never capture an inode identity.
#[cfg(not(unix))]
fn installed_identity(_path: &Path) -> Option<FileIdentity> {
    None
}

/// Non-Unix platforms never remove a file whose identity cannot be captured.
///
/// This path is unreachable in practice: no identity is ever captured here, so
/// `installed_cleanup` classifies the file as unattributable first.
#[cfg(not(unix))]
fn remove_installed(_path: &Path, _identity: &FileIdentity) -> InstalledKeyCleanup {
    InstalledKeyCleanup::Unattributable
}

/// Returns the default public path for a private key path.
fn public_path_for(private: &Path) -> PathBuf {
    if private.extension().and_then(|extension| extension.to_str()) == Some("key") {
        return private.with_extension("pub");
    }
    let mut name = private.as_os_str().to_os_string();
    name.push(".pub");
    PathBuf::from(name)
}

/// Checks that one destination can be written before either key file is replaced.
///
/// This never creates a directory: a missing destination is probed in its nearest existing
/// ancestor, so a later refusal cannot leave an empty parent behind.
fn validate_destination(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(format!(
            "'{}' is a symbolic link; refusing to replace it",
            path.display()
        )),
        Ok(metadata) if !metadata.is_file() => Err(format!(
            "'{}' exists and is not a regular file",
            path.display()
        )),
        Ok(_) => fs::OpenOptions::new()
            .write(true)
            .truncate(false)
            .open(path)
            .map(|_| ())
            .map_err(|error| format!("cannot write '{}': {error}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let directory = nearest_existing_directory(path)?;
            probe_writable(&directory)
        }
        Err(error) => Err(format!(
            "cannot inspect '{}': {error}",
            path.display()
        )),
    }
}

/// Returns the nearest existing ancestor directory of `path`, refusing a non-directory.
fn nearest_existing_directory(path: &Path) -> Result<PathBuf, String> {
    let mut current = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_path_buf();
    loop {
        match fs::metadata(&current) {
            Ok(metadata) if metadata.is_dir() => return Ok(current),
            Ok(_) => {
                return Err(format!(
                    "cannot create '{}': '{}' is not a directory",
                    path.display(),
                    current.display()
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(parent) = current.parent() else {
                    return Err(format!(
                        "cannot find a directory to create '{}'",
                        path.display()
                    ));
                };
                current = if parent.as_os_str().is_empty() {
                    PathBuf::from(".")
                } else {
                    parent.to_path_buf()
                };
            }
            Err(error) => {
                return Err(format!(
                    "cannot inspect '{}': {error}",
                    current.display()
                ));
            }
        }
    }
}

/// Probes whether a temporary file can be created in `directory`.
fn probe_writable(directory: &Path) -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let probe = directory.join(format!(
        ".elephc-keygen-probe-{}-{stamp}",
        std::process::id()
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => Err(format!("cannot write in '{}': {error}", directory.display())),
    }
}

/// Refuses an existing destination unless replacement was explicitly requested.
fn ensure_absent(path: &Path, force: bool) -> Result<(), String> {
    if force {
        return Ok(());
    }
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!(
            "'{}' already exists; use --force to replace it",
            path.display()
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "cannot inspect '{}': {error}",
            path.display()
        )),
    }
}

/// Returns an absolute spelling of `path` for the configuration snippet.
fn absolute(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|directory| directory.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

/// Serializes the `[attestation]` snippet printed after a successful generation.
///
/// The snippet is built with the TOML serializer instead of string formatting, so a path
/// containing a quote, a backslash or another character TOML escapes stays valid and reads
/// back as the exact path keygen wrote.
fn configuration_snippet(private: &Path, public: &Path) -> String {
    #[derive(serde::Serialize)]
    struct AttestationTable {
        key: String,
        trust: Vec<String>,
    }

    #[derive(serde::Serialize)]
    struct Manifest {
        attestation: AttestationTable,
    }

    let manifest = Manifest {
        attestation: AttestationTable {
            key: private.to_string_lossy().into_owned(),
            trust: vec![public.to_string_lossy().into_owned()],
        },
    };
    toml::to_string(&manifest).expect("a key path string always serializes to TOML")
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins keygen path derivation and replacement refusal, and the no-empty-directory
    //! guarantee of elephc-djdy.7.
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
            "elephc_keygen_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Returns a fresh ML-DSA-87 public key PEM for the destination-state tests.
    fn generated_public_pem() -> String {
        crypto::PrivateKey::generate()
            .to_public_key_pem()
            .expect("encode the generated public key")
    }

    /// Derives `build.pub` from `build.key` and appends otherwise.
    #[test]
    fn public_path_derivation_is_stable() {
        assert_eq!(
            public_path_for(Path::new("keys/build.key")),
            PathBuf::from("keys/build.pub")
        );
        assert_eq!(
            public_path_for(Path::new("keys/custom")),
            PathBuf::from("keys/custom.pub")
        );
    }

    /// Refuses an existing destination without `--force`.
    #[test]
    fn existing_destinations_are_refused() {
        let dir = scratch("exists");
        let path = dir.join("build.key");
        fs::write(&path, "occupied").expect("write existing file");
        assert!(ensure_absent(&path, false).is_err());
        assert!(ensure_absent(&path, true).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Refuses an unwritable public destination before writing the private key.
    #[test]
    fn unwritable_public_destination_does_not_leave_a_private_key() {
        let dir = scratch("public-dir");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::create_dir_all(&public).expect("create public directory");
        let code = run(
            None,
            Some(private.to_str().expect("private path")),
            Some(public.to_str().expect("public path")),
            true,
            false,
        );
        assert_eq!(code, EXIT_USAGE);
        assert!(
            !private.exists(),
            "the private key must not be written before the public destination is validated"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A refused public destination leaves no newly created parent directory behind (djdy.7).
    #[test]
    fn a_refused_destination_leaves_no_empty_parent_directory() {
        let dir = scratch("djdy7");
        let private = dir.join("new/private/build.key");
        let public = dir.join("blocked/build.pub");
        fs::create_dir_all(&public).expect("create blocking directory");
        assert!(
            validate_destination(&private).is_ok(),
            "a missing destination with a missing parent must validate without creating it"
        );
        assert!(
            !dir.join("new").exists(),
            "validation must not create the parent directory"
        );
        let error = validate_destination(&public).expect_err("a directory is not a file");
        assert!(error.contains("not a regular file"), "{error}");
        assert!(!dir.join("new").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A destination that appears after preflight is refused, and only our private key is
    /// removed; the file another process wrote survives untouched.
    #[test]
    fn a_public_destination_appearing_after_preflight_is_not_replaced() {
        let dir = scratch("public-race");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        let error = write_pair_with(&private, &public, false, || {
            fs::write(&public, b"other process").expect("plant the public destination");
        })
        .expect_err("the raced destination must be refused");
        assert!(error.contains("already exists"), "{error}");
        assert!(error.contains("--force"), "{error}");
        assert!(
            !private.exists(),
            "the private key this attempt installed must be removed"
        );
        assert_eq!(
            fs::read(&public).expect("planted public survives"),
            b"other process"
        );
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .expect("read scratch")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "staging files left behind: {leftovers:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// With no file identity, the cleanup message never blames another process.
    #[test]
    fn an_unattributable_private_key_is_left_in_place_without_blaming_another_process() {
        let state = cleanup_state(Path::new("/keys/release.key"), None);
        assert!(
            state.contains("could not be confirmed as this attempt's"),
            "{state}"
        );
        assert!(state.contains("/keys/release.key"), "{state}");
        assert!(!state.contains("another process"), "{state}");
    }

    /// A confirmed removal is reported without naming another process.
    #[test]
    fn cleanup_reports_a_removed_private_key() {
        let message = cleanup_message(Path::new("/keys/release.key"), InstalledKeyCleanup::Removed);
        assert_eq!(message, "removed the new private key");
    }

    /// Only a genuine inode mismatch is worded as another process's file.
    #[test]
    fn cleanup_reports_an_inode_mismatch_as_another_processes_file() {
        let message = cleanup_message(
            Path::new("/keys/release.key"),
            InstalledKeyCleanup::InodeMismatch,
        );
        assert_eq!(message, "left the private key that another process wrote");
    }

    /// A removal failure names our key and the I/O error as an unconfirmed leftover.
    #[test]
    fn cleanup_reports_a_removal_failure_with_the_error_and_path() {
        let error = io::Error::from(io::ErrorKind::PermissionDenied);
        let error_text = error.to_string();
        let message = cleanup_message(
            Path::new("/keys/release.key"),
            InstalledKeyCleanup::RemovalFailed(error),
        );
        assert!(message.contains("/keys/release.key"), "{message}");
        assert!(message.contains("could not be removed"), "{message}");
        assert!(message.contains(&error_text), "{message}");
        assert!(message.contains("may be left behind"), "{message}");
        assert!(!message.contains("another process"), "{message}");
    }

    /// A file another process replaced after installation is classified as an inode mismatch.
    #[cfg(unix)]
    #[test]
    fn a_replaced_private_key_is_an_inode_mismatch_not_a_removal_failure() {
        let dir = scratch("inode-mismatch");
        let private = dir.join("build.key");
        let replacement = dir.join("replacement.key");
        fs::write(&private, b"ours").expect("write our key");
        let identity = installed_identity(&private).expect("capture our key identity");
        fs::write(&replacement, b"theirs").expect("write another file");
        fs::rename(&replacement, &private).expect("replace our key");
        let outcome = installed_cleanup(&private, Some(&identity));
        assert!(
            matches!(outcome, InstalledKeyCleanup::InodeMismatch),
            "{outcome:?}"
        );
        assert_eq!(
            fs::read(&private).expect("the other file survives"),
            b"theirs"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A private destination that appears after preflight is refused and left alone.
    #[test]
    fn a_private_destination_appearing_after_preflight_is_left_alone() {
        let dir = scratch("private-race");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        let error = write_pair_with(&private, &public, false, || {
            fs::write(&private, b"other process").expect("plant the private destination");
        })
        .expect_err("the raced destination must be refused");
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            fs::read(&private).expect("planted private survives"),
            b"other process"
        );
        assert!(!public.exists(), "no public key must be installed");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A `--force` run whose public install fails keeps the NEW private key and names it.
    ///
    /// The old private key was already replaced, so deleting the new one would leave no
    /// usable pair at all; the message must report the surviving key, the destination that
    /// could not be installed, and the exact rerun for these paths.
    #[test]
    fn a_forced_run_keeps_the_new_private_key_when_the_public_install_fails() {
        let dir = scratch("force-public-failure");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        let error = write_pair_with(&private, &public, true, || {
            fs::create_dir(&public).expect("plant a directory at the public destination");
        })
        .expect_err("a public destination that cannot be replaced must fail");
        assert!(
            private.is_file(),
            "the new private key must survive a failed public install"
        );
        let private_pem = fs::read_to_string(&private).expect("read the surviving private key");
        let new_key = crypto::parse_private_key(&private_pem)
            .expect("the surviving key must still parse");
        let new_public_pem = new_key
            .to_public_key_pem()
            .expect("encode the surviving public key");
        assert!(
            error.contains(&stale_public_state(&private, &public, &new_public_pem)),
            "{error}"
        );
        assert!(
            error.contains("is not a regular file, so the public key was not installed"),
            "{error}"
        );
        assert!(
            error.contains("elephc attest keygen --force --out"),
            "{error}"
        );
        assert!(error.contains("--public-out"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// An absent public destination is reported as absent, not as a stale key.
    #[test]
    fn stale_public_state_reports_an_absent_public_key() {
        let dir = scratch("absent-public");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::write(&private, b"new private").expect("write the new private key");

        let state = stale_public_state(&private, &public, &generated_public_pem());
        assert!(
            state.contains(&format!(
                "no public key was installed at '{}'",
                public.display()
            )),
            "{state}"
        );
        assert!(!state.contains("stale"), "{state}");
        assert!(
            state.contains("elephc attest keygen --force --out"),
            "{state}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A destination that holds exactly the new public key is reported as a consistent pair.
    #[test]
    fn stale_public_state_reports_a_consistent_public_key() {
        let dir = scratch("consistent-public");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::write(&private, b"new private").expect("write the new private key");
        let new_public_pem = generated_public_pem();
        // The comparison is between parsed keys, so an equivalent CRLF spelling still matches.
        fs::write(&public, new_public_pem.replace('\n', "\r\n"))
            .expect("write the new public key");

        let state = stale_public_state(&private, &public, &new_public_pem);
        assert!(
            state.contains(&format!(
                "the public key at '{}' matches the new private key (pair consistent)",
                public.display()
            )),
            "{state}"
        );
        assert!(!state.contains("stale"), "{state}");
        assert!(
            state.contains("elephc attest keygen --force --out"),
            "{state}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A destination that holds a different ML-DSA-87 key is reported stale with its key id.
    #[test]
    fn stale_public_state_marks_a_different_public_key_as_stale() {
        let dir = scratch("stale-public");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::write(&private, b"new private").expect("write the new private key");
        let existing = crypto::PrivateKey::generate();
        let existing_id = existing.key_id();
        let existing_pem = existing
            .to_public_key_pem()
            .expect("encode the previous public key");
        fs::write(&public, &existing_pem).expect("write the previous public key");

        let state = stale_public_state(&private, &public, &generated_public_pem());
        assert!(
            state.contains(&format!(
                "the public key at '{}' does not match the new private key (stale)",
                public.display()
            )),
            "{state}"
        );
        assert!(state.contains(&existing_id), "{state}");
        assert!(
            state.contains("elephc attest keygen --force --out"),
            "{state}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A regular destination that is not a public key is never called the previous pair's key.
    #[test]
    fn stale_public_state_reports_a_file_that_is_not_a_public_key() {
        let dir = scratch("invalid-public");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::write(&private, b"new private").expect("write the new private key");
        fs::write(&public, b"old public").expect("write an unrelated file");

        let state = stale_public_state(&private, &public, &generated_public_pem());
        assert!(
            state.contains(&format!(
                "a file exists at '{}' that is not a valid public key; it was not replaced",
                public.display()
            )),
            "{state}"
        );
        assert!(!state.contains("stale"), "{state}");
        assert!(
            state.contains("elephc attest keygen --force --out"),
            "{state}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A non-regular public destination is reported as such, not as a stale key.
    #[test]
    fn stale_public_state_rejects_a_non_regular_public_destination() {
        let dir = scratch("directory-public");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::write(&private, b"new private").expect("write the new private key");
        fs::create_dir(&public).expect("plant a directory at the public destination");

        let state = stale_public_state(&private, &public, &generated_public_pem());
        assert!(
            state.contains("is not a regular file, so the public key was not installed"),
            "{state}"
        );
        assert!(!state.contains("stale"), "{state}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// An unparseable new public key is a comparison failure, not an invalid destination.
    ///
    /// `stale_public_state` always passes a freshly encoded key, so this branch is unreachable
    /// from the install path; the wording still must not blame the destination's contents.
    #[test]
    fn an_unparseable_new_public_key_does_not_blame_the_destination() {
        let dir = scratch("unparseable-new-key");
        let public = dir.join("build.pub");
        fs::write(&public, b"old public").expect("write the public destination");

        let state = describe_public_file(&public, "not a public key");
        assert!(state.contains("could not be compared"), "{state}");
        assert!(state.contains("so the state of"), "{state}");
        assert!(!state.contains("not a valid public key"), "{state}");
        assert!(state.contains(&format!("'{}'", public.display())), "{state}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// An unreadable public destination is reported as unknown, never as an invalid key.
    ///
    /// A read failure (here `EACCES`) says nothing about what the file holds, so the message
    /// must not claim the destination is not a public key. Root ignores the mode bits, so the
    /// assertion is skipped when the file is still readable after `chmod`.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_public_destination_reports_an_unknown_state() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = scratch("unreadable-public");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::write(&private, b"new private").expect("write the new private key");
        fs::write(&public, b"unreadable").expect("write the public destination");
        fs::set_permissions(&public, fs::Permissions::from_mode(0o000))
            .expect("make the public destination unreadable");
        if fs::read(&public).is_ok() {
            // Running as root: the mode bits deny nothing, so there is no state to assert.
            let _ = fs::remove_dir_all(&dir);
            return;
        }

        let state = stale_public_state(&private, &public, &generated_public_pem());
        assert!(
            state.contains(&format!("'{}' could not be read", public.display())),
            "{state}"
        );
        assert!(state.contains("so its state is unknown"), "{state}");
        assert!(!state.contains("not a valid public key"), "{state}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A destination that is not valid UTF-8 is shown escaped, and the message says so.
    ///
    /// `display()` would replace the invalid bytes with U+FFFD and print a path that does not
    /// exist, so the escaped `Debug` spelling is used instead. APFS rejects an invalid UTF-8
    /// filename, so this renders a destination that is deliberately absent.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_public_destination_is_shown_escaped() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;

        let dir = scratch("non-utf8-state");
        let private = dir.join("build.key");
        let public = dir.join(OsStr::from_bytes(b"build-\xff.pub"));
        fs::write(&private, b"new private").expect("write the new private key");

        let state = stale_public_state(&private, &public, &generated_public_pem());
        assert!(state.contains(&format!("{public:?}")), "{state}");
        assert!(state.contains("shown escaped"), "{state}");
        assert!(
            !state.contains('\u{fffd}'),
            "a lossy spelling must not appear: {state}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The rerun command always names this run's absolute, shell-quoted destinations.
    #[test]
    fn the_rerun_command_names_the_absolute_destinations() {
        let dir = scratch("rerun-command");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        fs::write(&private, b"new private").expect("write the new private key");

        let command =
            rerun_command(&private, &public).expect("both destinations are valid UTF-8");
        assert!(command.starts_with("elephc attest keygen --force --out '"), "{command}");
        assert!(
            command.contains(&format!("--public-out '{}'", absolute(&public).display())),
            "{command}"
        );
        assert!(
            command.contains(&format!("--out '{}'", absolute(&private).display())),
            "{command}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A non-UTF-8 destination never yields a copy-pasteable command.
    ///
    /// A command printed with replacement characters would silently point at a different
    /// path, so the advice asks for explicit `--out`/`--public-out` flags instead.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_destination_is_not_rendered_as_a_command() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;

        let dir = scratch("non-utf8-rerun");
        let utf8_private = dir.join("build.key");
        let utf8_public = dir.join("build.pub");
        fs::write(&utf8_private, b"new private").expect("write the new private key");
        let non_utf8_private = dir.join(OsStr::from_bytes(b"build-\xff.key"));
        let non_utf8_public = dir.join(OsStr::from_bytes(b"build-\xff.pub"));

        assert!(
            rerun_command(&non_utf8_private, &utf8_public).is_none(),
            "a non-UTF-8 private destination must not produce a command"
        );
        assert!(
            rerun_command(&utf8_private, &non_utf8_public).is_none(),
            "a non-UTF-8 public destination must not produce a command"
        );

        let state = stale_public_state(&non_utf8_private, &utf8_public, &generated_public_pem());
        assert!(
            state.contains("pass them explicitly with --out and --public-out"),
            "{state}"
        );
        assert!(!state.contains("elephc attest keygen"), "{state}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Shell quoting keeps spaces and escapes an embedded single quote.
    #[test]
    fn shell_quoting_keeps_awkward_paths_literal() {
        assert_eq!(
            shell_quoted("/keys/with space/release.pub"),
            "'/keys/with space/release.pub'"
        );
        assert_eq!(
            shell_quoted("/keys/o'brien.pub"),
            "'/keys/o'\\''brien.pub'"
        );
    }

    /// The printed `[attestation]` snippet escapes awkward paths and parses back exactly.
    #[test]
    fn the_configuration_snippet_escapes_awkward_paths() {
        let private = Path::new("/keys/odd \"release\" \\ path/release.key");
        let public = Path::new("/keys/odd \"release\" \\ path/release.pub");
        let snippet = configuration_snippet(private, public);
        let parsed: toml::Value = toml::from_str(&snippet).expect("the snippet must parse as TOML");
        let table = parsed
            .get("attestation")
            .and_then(toml::Value::as_table)
            .expect("the snippet must declare [attestation]");
        assert_eq!(
            table.get("key").and_then(toml::Value::as_str),
            Some(private.to_string_lossy().as_ref())
        );
        assert_eq!(
            table
                .get("trust")
                .and_then(toml::Value::as_array)
                .and_then(|trust| trust.first())
                .and_then(toml::Value::as_str),
            Some(public.to_string_lossy().as_ref())
        );
    }

    /// A refused `--force` run leaves both existing key files byte-identical.
    ///
    /// The private destination is validated by opening it for write, so a validation that
    /// truncated the file would destroy a usable key before the public destination was even
    /// inspected. The refusal here is a symlinked public destination, and both the existing
    /// private key and the link target must survive unchanged.
    #[cfg(unix)]
    #[test]
    fn a_refused_force_run_leaves_existing_key_files_untouched() {
        let dir = scratch("force-refused");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        let target = dir.join("elsewhere.pub");
        fs::write(&private, b"old private key").expect("write the existing private key");
        fs::write(&target, b"existing public target").expect("write the link target");
        std::os::unix::fs::symlink(&target, &public).expect("plant a symlinked public key");

        let code = run(
            None,
            Some(private.to_str().expect("private path")),
            Some(public.to_str().expect("public path")),
            true,
            false,
        );

        assert_eq!(code, EXIT_USAGE);
        assert_eq!(
            fs::read(&private).expect("read the existing private key"),
            b"old private key",
            "a refused --force run must not truncate the existing private key"
        );
        assert_eq!(
            fs::read(&target).expect("read the link target"),
            b"existing public target",
            "a refused --force run must leave the public link target alone"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Generates a pair that the existing key loader accepts.
    #[test]
    fn generated_pair_round_trips_through_the_loader() {
        let dir = scratch("roundtrip");
        let private = dir.join("build.key");
        let public = dir.join("build.pub");
        let key_id = write_pair(&private, &public, false).expect("generate pair");
        let private_pem = fs::read_to_string(&private).expect("read private");
        let public_pem = fs::read_to_string(&public).expect("read public");
        let private_key = crypto::parse_private_key(&private_pem).expect("parse private");
        let public_key = crypto::parse_public_key(&public_pem).expect("parse public");
        assert_eq!(private_key.key_id(), public_key.key_id());
        assert_eq!(key_id, public_key.key_id());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&private)
                .expect("private metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
