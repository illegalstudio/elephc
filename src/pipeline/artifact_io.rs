//! Purpose:
//! One safe-creation policy for every file the compiler generates: refuse a symbolic-link
//! destination, and replace an existing artifact atomically rather than truncating it in
//! place.
//!
//! Called from:
//! - `crate::pipeline::compile()`, once, to validate every destination before any work runs.
//! - `crate::pipeline::backend` and `crate::source_map` for each artifact they write.
//!
//! Key details:
//! - Output paths are derived from the SOURCE FILENAME, so a checked-out tree controlled by
//!   someone else — an untrusted pull request, a shared build directory — chooses them. A
//!   symlink named `main.s`, `main.map`, `libmain.h` or `main.key` next to `main.php` used to
//!   make the compiler truncate and overwrite the symlink's target with the compiling user's
//!   permissions (issue #888).
//! - The check runs ONCE, up front, for every artifact including the ones an external
//!   assembler or linker writes, because refusing before any tool runs is the only way to
//!   cover destinations this process does not open itself.
//! - Writes this process performs go through [`write_artifact`], which creates a private
//!   temporary file in the destination's own directory and renames it over the target.
//!   `rename(2)` replaces a symlink rather than following it, so the window between the
//!   up-front check and the write is closed for these paths rather than merely narrowed.

use std::io;
use std::path::{Path, PathBuf};

use super::output::OutputPaths;

/// Which generated files the selected command will actually produce.
///
/// The validation below refuses a destination before any work runs, so it must describe the
/// run that is about to happen and no more: `--check` and `--emit-ir` produce none of these
/// files, and `--emit-asm` stops after the assembly. Checking a path the command will never
/// write turns an unrelated symlink or directory sitting at that name into a refusal of a
/// perfectly valid command.
pub(super) struct ArtifactPlan {
    assembly: bool,
    source_map: bool,
    /// The object file, the binary or library, its C header, and the probe-key sidecar —
    /// everything downstream of the assembler, which one flag decides together.
    linked: bool,
    probe_key: bool,
    /// The opt-in `<bin>.build.json` sidecar.
    record: bool,
}

impl ArtifactPlan {
    /// Derives the plan from the flags that decide where `compile()` stops.
    pub(super) fn for_run(
        check_only: bool,
        emit_ir: bool,
        emit_asm: bool,
        emit_source_map: bool,
        probe: bool,
        emit_record: bool,
    ) -> Self {
        // Both return before the backend stage runs, so nothing in `OutputPaths` is written.
        if check_only || emit_ir {
            return Self {
                assembly: false,
                source_map: false,
                linked: false,
                probe_key: false,
                record: false,
            };
        }
        let linked = !emit_asm;
        Self {
            assembly: true,
            source_map: emit_source_map,
            linked,
            probe_key: linked && probe,
            record: linked && emit_record,
        }
    }
}

/// Rejects every generated-artifact destination that is a symbolic link, or that exists as
/// something other than a regular file.
///
/// Returns the offending path and the reason, for a diagnostic the caller renders.
///
/// EXISTING REGULAR FILES ARE ALLOWED, and deliberately: recompiling over yesterday's
/// `main.s` is the normal case. What is refused is a destination whose write would land
/// somewhere else (a symlink) or would not be a file write at all (a directory, a FIFO, a
/// device node).
pub(super) fn reject_unsafe_destinations(
    paths: &OutputPaths,
    plan: &ArtifactPlan,
) -> Result<(), String> {
    for destination in planned_destinations(paths, plan) {
        reject_unsafe_destination(&destination.path)?;
    }
    Ok(())
}

/// Rejects a planned destination that resolves to the source file or to another destination.
///
/// `-o` accepts any path, including the source file (`-o app.php app.php`) and one of the
/// intermediates the build writes beside it (`-o app.o`, `-o app.s`). The assembler and the
/// linker would happily truncate those, so the collision is refused before any work runs.
pub(super) fn reject_colliding_destinations(
    paths: &OutputPaths,
    plan: &ArtifactPlan,
    source: &Path,
) -> Result<(), String> {
    let destinations = planned_destinations(paths, plan);
    for destination in &destinations {
        if same_file(&destination.path, source) {
            return Err(format!(
                "refusing to write the {} '{}': it is the source file '{}'; choose a \
                 different -o path",
                destination.label,
                destination.path.display(),
                source.display()
            ));
        }
    }
    for (index, destination) in destinations.iter().enumerate() {
        for other in &destinations[index + 1..] {
            if same_file(&destination.path, &other.path) {
                return Err(format!(
                    "refusing to write '{}': it is both the {} and the {} destination; \
                     choose a different -o path",
                    destination.path.display(),
                    destination.label,
                    other.label
                ));
            }
        }
    }
    Ok(())
}

/// Creates the parent directory of every linked artifact the selected command will write.
///
/// `-o build/app` and `-o build/libapp.so` are documented spellings; without this, the
/// assembler and linker fail with a raw `cannot open output file` message when `build/`
/// does not exist yet. Directories are only created for a plan that actually links, so
/// `--emit asm` and `--check` keep their no-write behavior.
pub(super) fn create_linked_destination_parents(
    paths: &OutputPaths,
    plan: &ArtifactPlan,
) -> Result<(), String> {
    if !plan.linked {
        return Ok(());
    }
    let mut linked: Vec<&Path> = vec![paths.bin.as_path()];
    if let Some(header) = paths.header.as_deref() {
        linked.push(header);
    }
    for path in linked {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(parent).map_err(|error| {
            format!(
                "cannot create the output directory '{}': {error}",
                parent.display()
            )
        })?;
    }
    Ok(())
}

/// One planned generated file and the label used in collision diagnostics.
pub(super) struct Destination {
    pub(super) path: PathBuf,
    pub(super) label: &'static str,
}

