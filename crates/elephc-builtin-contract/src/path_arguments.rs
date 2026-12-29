//! Purpose:
//! Declares which string parameters of shared builtin contracts php hands to libc as C strings
//! (paths, commands, host names) and how php refuses an embedded NUL byte in each of them.
//!
//! Called from:
//! - `BuiltinContract::path_arguments()`.
//! - The compiler's shared registry lowering (`elephc::builtins::semantics`), which emits one
//!   NUL guard per declared argument for every call route into a registry builtin.
//! - The Magician dispatcher (`elephc_magician::interpreter::builtins::registry`), which applies
//!   the same policy once, before any builtin implementation runs.
//!
//! Key details:
//! - One table, two backends: the compiler and the eval interpreter must refuse the same
//!   arguments with the same message, so the fact lives in the neutral contract instead of in
//!   per-backend declarations.
//! - php throws `ValueError` for most of these builtins and answers `false` for the read-only
//!   queries (`file_exists`, `is_file`, `filesize`, `stat`, ...). Which one applies is a
//!   per-function php fact; check php before adding an entry.
//! - Entries are keyed by canonical builtin name (kept sorted so the table stays reviewable) and
//!   resolved through the stable `BuiltinId`.
//! - The message is built from the contract's own function and parameter names, never retyped.

use crate::{BuiltinContract, BuiltinId};

/// What a builtin does when a path-like string argument contains a NUL byte.
///
/// php hands such arguments to libc as C strings and refuses an embedded NUL before it can
/// truncate the name (null-byte injection: `is_file($p . ".png")` must not see `$p` cut short).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathNulPolicy {
    /// php throws `ValueError`: `<fn>(): Argument #N ($name) must not contain any null bytes`.
    Throw,
    /// php answers `false` and raises no exception (`file_exists`, `is_file`, `filesize`, ...).
    ReturnFalse,
}

/// One string argument of a builtin that must be checked for an embedded NUL byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathArgument {
    /// Zero-based position of the checked argument in the contract's parameter list.
    pub index: usize,
    /// Refusal php applies to this builtin.
    pub policy: PathNulPolicy,
    /// `(PHP_VERSION_ID threshold, parameter index)`: profiles older than the threshold name
    /// that other parameter in the `ValueError`.
    ///
    /// `hash_file()` checks `$filename` but php <= 8.5 reports `Argument #1 ($algo)`
    /// (php/php-src#23534, fixed in 8.6).
    pub legacy_report: Option<(i64, usize)>,
}

impl PathArgument {
    /// Declares an argument whose NUL byte throws php's `ValueError`.
    pub const fn throw(index: usize) -> Self {
        Self { index, policy: PathNulPolicy::Throw, legacy_report: None }
    }

    /// Declares an argument whose NUL byte makes the builtin answer `false`.
    pub const fn false_on_nul(index: usize) -> Self {
        Self { index, policy: PathNulPolicy::ReturnFalse, legacy_report: None }
    }

    /// Makes profiles older than `version_id` name the parameter at `reported` in the error.
    pub const fn reported_as_before(mut self, version_id: i64, reported: usize) -> Self {
        self.legacy_report = Some((version_id, reported));
        self
    }
}

/// The first argument throws `ValueError` on a NUL byte (`file_get_contents($filename)`).
const THROW_ARG_0: &[PathArgument] = &[PathArgument::throw(0)];

/// The second argument throws `ValueError` on a NUL byte (`clearstatcache(bool, $filename)`).
const THROW_ARG_1: &[PathArgument] = &[PathArgument::throw(1)];

/// The first two arguments throw `ValueError` on a NUL byte, checked in order (`rename($from, $to)`).
const THROW_ARGS_0_1: &[PathArgument] = &[PathArgument::throw(0), PathArgument::throw(1)];

/// The first argument makes the query answer `false` on a NUL byte (`is_file($filename)`).
const FALSE_ARG_0: &[PathArgument] = &[PathArgument::false_on_nul(0)];

/// `hash_file($algo, $filename)`: php <= 8.5 checks `$filename` but reports `Argument #1 ($algo)`.
const HASH_FILE: &[PathArgument] = &[PathArgument::throw(1).reported_as_before(80600, 0)];

/// One builtin's path-like arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PathArguments {
    /// Stable identity of the builtin contract.
    id: BuiltinId,
    /// Canonical builtin name used to keep this table reviewable and sorted.
    builtin: &'static str,
    /// Arguments in the order php checks them.
    arguments: &'static [PathArgument],
}

/// Builds one const record from a canonical builtin name.
const fn entry(builtin: &'static str, arguments: &'static [PathArgument]) -> PathArguments {
    PathArguments { id: BuiltinId::from_canonical_name(builtin), builtin, arguments }
}

