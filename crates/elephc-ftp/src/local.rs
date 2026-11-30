//! Purpose:
//! The two local file operations the ftp prelude cannot express through PHP streams:
//! removing a failed download, and finding out why a local file did not open.
//!
//! Called from:
//! - `crate::abi::elephc_ftp_unlink` and `crate::abi::elephc_ftp_open_error`.
//!
//! Key details:
//! - A path is used as a file system path exactly as given, cut at its first NUL like
//!   every C string in php-src. A stream wrapper URL names no file here; the prelude
//!   only asks about plain paths.
//! - The failure probe never creates, truncates or blocks on anything. A write probe
//!   opens an existing file for writing and, for a missing file, checks the directory
//!   that would receive it.

use std::ffi::{CString, OsStr};
use std::fs::{File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::net::{cstr, errno};

/// Removes the file at `path`, ignoring every failure: php-src's `VCWD_UNLINK`.
pub(crate) fn remove(path: &[u8]) {
    let path = cstr(path);
    if path.is_empty() {
        return;
    }
    let _ = std::fs::remove_file(OsStr::from_bytes(path));
}

/// Returns the `errno` that keeps `path` from being opened, or `None` when the probe
/// finds nothing wrong.
///
/// `write` selects the access to test. For writing, a missing file is not a failure by
/// itself, because `fopen()` would create it: the answer is then whether its directory
/// exists and allows creating an entry.
pub(crate) fn open_failure(path: &[u8], write: bool) -> Option<i32> {
    let path = cstr(path);
    if path.is_empty() {
        return Some(libc::ENOENT);
    }
    let path = Path::new(OsStr::from_bytes(path));
    let attempt = if write {
        OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
    } else {
        File::open(path)
    };
    let code = match attempt {
        Ok(_) => return None,
        Err(error) => error.raw_os_error()?,
    };
    if !write || code != libc::ENOENT {
        return Some(code);
    }
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let directory = CString::new(directory.as_os_str().as_bytes()).ok()?;
    // SAFETY: `directory` is a valid NUL-terminated path for the duration of the call.
    if unsafe { libc::access(directory.as_ptr(), libc::W_OK | libc::X_OK) } == 0 {
        None
    } else {
        Some(errno())
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Tests for the local file helpers against a private temporary directory.
    //!
    //! Called from:
    //! - `cargo test -p elephc-ftp` through Rust's test harness.
    //!
    //! Key details:
    //! - The permission case is skipped for root, which no directory mode stops.

    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// Creates an empty directory unique to `name` and this process.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("elephc_ftp_local_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch directory");
        dir
    }

    /// Returns the bytes of a path for the byte-oriented helpers.
    fn raw(path: &Path) -> Vec<u8> {
        path.as_os_str().as_bytes().to_vec()
    }

    /// A read probe reports a missing file and accepts an existing one.
    #[test]
    fn read_probe_reports_a_missing_file() {
        let dir = scratch("read");
        let file = dir.join("present.txt");
        std::fs::write(&file, b"x").expect("write fixture");
        assert_eq!(open_failure(&raw(&file), false), None);
        assert_eq!(open_failure(&raw(&dir.join("absent.txt")), false), Some(libc::ENOENT));
        assert_eq!(open_failure(b"", false), Some(libc::ENOENT));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write probe accepts a file that could be created, creates nothing, and reports
    /// a missing directory or a directory in place of the file.
    #[test]
    fn write_probe_checks_the_directory_without_creating_the_file() {
        let dir = scratch("write");
        let wanted = dir.join("new.txt");
        assert_eq!(open_failure(&raw(&wanted), true), None);
        assert!(!wanted.exists(), "the probe must not create the file");
        assert_eq!(
            open_failure(&raw(&dir.join("missing").join("new.txt")), true),
            Some(libc::ENOENT)
        );
        assert_eq!(open_failure(&raw(&dir), true), Some(libc::EISDIR));
        let existing = dir.join("kept.txt");
        std::fs::write(&existing, b"content").expect("write fixture");
        assert_eq!(open_failure(&raw(&existing), true), None);
        assert_eq!(std::fs::read(&existing).expect("read fixture"), b"content");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A directory without write permission is reported as such for a new file.
    #[test]
    fn write_probe_reports_a_read_only_directory() {
        // SAFETY: `geteuid` has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let dir = scratch("readonly");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500))
            .expect("make the directory read-only");
        assert_eq!(open_failure(&raw(&dir.join("new.txt")), true), Some(libc::EACCES));
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .expect("restore the directory mode");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `remove` deletes a file and stays silent about one that is not there.
    #[test]
    fn remove_ignores_a_missing_file() {
        let dir = scratch("remove");
        let file = dir.join("partial.bin");
        std::fs::write(&file, b"x").expect("write fixture");
        remove(&raw(&file));
        assert!(!file.exists());
        remove(&raw(&file));
        remove(b"");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