/// Returns the destinations the selected command will write, with a diagnostic label each.
pub(super) fn planned_destinations(
    paths: &OutputPaths,
    plan: &ArtifactPlan,
) -> Vec<Destination> {
    let mut destinations = Vec::new();
    if plan.assembly {
        destinations.push(Destination {
            path: paths.asm.clone(),
            label: "assembly",
        });
    }
    if plan.source_map {
        destinations.push(Destination {
            path: paths.source_map.clone(),
            label: "source map",
        });
    }
    if plan.linked {
        destinations.push(Destination {
            path: paths.obj.clone(),
            label: "object",
        });
        destinations.push(Destination {
            path: paths.bin.clone(),
            label: "binary",
        });
        if let Some(header) = paths.header.as_deref() {
            destinations.push(Destination {
                path: header.to_path_buf(),
                label: "header",
            });
        }
    }
    // The probe-key sidecar is derived from the binary path at write time rather than stored
    // in `OutputPaths`; it is an output-path symlink target like any other.
    if plan.probe_key {
        destinations.push(Destination {
            path: paths.bin.with_extension("key"),
            label: "probe key",
        });
    }
    if plan.record {
        destinations.push(Destination {
            path: crate::attestation::record::record_path(&paths.bin),
            label: "build record",
        });
    }
    destinations
}

/// Rejects a build-time attestation destination that is a symbolic link, the source file,
/// or one of the generated destinations this run will write.
///
/// The attestation is written after the link and is not part of `OutputPaths`, so it is
/// validated separately: `--attestation main.php` must never replace the source, and
/// `--attestation main.build.json` (or `main.o`, `main`, `main.s`, the header, or the
/// probe key) must not make the attestation and another output fight over one path.
pub(super) fn reject_attestation_destination(
    attestation: &Path,
    paths: &OutputPaths,
    plan: &ArtifactPlan,
    source: Option<&Path>,
) -> Result<(), String> {
    reject_unsafe_destination(attestation)?;
    if let Some(source) = source {
        if same_file(attestation, source) {
            return Err(format!(
                "refusing to write the attestation '{}': it is the source file '{}'; choose a \
                 different --attestation path",
                attestation.display(),
                source.display()
            ));
        }
    }
    for destination in planned_destinations(paths, plan) {
        if same_file(attestation, &destination.path) {
            return Err(format!(
                "refusing to write the attestation '{}': it is the {} destination; choose a \
                 different --attestation path",
                attestation.display(),
                destination.label
            ));
        }
    }
    Ok(())
}

/// Returns whether two paths name the same file, following symbolic links and hard links.
fn same_file(left: &Path, right: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if let (Ok(left_metadata), Ok(right_metadata)) =
            (std::fs::metadata(left), std::fs::metadata(right))
        {
            return left_metadata.dev() == right_metadata.dev()
                && left_metadata.ino() == right_metadata.ino();
        }
    }
    normalized(left) == normalized(right)
}

/// Resolves a path lexically for collisions when it does not exist yet.
fn normalized(path: &Path) -> PathBuf {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if let Ok(parent) = std::fs::canonicalize(parent) {
        if let Some(name) = path.file_name() {
            return parent.join(name);
        }
    }
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Rejects one destination that is a symlink or a non-regular existing file.
fn reject_unsafe_destination(path: &Path) -> Result<(), String> {
    // `symlink_metadata` does NOT follow the final component, which is the whole point:
    // `metadata` would report the TARGET's kind and happily call a symlink-to-a-regular-file
    // a regular file.
    //
    // ONLY `NotFound` MEANS "the write will create it". A permission error, an I/O error or
    // an `ELOOP` says the destination could not be inspected — treating those as absence
    // would let exactly the paths that cannot be vouched for through the check.
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "refusing to write the generated file '{}': its destination could not be \
                 inspected ({error})",
                path.display()
            ))
        }
    };
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "refusing to write the generated file '{}': it is a symbolic link, and writing \
             through it would overwrite its target",
            path.display()
        ));
    }
    if !metadata.file_type().is_file() {
        return Err(format!(
            "refusing to write the generated file '{}': it exists and is not a regular file",
            path.display()
        ));
    }
    Ok(())
}

/// Writes one generated artifact, replacing any existing regular file atomically.
///
/// Creates a private temporary file in the DESTINATION'S OWN DIRECTORY — so the rename is
/// within one filesystem and therefore atomic — with `O_CREAT | O_EXCL`, writes the bytes,
/// then renames it over the destination.
///
/// `rename(2)` REPLACES a symlink at the destination rather than following it, so a symlink
/// planted after [`reject_unsafe_destinations`] ran cannot redirect this write either. That
/// is what makes the up-front check a diagnostic rather than the safety mechanism for the
/// paths this process writes itself.
pub(crate) fn write_artifact(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_staged(path, bytes, None)
}

/// Writes one generated artifact that must never be readable by anyone but its owner.
///
/// The permissions are applied to the STAGED file, before the rename — so the bytes are
/// never reachable at the destination's well-known name under a permissive umask, not even
/// for the instant between creating the file and a `set_permissions` call afterwards. The
/// probe key is the monitoring HMAC credential and the `.key` path is derived from the
/// binary's, so on a shared build host that instant repeats on every rebuild.
///
/// The mode is assigned explicitly after creation, not merely requested at it: the umask
/// can only narrow an `OpenOptions::mode`, so the exact mode is restored on the open file
/// before a byte is written and the credential is never wider or narrower than `0600`.
pub(crate) fn write_private_artifact(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_staged(path, bytes, Some(0o600))
}

/// A fully written temporary file that has not yet been installed at its destination.
///
/// Key generation stages BOTH files first, then installs them, so a failure on the second
/// destination can remove exactly the first file this attempt created. Dropping the staged
/// value removes any temporary file still on disk.
pub(crate) struct StagedArtifact {
    temporary: PathBuf,
}