/// Every builtin that refuses an embedded NUL byte, sorted by canonical name.
const PATH_ARGUMENTS: &[PathArguments] = &[
    entry("chdir", THROW_ARG_0),
    entry("chgrp", THROW_ARG_0),
    entry("chmod", THROW_ARG_0),
    entry("chown", THROW_ARG_0),
    entry("chroot", THROW_ARG_0),
    entry("clearstatcache", THROW_ARG_1),
    entry("copy", THROW_ARGS_0_1),
    entry("dir", THROW_ARG_0),
    entry("disk_free_space", THROW_ARG_0),
    entry("disk_total_space", THROW_ARG_0),
    entry("exec", THROW_ARG_0),
    entry("file", THROW_ARG_0),
    entry("file_exists", FALSE_ARG_0),
    entry("file_get_contents", THROW_ARG_0),
    entry("file_put_contents", THROW_ARG_0),
    entry("fileatime", FALSE_ARG_0),
    entry("filectime", FALSE_ARG_0),
    entry("filegroup", FALSE_ARG_0),
    entry("fileinode", FALSE_ARG_0),
    entry("filemtime", FALSE_ARG_0),
    entry("fileowner", FALSE_ARG_0),
    entry("fileperms", FALSE_ARG_0),
    entry("filesize", FALSE_ARG_0),
    entry("filetype", FALSE_ARG_0),
    entry("fnmatch", THROW_ARGS_0_1),
    entry("fopen", THROW_ARG_0),
    entry("fsockopen", FALSE_ARG_0),
    entry("gethostbyaddr", THROW_ARG_0),
    entry("gethostbyname", THROW_ARG_0),
    entry("getprotobyname", THROW_ARG_0),
    entry("getservbyname", THROW_ARGS_0_1),
    entry("getservbyport", THROW_ARG_1),
    entry("glob", THROW_ARG_0),
    entry("hash_file", HASH_FILE),
    entry("highlight_file", THROW_ARG_0),
    entry("is_dir", FALSE_ARG_0),
    entry("is_executable", FALSE_ARG_0),
    entry("is_file", FALSE_ARG_0),
    entry("is_link", FALSE_ARG_0),
    entry("is_readable", FALSE_ARG_0),
    entry("is_writable", FALSE_ARG_0),
    entry("is_writeable", FALSE_ARG_0),
    entry("lchgrp", THROW_ARG_0),
    entry("lchown", THROW_ARG_0),
    entry("link", THROW_ARGS_0_1),
    entry("linkinfo", THROW_ARG_0),
    entry("lstat", FALSE_ARG_0),
    entry("mkdir", THROW_ARG_0),
    entry("opendir", THROW_ARG_0),
    entry("parse_ini_file", THROW_ARG_0),
    entry("passthru", THROW_ARG_0),
    entry("pfsockopen", FALSE_ARG_0),
    entry("php_strip_whitespace", THROW_ARG_0),
    entry("popen", THROW_ARG_0),
    entry("readfile", THROW_ARG_0),
    entry("readlink", THROW_ARG_0),
    entry("realpath", THROW_ARG_0),
    entry("rename", THROW_ARGS_0_1),
    entry("rmdir", THROW_ARG_0),
    entry("scandir", THROW_ARG_0),
    entry("shell_exec", THROW_ARG_0),
    entry("show_source", THROW_ARG_0),
    entry("stat", FALSE_ARG_0),
    entry("stream_resolve_include_path", THROW_ARG_0),
    entry("stream_socket_client", FALSE_ARG_0),
    entry("stream_socket_server", FALSE_ARG_0),
    entry("symlink", THROW_ARGS_0_1),
    entry("system", THROW_ARG_0),
    entry("tempnam", THROW_ARGS_0_1),
    entry("touch", THROW_ARG_0),
    entry("unlink", THROW_ARG_0),
];

/// Returns the path-like arguments of one builtin, in the order php checks them.
pub(crate) fn arguments(id: BuiltinId) -> &'static [PathArgument] {
    PATH_ARGUMENTS
        .iter()
        .find(|entry| entry.id == id)
        .map_or(&[], |entry| entry.arguments)
}

/// Builds php's `<fn>(): Argument #N ($param) must not contain any null bytes` text.
///
/// `php_version_id` is the active profile's `PHP_VERSION_ID`; it only matters for the arguments
/// that carry a `legacy_report`.
pub fn path_nul_message(
    contract: &BuiltinContract,
    argument: &PathArgument,
    php_version_id: i64,
) -> String {
    let reported = match argument.legacy_report {
        Some((version_id, other)) if php_version_id < version_id => other,
        _ => argument.index,
    };
    let name = contract.params.get(reported).map_or("", |param| param.name);
    format!(
        "{}(): Argument #{} (${}) must not contain any null bytes",
        contract.name,
        reported + 1,
        name,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table is sorted, unique, resolves to real contracts and names real parameters.
    #[test]
    fn path_argument_table_is_sorted_and_names_real_parameters() {
        let mut previous: Option<&str> = None;
        for entry in PATH_ARGUMENTS {
            if let Some(previous) = previous {
                assert!(previous < entry.builtin, "{} is out of order", entry.builtin);
            }
            previous = Some(entry.builtin);
            let contract = crate::lookup(entry.builtin)
                .unwrap_or_else(|| panic!("{} has no contract", entry.builtin));
            assert_eq!(contract.id, entry.id);
            assert!(!entry.arguments.is_empty());
            for argument in entry.arguments {
                assert!(
                    argument.index < contract.params.len(),
                    "{} declares argument {} past its parameter list",
                    entry.builtin,
                    argument.index
                );
                if let Some((_, reported)) = argument.legacy_report {
                    assert!(reported < contract.params.len());
                }
            }
        }
    }

    /// The message follows the contract's names and the profile's reported parameter.
    #[test]
    fn message_uses_contract_names_and_profile_report() {
        let contract = crate::lookup("rename").unwrap();
        let second = contract.path_arguments()[1];
        assert_eq!(
            path_nul_message(contract, &second, 80500),
            "rename(): Argument #2 ($to) must not contain any null bytes"
        );
        let hash_file = crate::lookup("hash_file").unwrap();
        let argument = hash_file.path_arguments()[0];
        assert_eq!(
            path_nul_message(hash_file, &argument, 80500),
            "hash_file(): Argument #1 ($algo) must not contain any null bytes"
        );
        assert_eq!(
            path_nul_message(hash_file, &argument, 80600),
            "hash_file(): Argument #2 ($filename) must not contain any null bytes"
        );
    }
}