impl StagedArtifact {
    /// Installs this staged file at `destination` only when nothing exists there.
    ///
    /// `hard_link` fails with `AlreadyExists` when the destination appeared after the
    /// caller's preflight, which is what makes a concurrent keygen (or a planted file) a
    /// refusal instead of a silent replacement.
    ///
    /// `hard_link` is not available on every filesystem that accepts a build output
    /// (FAT/exFAT, some network mounts), so any OTHER link failure falls back to
    /// [`Self::install_by_create_new`], which is still a no-clobber install: first-time
    /// exports and key generation keep working there without ever replacing a file.
    pub(crate) fn install_new(&mut self, destination: &Path) -> io::Result<()> {
        self.install_new_with(destination, |from, to| std::fs::hard_link(from, to))
    }

    /// Installs this staged file with `link` as the no-clobber step.
    ///
    /// Takes the link step as a parameter so a test can make it fail with the error a
    /// filesystem without hard links returns (`EXDEV`/`EPERM`/`ENOTSUP`) and still
    /// exercise the fallback. `AlreadyExists` stays a refusal: it is the destination having
    /// appeared, not a missing capability.
    fn install_new_with<F>(&mut self, destination: &Path, link: F) -> io::Result<()>
    where
        F: FnOnce(&Path, &Path) -> io::Result<()>,
    {
        self.install_new_with_mode_probe(destination, link, read_effective_mode)
    }

    /// Installs this staged file, using `read_mode` as the effective-mode probe.
    ///
    /// The probe is a seam for tests: the production value is [`read_effective_mode`], and
    /// an injected probe can report a widened mode the way a filesystem without POSIX
    /// permissions does. It is a `Fn` because the fallback reads the mode back twice: once
    /// on the still-empty destination and once after the copy. Everything else — no-clobber
    /// behavior, error chaining, cleanup — is the same path production uses.
    fn install_new_with_mode_probe<F, M>(
        &mut self,
        destination: &Path,
        link: F,
        read_mode: M,
    ) -> io::Result<()>
    where
        F: FnOnce(&Path, &Path) -> io::Result<()>,
        M: Fn(&std::fs::File) -> io::Result<u32>,
    {
        match link(&self.temporary, destination) {
            Ok(()) => {
                let _ = std::fs::remove_file(&self.temporary);
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error),
            Err(link_error) => self.install_by_create_new(destination, link_error, read_mode),
        }
    }

    /// Copies this staged file into a brand-new destination and enforces the staged mode.
    ///
    /// `create_new` is the no-clobber step here, so an existing destination fails with
    /// `AlreadyExists` exactly like the hard link it replaces. On Unix the staged mode is
    /// applied through the handle and read back WHILE THE DESTINATION IS STILL EMPTY,
    /// before a single byte is copied: on a filesystem that does not enforce the mode
    /// (FAT/exFAT, some network mounts) the destination is wider from creation, so copying
    /// first would expose the artifact at its well-known name for the whole copy. A refused
    /// destination is removed, and the mode is verified once more after the copy as defense
    /// in depth. The bytes are copied from the staged file (the same bytes, already synced)
    /// and the destination is synced before the temporary is removed.
    ///
    /// THIS PATH IS NOT CRASH-ATOMIC, unlike the `rename(2)` the hard-link path relies on:
    /// a crash between `create_new` and the final sync leaves a truncated regular file at
    /// `destination`. A retry then fails with `AlreadyExists`; remove that partial file and
    /// install again.
    ///
    /// When this fails, the returned error keeps its kind and carries the hard-link failure
    /// that made the fallback necessary as its source, so the original cause is never lost.
    fn install_by_create_new<M>(
        &self,
        destination: &Path,
        link_error: io::Error,
        read_mode: M,
    ) -> io::Result<()>
    where
        M: Fn(&std::fs::File) -> io::Result<u32>,
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        let required_mode = {
            use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};

            let staged = match std::fs::metadata(&self.temporary) {
                Ok(staged) => staged,
                Err(error) => return Err(fallback_failed(destination, link_error, error)),
            };
            let mode = staged.permissions().mode() & 0o7777;
            // The creation mode is the staged mode; the empty destination is verified below
            // before a byte is copied, so the bytes are never reachable at the destination's
            // name under a mode that grants group or other read/write access.
            options.mode(mode);
            Some(mode)
        };
        #[cfg(not(unix))]
        let required_mode: Option<u32> = None;

        let mut installed = match options.open(destination) {
            Ok(file) => file,
            Err(error) => return Err(fallback_failed(destination, link_error, error)),
        };
        #[cfg(unix)]
        if let Some(required) = required_mode {
            // The gate only means something before the copy: a filesystem that widens the
            // mode is refused while the destination is still empty, so no artifact byte is
            // ever on disk under it.
            if let Err(error) = apply_and_verify_mode(&installed, required, &read_mode) {
                remove_if_ours(destination, &installed);
                return Err(fallback_failed(destination, link_error, error));
            }
        }
        let copied = std::fs::File::open(&self.temporary)
            .and_then(|mut staged| io::copy(&mut staged, &mut installed))
            .and_then(|_| installed.sync_all());
        if let Err(error) = copied {
            // The destination did not exist a moment ago, so a partial copy is this
            // attempt's own file and must not be left behind as a plausible artifact.
            remove_if_ours(destination, &installed);
            return Err(fallback_failed(destination, link_error, error));
        }
        #[cfg(unix)]
        if let Some(required) = required_mode {
            // Defense in depth: a filesystem that changed its mind between the pre-copy
            // check and here is still refused instead of leaving a wider artifact behind.
            if let Err(error) = apply_and_verify_mode(&installed, required, &read_mode) {
                remove_if_ours(destination, &installed);
                return Err(fallback_failed(destination, link_error, error));
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (required_mode, &read_mode);
        }
        drop(installed);
        let _ = std::fs::remove_file(&self.temporary);
        Ok(())
    }

    /// Installs this staged file at `destination`, replacing any existing regular file.
    pub(crate) fn install_replacing(&mut self, destination: &Path) -> io::Result<()> {
        std::fs::rename(&self.temporary, destination)
    }
}

impl Drop for StagedArtifact {
    /// Removes a staging file that was never installed; a missing one is already gone.
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.temporary);
    }
}

/// Reads the mode currently effective for an open artifact.
///
/// On Unix this is an `fstat` of the handle, so it reports what the filesystem stored rather
/// than what was requested. Other platforms have no POSIX mode to report.
fn read_effective_mode(file: &std::fs::File) -> io::Result<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        return Ok(file.metadata()?.permissions().mode() & 0o7777);
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(0)
    }
}

/// Applies the exact staged mode to an open destination and requires no wider access.
///
/// `read_mode` reads back the mode the filesystem actually reports for the handle. A
/// filesystem that cannot store POSIX permissions may accept the mode change and still
/// report something wider, which is refused rather than trusted.
///
/// The gate refuses only group or other READ or WRITE access the staged mode did not
/// grant. Filesystems without POSIX permissions (FAT/exFAT, some network mounts) commonly
/// report every file as executable; extra execute bits cannot make a public artifact
/// readable to anyone who could not already read it, so they are tolerated instead of
/// breaking `.pub` keys and in-toto statements on the very filesystems this fallback
/// targets.
#[cfg(unix)]
fn apply_and_verify_mode<M>(
    installed: &std::fs::File,
    required: u32,
    read_mode: &M,
) -> io::Result<()>
where
    M: Fn(&std::fs::File) -> io::Result<u32>,
{
    use std::os::unix::fs::PermissionsExt as _;

    installed.set_permissions(std::fs::Permissions::from_mode(required))?;
    let effective = read_mode(installed)?;
    if (effective & !required) & 0o066 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "the filesystem does not enforce the required permissions: mode {required:04o} \
                 was requested and {effective:04o} is effective, which grants group or other \
                 read or write access the staged mode did not"
            ),
        ));
    }
    Ok(())
}

/// The two failures behind a failed `create_new` fallback, kept as a real error chain.
///
/// The [`io::Error`] returned to callers keeps the I/O failure's kind and this type's
/// `Display`, and `source()` is the hard-link error that made the fallback necessary, so a
/// caller that matches on the kind and a caller that walks the chain both see their part.
struct FallbackError {
    destination: PathBuf,
    failure: io::Error,
    link: io::Error,
}

impl std::fmt::Display for FallbackError {
    /// Names the destination and both failures.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "cannot install '{}' without replacing an existing file: the no-clobber hard link \
             failed ({}), and the create_new fallback failed too ({})",
            self.destination.display(),
            self.link,
            self.failure
        )
    }
}

impl std::fmt::Debug for FallbackError {
    /// Renders both failures so a `Debug` print never hides the chained cause.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, formatter)
    }
}

impl std::error::Error for FallbackError {
    /// Returns the hard-link failure, the reason the fallback path ran at all.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.link)
    }
}

/// Builds the error for a failed `create_new` fallback.
///
/// The fallback error's kind is the I/O failure's kind, so callers that match on
/// `AlreadyExists` keep working; the hard-link failure that made the fallback necessary is
/// the returned error's `source()`, so the original cause is never masked.
fn fallback_failed(destination: &Path, link_error: io::Error, failure: io::Error) -> io::Error {
    io::Error::new(
        failure.kind(),
        FallbackError {
            destination: destination.to_path_buf(),
            failure,
            link: link_error,
        },
    )
}

/// Removes `path` only when it still names the file held open by `handle`.
///
/// The destination was ours when it was created, but this runs after an I/O or permission
/// failure, and a concurrent process may have replaced it in the meantime. On Unix the
/// directory entry's device/inode pair must match the open handle before unlinking, so a
/// swapped-in file is left untouched. Other platforms have no device/inode pair to compare,
/// so removal there is best effort: the file this process created is removed, but a
/// concurrent replacement cannot be distinguished from it.
///
/// A residual window stays open between the identity check and the `unlink`: an attacker
/// with write access to the directory can swap the file after the check, and the unlink
/// then removes their file. The impact is bounded — it can only delete a name inside a
/// directory the attacker can already write to, never expose or corrupt anything else, and
/// the failure the caller reports is unchanged.
fn remove_if_ours(path: &Path, handle: &std::fs::File) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;

        let (Ok(ours), Ok(named)) = (handle.metadata(), std::fs::symlink_metadata(path)) else {
            return;
        };
        if ours.dev() != named.dev() || ours.ino() != named.ino() {
            return;
        }
    }
    #[cfg(not(unix))]
    let _ = handle;
    let _ = std::fs::remove_file(path);
}

/// Stages one file for a later install, creating a private temporary sibling.
///
/// The bytes and `mode` are applied to the temporary file before it reaches the
/// destination, so a private key is never visible at its final name with a permissive mode.
///
/// `mode` is assigned explicitly after the create: `OpenOptions::mode` is umask-filtered, so
/// a restrictive umask (`077`) would otherwise stage a file more private than requested and
/// the create_new fallback would refuse it on a filesystem that reports every file as `0755`
/// (see [`apply_and_verify_mode`]). The chmod runs before a byte is written, so the file is
/// never reachable with a mode other than the requested one.
///
/// On Unix the mode is then READ BACK from the staged handle before a single byte is
/// written, and a filesystem that reports group or other read/write access the requested
/// mode did not grant is a refusal: the staging file is removed and no artifact reaches the
/// destination. That gate runs here, on the shared staged file, so both install paths — the
/// no-clobber hard link ([`StagedArtifact::install_new`]) and the replacement rename
/// ([`StagedArtifact::install_replacing`]) — inherit it and can never install bytes that were
/// staged under a widened mode.
pub(crate) fn stage_artifact(
    path: &Path,
    bytes: &[u8],
    mode: Option<u32>,
) -> io::Result<StagedArtifact> {
    stage_artifact_with_mode_probe(path, bytes, mode, read_effective_mode)
}

/// Stages one file, using `read_mode` as the effective-mode probe.
///
/// The probe is a seam for tests: the production value is [`read_effective_mode`], and an
/// injected probe can report a widened mode the way a filesystem without POSIX permissions
/// does. The refusal removes the staging file, so nothing is left for either install path.
fn stage_artifact_with_mode_probe<M>(
    path: &Path,
    bytes: &[u8],
    mode: Option<u32>,
    read_mode: M,
) -> io::Result<StagedArtifact>
where
    M: Fn(&std::fs::File) -> io::Result<u32>,
{
    use std::io::Write;

    let directory = path.parent().unwrap_or(Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("artifact");
    let temporary = unique_temporary_path(directory, file_name);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        if let Some(mode) = mode {
            options.mode(mode);
        }
    }
    let mut file = options.open(&temporary)?;
    #[cfg(unix)]
    if let Some(mode) = mode {
        // The gate runs on the EMPTY staged handle, so a filesystem that widens the mode is
        // refused before any artifact byte exists on disk.
        if let Err(error) = apply_and_verify_mode(&file, mode, &read_mode) {
            drop(file);
            let _ = std::fs::remove_file(&temporary);
            return Err(error);
        }
    }
    #[cfg(not(unix))]
    {
        // Other platforms have no POSIX mode to assign or verify.
        let _ = (mode, &read_mode);
    }
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(StagedArtifact { temporary })
}

/// Stages one PUBLIC artifact for a later no-clobber install, with mode `0644`.
///
/// `attest keygen`'s public key and `attest verify --in-toto`'s statement are meant to be
/// readable, so their mode is stated explicitly instead of left to the umask. Without it a
/// restrictive umask (`077`) stages them `0600`, and [`StagedArtifact::install_new`]'s
/// create_new fallback refuses that on a filesystem (FAT/exFAT, some network mounts) which
/// reports every file as `0755`: the widened group/other READ bit is not one the staged
/// mode granted.
pub(crate) fn stage_public_artifact(path: &Path, bytes: &[u8]) -> io::Result<StagedArtifact> {
    stage_artifact(path, bytes, Some(0o644))
}

/// Stages, writes, syncs and renames one artifact, optionally with an explicit creation mode.
fn write_staged(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    let mut staged = stage_artifact(path, bytes, mode)?;
    staged.install_replacing(path)
}

/// Builds an unpredictable sibling path for the staged write.
///
/// The pid alone would be guessable, and a guessable staging name in a shared directory is
/// the same defect this module exists to fix — so the process id is mixed with a
/// monotonically increasing counter and the current time, and `O_EXCL` at the open is what
/// actually decides the race.
fn unique_temporary_path(directory: &Path, file_name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.subsec_nanos() as u64)
        .unwrap_or(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    directory.join(format!(
        ".{}.elephc-{}-{}-{}.tmp",
        file_name,
        std::process::id(),
        nanos,
        unique
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an empty scratch directory for one test.
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "elephc-artifact-io-{}-{}-{:?}",
            tag,
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch must be creatable");
        dir
    }

    /// Builds the error a filesystem without hard links reports, portably.
    ///
    /// The fallback runs on any non-`AlreadyExists` link failure, so the tests do not need
    /// a real `EXDEV` and must not depend on a Unix-only errno constant.
    fn no_hard_links() -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "hard links are not supported here",
        )
    }

    /// Lists the staging files left in `dir`, for cleanup assertions.
    fn staging_files(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("scratch must be readable")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect()
    }

    /// Issue #888: a symlink at a generated-artifact path is refused, and its target is left
    /// alone.
    #[test]
    fn a_symlink_destination_is_refused() {
        let dir = scratch("symlink");
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"original").expect("victim must be writable");
        let planted = dir.join("main.s");
        std::os::unix::fs::symlink(&victim, &planted).expect("symlink must be creatable");

        let error = reject_unsafe_destination(&planted).expect_err("a symlink must be refused");
        assert!(error.contains("symbolic link"), "diagnostic was {error:?}");
        assert_eq!(
            std::fs::read(&victim).expect("victim must be readable"),
            b"original"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A destination that exists as a DIRECTORY (or any non-regular file) is refused too.
    #[test]
    fn a_non_regular_destination_is_refused() {
        let dir = scratch("nonregular");
        let occupied = dir.join("main.map");
        std::fs::create_dir(&occupied).expect("directory must be creatable");

        let error =
            reject_unsafe_destination(&occupied).expect_err("a directory must be refused");
        assert!(error.contains("not a regular file"), "diagnostic was {error:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A missing destination and an existing REGULAR file are both accepted: creating an
    /// artifact and recompiling over one are the normal cases.
    #[test]
    fn missing_and_regular_destinations_are_accepted() {
        let dir = scratch("regular");
        let fresh = dir.join("libmain.h");
        reject_unsafe_destination(&fresh).expect("a missing destination must be accepted");

        std::fs::write(&fresh, b"old").expect("artifact must be writable");
        reject_unsafe_destination(&fresh).expect("an existing regular file must be accepted");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `write_artifact` replaces an existing regular file and leaves no staging file behind.
    #[test]
    fn writing_replaces_an_existing_artifact_and_cleans_up() {
        let dir = scratch("replace");
        let artifact = dir.join("main.key");
        std::fs::write(&artifact, b"stale").expect("artifact must be writable");

        write_artifact(&artifact, b"fresh").expect("write must succeed");

        assert_eq!(
            std::fs::read(&artifact).expect("artifact must be readable"),
            b"fresh"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .expect("scratch must be readable")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "staging files left behind: {leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A filesystem without hard links still installs a first-time destination.
    ///
    /// FAT/exFAT and some network mounts fail `hard_link` for reasons that have nothing to
    /// do with the destination existing; the `create_new` fallback must install the staged
    /// bytes exactly as the link path would, including the staged mode. The mode assertion
    /// is exact because the fallback now applies the staged mode and refuses a widened one.
    #[cfg(unix)]
    #[test]
    fn a_hard_link_failure_falls_back_to_create_new() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = scratch("link-fallback");
        let destination = dir.join("release.key");
        let mut staged =
            stage_artifact(&destination, b"fallback bytes", Some(0o600)).expect("stage");
        staged
            .install_new_with(&destination, |_, _| Err(no_hard_links()))
            .expect("the fallback must install the staged bytes");

        assert_eq!(
            std::fs::read(&destination).expect("destination must be readable"),
            b"fallback bytes"
        );
        let mode = std::fs::metadata(&destination)
            .expect("destination must exist")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(mode, 0o600, "the exact staged mode must be applied: {mode:o}");
        let leftovers = staging_files(&dir);
        assert!(leftovers.is_empty(), "staging files left behind: {leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The `create_new` fallback is still a no-clobber install, not a replacement, and its
    /// error names the hard-link failure that made the fallback necessary.
    #[test]
    fn the_create_new_fallback_refuses_an_existing_destination() {
        let dir = scratch("link-fallback-existing");
        let destination = dir.join("release.key");
        std::fs::write(&destination, b"already here").expect("plant the destination");
        let mut staged = stage_artifact(&destination, b"staged bytes", None).expect("stage");
        let error = staged
            .install_new_with(&destination, |_, _| Err(no_hard_links()))
            .expect_err("an existing destination must still be refused");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        let message = error.to_string();
        assert!(
            message.contains("hard links are not supported here"),
            "the hard-link failure must be chained: {message:?}"
        );
        assert_eq!(
            std::fs::read(&destination).expect("destination must be readable"),
            b"already here"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A private key whose filesystem reports group/other read access is refused before a
    /// byte is copied: the destination is still empty when the refusal happens, its own file
    /// is removed, and the hard-link failure is still named in the diagnostic.
    ///
    /// The widened mode is injected through the read-back seam: FAT/exFAT and some network
    /// mounts accept a mode change and still report something wider, which this path must
    /// never treat as a successful private-key install.
    #[cfg(unix)]
    #[test]
    fn the_create_new_fallback_refuses_a_widened_mode() {
        let observed_len = std::cell::Cell::new(None);
        let dir = scratch("link-fallback-widened");
        let destination = dir.join("release.key");
        let mut staged = stage_artifact(&destination, b"private", Some(0o600)).expect("stage");
        let error = staged
            .install_new_with_mode_probe(&destination, |_, _| Err(no_hard_links()), |handle| {
                observed_len.set(Some(
                    handle
                        .metadata()
                        .expect("the empty destination must be stat-able")
                        .len(),
                ));
                Ok(0o644)
            })
            .expect_err("a filesystem that widens the mode must be refused");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            observed_len.get(),
            Some(0),
            "the gate must refuse the EMPTY destination, before any artifact byte is copied"
        );
        let message = error.to_string();
        assert!(
            message.contains("does not enforce the required permissions"),
            "diagnostic was {message:?}"
        );
        assert!(
            message.contains("hard links are not supported here"),
            "the hard-link failure must be chained: {message:?}"
        );
        assert!(
            !destination.exists(),
            "the refused file must not be left at the destination"
        );
        drop(staged);
        let leftovers = staging_files(&dir);
        assert!(leftovers.is_empty(), "staging files left behind: {leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A widened mode is refused while the staged file is still empty, before any byte is
    /// written, and the staging file is removed.
    ///
    /// This is the gate both install paths inherit: a hard-link install would carry the
    /// staged inode and a rename install would carry the staged file, so refusing at stage
    /// time is what keeps a private key from landing readable on a filesystem that cannot
    /// enforce the requested mode.
    #[cfg(unix)]
    #[test]
    fn staging_refuses_a_widened_mode_before_any_byte_is_written() {
        let observed_len = std::cell::Cell::new(None);
        let dir = scratch("stage-widened");
        let destination = dir.join("release.key");
        let error = match stage_artifact_with_mode_probe(
            &destination,
            b"private key material",
            Some(0o600),
            |handle| {
                observed_len.set(Some(
                    handle
                        .metadata()
                        .expect("the staged file must be stat-able")
                        .len(),
                ));
                Ok(0o640)
            },
        ) {
            Ok(_) => panic!("a filesystem that widens the mode must be refused at stage time"),
            Err(error) => error,
        };
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            observed_len.get(),
            Some(0),
            "the gate must run on the EMPTY staged file, before any artifact byte is written"
        );
        assert!(
            error
                .to_string()
                .contains("does not enforce the required permissions"),
            "diagnostic was {error}"
        );
        assert!(
            !destination.exists(),
            "a refused stage must not reach the destination"
        );
        assert!(
            staging_files(&dir).is_empty(),
            "a refused stage must remove its staging file"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A public artifact whose filesystem reports extra execute bits still installs.
    ///
    /// FAT/exFAT and some network mounts report every file as executable. That cannot make a
    /// `.pub` key or an in-toto statement readable by anyone who could not already read it,
    /// so the gate tolerates execute bits it did not grant and refuses only group or other
    /// read or write access.
    #[cfg(unix)]
    #[test]
    fn the_create_new_fallback_accepts_a_public_artifact_with_extra_exec_bits() {
        let dir = scratch("link-fallback-public");
        let destination = dir.join("release.pub");
        let mut staged = stage_public_artifact(&destination, b"public key").expect("stage");
        staged
            .install_new_with_mode_probe(&destination, |_, _| Err(no_hard_links()), |_| Ok(0o755))
            .expect("a public artifact must install despite the wider execute bits");

        assert_eq!(
            std::fs::read(&destination).expect("destination must be readable"),
            b"public key"
        );
        let leftovers = staging_files(&dir);
        assert!(leftovers.is_empty(), "staging files left behind: {leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A public artifact staged under a restrictive umask is exactly `0644` and installs.
    ///
    /// The umask is process-global and this suite runs tests in parallel threads, so the
    /// restrictive umask is applied inside a child harness process rather than racing the
    /// rest of the module. The mode must be assigned after the create: `OpenOptions::mode`
    /// is umask-filtered, so `0644` becomes `0600` under `077`, and the create_new fallback
    /// then refuses it on a filesystem (FAT/exFAT, some network mounts) that reports every
    /// file as `0755` — the widened group/other READ bits are ones the staged mode never
    /// granted. Private keys must keep their `0600` mode under the same umask.
    #[cfg(unix)]
    #[test]
    fn a_public_artifact_staged_under_a_restrictive_umask_is_exactly_0644() {
        use std::os::unix::fs::PermissionsExt as _;

        const PROBE: &str = "ELEPHC_ARTIFACT_IO_UMASK_PROBE";
        const TEST_NAME: &str = "a_public_artifact_staged_under_a_restrictive_umask_is_exactly_0644";
        if std::env::var(PROBE).as_deref() != Ok(TEST_NAME) {
            let output = std::process::Command::new(
                std::env::current_exe().expect("the test executable path must be known"),
            )
            .args([TEST_NAME, "--nocapture", "--test-threads=1"])
            .env(PROBE, TEST_NAME)
            .output()
            .expect("spawn the isolated restrictive-umask probe");
            assert!(
                output.status.success(),
                "isolated restrictive-umask probe failed:\n{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "the child must run exactly the probe test, stdout was:\n{}",
                String::from_utf8_lossy(&output.stdout)
            );
            return;
        }

        let dir = scratch("umask-public");
        let destination = dir.join("release.pub");
        let previous_umask = unsafe { libc::umask(0o077) };
        let mut staged = stage_public_artifact(&destination, b"public key")
            .expect("the public artifact must stage");
        let staged_mode = std::fs::metadata(&staged.temporary)
            .expect("the staged file must be stat-able")
            .permissions()
            .mode()
            & 0o7777;
        unsafe { libc::umask(previous_umask) };
        assert_eq!(
            staged_mode, 0o644,
            "a public artifact must be staged exactly 0644, not narrowed by the umask"
        );

        staged
            .install_new_with_mode_probe(&destination, |_, _| Err(no_hard_links()), |_| Ok(0o755))
            .expect("a 0644 public artifact must install on a filesystem that reports 0755");
        let installed_mode = std::fs::metadata(&destination)
            .expect("the destination must exist")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(installed_mode, 0o644, "the installed mode must stay 0644");

        let private_destination = dir.join("release.key");
        let previous_umask = unsafe { libc::umask(0o077) };
        let mut private = stage_artifact(&private_destination, b"private key", Some(0o600))
            .expect("the private artifact must stage");
        let private_mode = std::fs::metadata(&private.temporary)
            .expect("the staged private file must be stat-able")
            .permissions()
            .mode()
            & 0o7777;
        unsafe { libc::umask(previous_umask) };
        assert_eq!(private_mode, 0o600, "a private key must stay 0600");
        private
            .install_new(&private_destination)
            .expect("the private key must install");
        let installed_private_mode = std::fs::metadata(&private_destination)
            .expect("the private destination must exist")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(
            installed_private_mode, 0o600,
            "a private key must stay 0600 at its destination"
        );

        let leftovers = staging_files(&dir);
        assert!(leftovers.is_empty(), "staging files left behind: {leftovers:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Cleanup after a refused install unlinks only the file this attempt created.
    ///
    /// The probe swaps the destination for another process's file before failing, so the
    /// device/inode check must leave that replacement intact rather than deleting whatever
    /// now sits at the path. The refusal runs before the copy, so the moved file — this
    /// attempt's own, still empty — is what the identity check declines to follow.
    #[cfg(unix)]
    #[test]
    fn the_create_new_fallback_removes_only_its_own_file() {
        let dir = scratch("link-fallback-swapped");
        let destination = dir.join("release.key");
        let moved = dir.join("moved-by-test");
        let mut staged = stage_artifact(&destination, b"staged", Some(0o600)).expect("stage");
        let swapped = destination.clone();
        let moved_clone = moved.clone();
        let error = staged
            .install_new_with_mode_probe(&destination, |_, _| Err(no_hard_links()), move |_| {
                std::fs::rename(&swapped, &moved_clone).expect("our file must be movable");
                std::fs::write(&swapped, b"someone else").expect("replacement must be writable");
                Ok(0o666)
            })
            .expect_err("the widened mode must be refused");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            std::fs::read(&destination).expect("the replacement must survive"),
            b"someone else",
            "cleanup must not unlink a file this attempt did not create"
        );
        assert_eq!(
            std::fs::read(&moved).expect("our refused file must remain"),
            b"",
            "the refusal ran before the copy, so this attempt's file is still empty"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The fallback error keeps the I/O kind and carries the hard-link failure as its
    /// `source()`, so a caller that matches on the kind and a caller that walks the chain
    /// both see their part.
    #[test]
    fn the_create_new_fallback_error_chains_the_hard_link_failure() {
        let dir = scratch("link-fallback-source");
        let destination = dir.join("release.key");
        std::fs::write(&destination, b"already here").expect("plant the destination");
        let mut staged = stage_artifact(&destination, b"staged", None).expect("stage");
        let error = staged
            .install_new_with(&destination, |_, _| Err(no_hard_links()))
            .expect_err("an existing destination must be refused");
        assert_eq!(
            error.kind(),
            io::ErrorKind::AlreadyExists,
            "the hard link's kind must survive the wrap"
        );
        let fallback = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<FallbackError>())
            .expect("the fallback error must remain behind the io error");
        let source = std::error::Error::source(fallback)
            .expect("the hard-link failure must be the error's source");
        assert_eq!(
            source.to_string(),
            "hard links are not supported here",
            "source() must be the hard-link failure itself"
        );
        assert!(
            error.to_string().contains("hard links are not supported here"),
            "Display must still name both failures: {error}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A destination that cannot be INSPECTED is refused, not waved through.
    ///
    /// Treating every `symlink_metadata` failure as absence let a path whose kind is
    /// unknown — a permission error, an I/O error, a symlink loop — reach the write or the
    /// external tool unchecked. `ELOOP` is the one such failure a test can produce
    /// portably, and it is also the most pointed: a symlink cycle is precisely a
    /// destination that is a symlink.
    #[test]
    fn an_uninspectable_destination_is_refused() {
        let dir = scratch("eloop");
        let looped = dir.join("main.s");
        std::os::unix::fs::symlink(&looped, &looped).expect("self-link must be creatable");

        let error =
            reject_unsafe_destination(&looped).expect_err("an unreadable destination is refused");
        assert!(
            error.contains("could not be inspected") || error.contains("symbolic link"),
            "diagnostic was {error:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The probe key is created owner-only BEFORE it reaches its well-known name, so a
    /// permissive umask never exposes the monitoring credential even briefly.
    #[test]
    fn a_private_artifact_is_never_group_or_world_readable() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch("private");
        let sidecar = dir.join("main.key");

        write_private_artifact(&sidecar, b"0123456789abcdef").expect("write must succeed");

        let mode = std::fs::metadata(&sidecar)
            .expect("key must exist")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode & 0o077, 0, "key is reachable by others: {mode:o}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A command validates the destinations it will WRITE and no others.
    ///
    /// `--check` and `--emit-ir` return before the backend runs, and `--emit-asm` stops
    /// after the assembly, so an unrelated symlink at `main`, `main.o` or `main.key` must
    /// not refuse any of them.
    #[test]
    fn validation_covers_only_the_artifacts_the_command_produces() {
        let dir = scratch("plan");
        let paths = OutputPaths {
            asm: dir.join("main.s"),
            obj: dir.join("main.o"),
            bin: dir.join("main"),
            source_map: dir.join("main.map"),
            header: None,
        };
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"original").expect("victim must be writable");
        for planted in ["main.o", "main", "main.key"] {
            std::os::unix::fs::symlink(&victim, dir.join(planted))
                .expect("symlink must be creatable");
        }

        let check = ArtifactPlan::for_run(true, false, false, true, true, false);
        reject_unsafe_destinations(&paths, &check)
            .expect("--check writes nothing and must not be refused");
        let ir = ArtifactPlan::for_run(false, true, false, true, true, false);
        reject_unsafe_destinations(&paths, &ir)
            .expect("--emit-ir writes none of these and must not be refused");
        let asm = ArtifactPlan::for_run(false, false, true, false, true, false);
        reject_unsafe_destinations(&paths, &asm)
            .expect("--emit-asm writes only the assembly and must not be refused");

        // The full build does reach all of them, and is refused.
        let full = ArtifactPlan::for_run(false, false, false, true, true, true);
        reject_unsafe_destinations(&paths, &full)
            .expect_err("a full build must still refuse the planted symlinks");

        // A build without monitoring writes no key, so a symlink at `main.key` alone is
        // not its problem: remove the two it does write and it must pass.
        std::fs::remove_file(dir.join("main.o")).expect("planted link must be removable");
        std::fs::remove_file(dir.join("main")).expect("planted link must be removable");
        let unmonitored = ArtifactPlan::for_run(false, false, false, true, false, false);
        reject_unsafe_destinations(&paths, &unmonitored)
            .expect("a build with no probe key must ignore a symlink at the key path");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Even if a symlink appears AFTER the up-front check, the write replaces the link
    /// itself rather than following it — `rename(2)`'s own guarantee.
    #[test]
    fn writing_replaces_a_symlink_instead_of_following_it() {
        let dir = scratch("rename");
        let victim = dir.join("victim.txt");
        std::fs::write(&victim, b"original").expect("victim must be writable");
        let planted = dir.join("main.s");
        std::os::unix::fs::symlink(&victim, &planted).expect("symlink must be creatable");

        write_artifact(&planted, b"generated").expect("write must succeed");

        assert_eq!(
            std::fs::read(&victim).expect("victim must be readable"),
            b"original",
            "the symlink target must be untouched"
        );
        assert!(
            !std::fs::symlink_metadata(&planted)
                .expect("destination must exist")
                .file_type()
                .is_symlink(),
            "the symlink itself must have been replaced"
        );
        assert_eq!(
            std::fs::read(&planted).expect("artifact must be readable"),
            b"generated"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `-o` pointing at the source file is refused before the linker can replace it.
    #[test]
    fn output_matching_the_source_file_is_refused() {
        let dir = scratch("collide-source");
        let source = dir.join("main.php");
        std::fs::write(&source, b"<?php echo 1;\n").expect("source must be writable");
        let paths = OutputPaths {
            asm: dir.join("main.s"),
            obj: dir.join("main.o"),
            bin: source.clone(),
            source_map: dir.join("main.map"),
            header: None,
        };
        let plan = ArtifactPlan::for_run(false, false, false, false, false, false);
        let error = reject_colliding_destinations(&paths, &plan, &source)
            .expect_err("the binary must not replace its source");
        assert!(error.contains("source file"), "diagnostic was {error:?}");
        assert_eq!(
            std::fs::read(&source).expect("source must survive"),
            b"<?php echo 1;\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `-o` pointing at the object or assembly intermediate is refused too.
    #[test]
    fn output_matching_an_intermediate_is_refused() {
        let dir = scratch("collide-object");
        let source = dir.join("main.php");
        std::fs::write(&source, b"<?php echo 1;\n").expect("source must be writable");
        let paths = OutputPaths {
            asm: dir.join("main.s"),
            obj: dir.join("main.o"),
            bin: dir.join("main.o"),
            source_map: dir.join("main.map"),
            header: None,
        };
        let plan = ArtifactPlan::for_run(false, false, false, false, false, false);
        let error = reject_colliding_destinations(&paths, &plan, &source)
            .expect_err("the binary must not share the object path");
        assert!(
            error.contains("both the object and the binary destination"),
            "diagnostic was {error:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A nested `-o build/app` creates the parent directory before any tool runs.
    #[test]
    fn linked_output_parent_directories_are_created() {
        let dir = scratch("create-parent");
        let nested = dir.join("build");
        let paths = OutputPaths {
            asm: dir.join("main.s"),
            obj: dir.join("main.o"),
            bin: nested.join("app"),
            source_map: dir.join("main.map"),
            header: None,
        };
        let plan = ArtifactPlan::for_run(false, false, false, false, false, false);
        create_linked_destination_parents(&paths, &plan).expect("parent must be creatable");
        assert!(nested.is_dir(), "the output directory must exist");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
