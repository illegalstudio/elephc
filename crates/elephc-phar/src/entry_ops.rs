//! Purpose:
//! php 8.5.10's name handling for the `Phar`/`PharData` ArrayAccess methods and `delete()`,
//! which take a name as written, never folded as a `phar://` URL is: `offsetGet()`'s
//! `phar_get_entry_info_dir()` check and its `PharFileInfo`, `offsetSet()` and
//! `addFromString()` through `phar_get_or_create_entry_data()`, and the exact manifest key that
//! `offsetUnset()` and `delete()` remove; the directory refusals of `PharFileInfo`'s
//! `getContent()`, `setMetadata()` and `delMetadata()`; and the exact record lookup of php's
//! `zip://` wrapper, which the fileinfo prelude's `zip://archive#dir/` emulation asks.
//!
//! Called from:
//! - `crate::ffi_archive::elephc_phar_entry_op()`, behind the synthetic `offsetGet()`,
//!   `offsetSet()`, `addFromString()`, `offsetUnset()` and `delete()` bodies, and the
//!   fileinfo prelude's `zip://` reader.
//!
//! Key details:
//! - A request is one op byte, the archive path, a NUL, the name and, for a write, a NUL and
//!   the contents. The methods refuse a NUL in a name and the constructor one in the path, as
//!   php does, so the first two NULs split it. A `PharFileInfo` request carries the object's
//!   `phar://` URL in place of the archive path and, for a metadata write, the verb as name.
//! - An answer is `.` and its payload, or `!`, the exception class (`B` for
//!   `BadMethodCallException`, `R` for `RuntimeException`) and php's message, or empty when a
//!   write fails where php would throw its unmodeled `PharException`.
//! - Messages name the archive as php does, by its absolute path with `.` and `..` folded.

use super::*;

/// The answer to a request that succeeded, with its payload.
fn answer_ok(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![b'.'];
    out.extend_from_slice(payload);
    out
}

/// The answer to a request php refuses with a `BadMethodCallException` carrying `message`.
fn answer_bad_method(message: &[u8]) -> Vec<u8> {
    let mut out = b"!B".to_vec();
    out.extend_from_slice(message);
    out
}

/// The answer to a request php refuses with a `RuntimeException` carrying `message`.
fn answer_runtime(message: &[u8]) -> Vec<u8> {
    let mut out = b"!R".to_vec();
    out.extend_from_slice(message);
    out
}

/// Joins byte pieces into one message.
fn message(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// Runs one ArrayAccess, `delete()` or record lookup request (see the module notes for its
/// layout) and returns its answer.
pub fn entry_op(request: &[u8]) -> Vec<u8> {
    let Some((&op, rest)) = request.split_first() else {
        return Vec::new();
    };
    let mut parts = rest.splitn(3, |&byte| byte == 0);
    let archive = parts.next().unwrap_or_default();
    let name = parts.next().unwrap_or_default();
    let contents = parts.next().unwrap_or_default();
    match op {
        b'g' => offset_get(archive, name),
        b's' => offset_set(archive, name, contents),
        b'a' => add_file(archive, name, contents),
        b'u' => offset_unset(archive, name),
        b'd' => delete(archive, name),
        b'r' => holds_record(archive, name),
        b'c' => file_info_content(archive),
        b'm' => file_info_metadata_write(archive, name),
        _ => Vec::new(),
    }
}

/// What the entry of a `PharFileInfo` is to php 8.5.10's `phar_get_entry_info_dir()` with
/// directories allowed: a manifest record (the one php's loader keeps) and whether it is a
/// directory, a temporary directory (no record, but a record below the name), or nothing.
enum FileInfoEntry {
    Record { directory: bool },
    Temporary,
    Missing,
}

/// Resolves the `phar://` URL of a `PharFileInfo` to the archive's name in php's messages, the
/// entry name (folded as the reader folds it) and what that entry is; `None` when the URL does
/// not name an archive or a valid entry name, or the archive does not load.
fn file_info_entry(url: &[u8]) -> Option<(Vec<u8>, Vec<u8>, FileInfoEntry)> {
    let (archive, internal) = split_archive_entry(strip_phar_scheme(url)?)?;
    let name = php_open_entry_name(&internal)?.to_vec();
    let names = load_manifest_names(archive)?;
    let entry = match names.iter().find(|(key, _)| *key == name) {
        Some(&(_, directory)) => FileInfoEntry::Record { directory },
        None if is_virtual_dir(&names, &name) => FileInfoEntry::Temporary,
        None => FileInfoEntry::Missing,
    };
    Some((php_archive_fname(archive), name, entry))
}

/// `PharFileInfo::getContent()`'s directory refusal: a directory record or a temporary
/// directory throws php's `BadMethodCallException`; anything else answers `.` and is read as
/// the `phar://` reader reads it.
fn file_info_content(url: &[u8]) -> Vec<u8> {
    match file_info_entry(url) {
        Some((fname, name, FileInfoEntry::Record { directory: true } | FileInfoEntry::Temporary)) => {
            answer_bad_method(&message(&[
                b"phar error: Cannot retrieve contents, \"",
                &name,
                b"\" in phar \"",
                &fname,
                b"\" is a directory",
            ]))
        }
        _ => answer_ok(b""),
    }
}

/// `PharFileInfo::setMetadata()` (`verb` `set`) and `delMetadata()` (`delete`) refuse a
/// temporary directory with php's `BadMethodCallException`, as no record holds its metadata;
/// anything else answers `.` and is written as the metadata bridge writes it.
fn file_info_metadata_write(url: &[u8], verb: &[u8]) -> Vec<u8> {
    match file_info_entry(url) {
        Some((_, _, FileInfoEntry::Temporary)) => answer_bad_method(&message(&[
            b"Phar entry is a temporary directory (not an actual entry in the archive), cannot ",
            verb,
            b" metadata",
        ])),
        _ => answer_ok(b""),
    }
}

/// Answers `.` when the file at `archive` opens as a zip and its central directory holds a
/// record named exactly `name`, the lookup php 8.5.10's `zip://` wrapper makes for
/// `zip://archive#name` (libzip's `zip_open()`, then `zip_fopen()` without flags): `dir/` names
/// a directory record, and a virtual directory, a file named with a `/` or a directory named
/// without one are not found. libzip is not php's phar loader: a stub entry, an entry in any
/// compression method and `phar.require_hash` do not matter, and a tar, a native phar or a
/// gzip or bzip2 wrapper does not open. Empty otherwise.
fn holds_record(archive: &[u8], name: &[u8]) -> Vec<u8> {
    let Some(data) = std::str::from_utf8(archive).ok().and_then(|path| std::fs::read(path).ok()) else {
        return Vec::new();
    };
    let found = zip_central_names(&data).is_some_and(|names| names.contains(&name));
    if found { b".".to_vec() } else { Vec::new() }
}

/// The archive's name in php's messages and `PharFileInfo` URLs: its path made absolute
/// against the working directory, with `.` segments, `..` segments and repeated slashes folded
/// (php's `expand_filepath()`, which does not resolve links).
pub(super) fn php_archive_fname(archive: &[u8]) -> Vec<u8> {
    let mut full = Vec::new();
    if !archive.starts_with(b"/") {
        if let Ok(cwd) = std::env::current_dir() {
            full.extend_from_slice(cwd.as_os_str().as_encoded_bytes());
        }
        full.push(b'/');
    }
    full.extend_from_slice(archive);
    let mut segments: Vec<&[u8]> = Vec::new();
    for segment in full.split(|&byte| byte == b'/') {
        match segment {
            b"" | b"." => {}
            b".." => {
                segments.pop();
            }
            _ => segments.push(segment),
        }
    }
    let mut out = Vec::new();
    for segment in segments {
        out.push(b'/');
        out.extend_from_slice(segment);
    }
    if out.is_empty() {
        out.push(b'/');
    }
    out
}

/// The archive's manifest names, or none when it does not load (a new archive not yet written).
fn manifest_names(archive: &[u8]) -> Vec<(Vec<u8>, bool)> {
    load_manifest_names(archive).unwrap_or_default()
}

/// Looks `path` up as php's `phar_get_entry_info_dir()` does with directory mode `dir` (0 for
/// files only, 1 for directories too) and `security`: `Ok(true)` for a manifest entry or (with
/// `dir`) a virtual directory, `Ok(false)` for nothing, and `Err` with php's error text.
fn php_entry_info_dir(
    names: &[(Vec<u8>, bool)],
    path: &[u8],
    dir: bool,
    security: bool,
) -> Result<bool, Vec<u8>> {
    let is_dir = path.last() == Some(&b'/');
    if security && php_is_magic_phar(path) {
        return Err(b"phar error: cannot directly access magic \".phar\" directory or files within it".to_vec());
    }
    if path.is_empty() && !dir {
        return Err(b"phar error: invalid path \"\" must not be empty".to_vec());
    }
    let checked = php_path_check_reason(path).map_err(|reason| {
        message(&[b"phar error: invalid path \"", path, b"\" contains ", reason.as_bytes()])
    })?;
    let key = if is_dir {
        if checked.len() <= 1 {
            return Ok(false);
        }
        &checked[..checked.len() - 1]
    } else {
        checked
    };
    if let Some((_, entry_is_dir)) = names.iter().find(|(name, _)| name == key) {
        if *entry_is_dir && !dir {
            // php prints the checked name to its end: a leading `/` is gone, not a `?` tail.
            let shown = path.strip_prefix(b"/").unwrap_or(path);
            return Err(message(&[b"phar error: path \"", shown, b"\" is a directory"]));
        }
        return Ok(true);
    }
    Ok(dir && is_virtual_dir(names, key))
}

/// `Phar::offsetGet()`: the raw name must name an entry or a directory (php's lookup without
/// its magic check), must not be a `.phar` control name, and the `PharFileInfo` php builds for
/// `phar://<archive>/<name>` must find its folded path. Answers that URL as `SplFileInfo` keeps
/// it, without trailing slashes.
fn offset_get(archive: &[u8], name: &[u8]) -> Vec<u8> {
    let names = manifest_names(archive);
    match php_entry_info_dir(&names, name, true, false) {
        Ok(true) => {}
        Ok(false) => return answer_bad_method(&message(&[b"Entry ", name, b" does not exist"])),
        Err(error) => {
            return answer_bad_method(&message(&[b"Entry ", name, b" does not exist, ", &error]));
        }
    }
    let fname = php_archive_fname(archive);
    if name == b".phar/stub.php" {
        return answer_bad_method(&message(&[
            b"Cannot get stub \".phar/stub.php\" directly in phar \"",
            &fname,
            b"\", use getStub",
        ]));
    }
    if name == b".phar/alias.txt" {
        return answer_bad_method(&message(&[
            b"Cannot get alias \".phar/alias.txt\" directly in phar \"",
            &fname,
            b"\", use getAlias",
        ]));
    }
    if php_is_magic_phar(name) {
        return answer_bad_method(b"Cannot directly get any files or directories in magic \".phar\" directory");
    }
    // PharFileInfo::__construct(): the URL's path folded, then looked up with php's checks.
    let mut entry = vec![b'/'];
    entry.extend_from_slice(name);
    let entry = php_fix_filepath(&entry);
    let cannot = |error: &[u8]| {
        let mut text = message(&[b"Cannot access phar file entry '", &entry, b"' in archive '", &fname, b"'"]);
        if !error.is_empty() {
            text.extend_from_slice(b", ");
            text.extend_from_slice(error);
        }
        answer_runtime(&text)
    };
    match php_entry_info_dir(&names, &entry, true, true) {
        Ok(true) => {
            let mut url = message(&[b"phar://", &fname, b"/", name]);
            while url.len() > 1 && url.last() == Some(&b'/') {
                url.pop();
            }
            answer_ok(&url)
        }
        Ok(false) => cannot(b""),
        Err(error) => cannot(&error),
    }
}

/// `Phar::offsetSet()`: the stub, the alias and any other magic `.phar` name are refused, then
/// the entry is added as `addFromString()` adds it.
fn offset_set(archive: &[u8], name: &[u8], contents: &[u8]) -> Vec<u8> {
    let fname = php_archive_fname(archive);
    if name == b".phar/stub.php" {
        return answer_bad_method(&message(&[
            b"Cannot set stub \".phar/stub.php\" directly in phar \"",
            &fname,
            b"\", use setStub",
        ]));
    }
    if name == b".phar/alias.txt" {
        return answer_bad_method(&message(&[
            b"Cannot set alias \".phar/alias.txt\" directly in phar \"",
            &fname,
            b"\", use setAlias",
        ]));
    }
    if php_is_magic_phar(name) {
        return answer_bad_method(b"Cannot set any files or directories in magic \".phar\" directory");
    }
    add_file(archive, name, contents)
}

/// php's `phar_add_file()` with `phar_get_or_create_entry_data()`: a magic `.phar` name and an
/// empty one are refused; a name that finds a file (after the path check and one trailing `/`)
/// overwrites it; any other name must pass the path check and is stored as the check leaves it,
/// without one trailing `/`, unless a directory holds it. Answers the stored name.
fn add_file(archive: &[u8], name: &[u8], contents: &[u8]) -> Vec<u8> {
    if php_is_magic_phar(name) {
        return answer_bad_method(b"Cannot create any files in magic \".phar\" directory");
    }
    let fname = php_archive_fname(archive);
    let refuse = |error: &[u8]| {
        answer_bad_method(&message(&[b"Entry ", name, b" does not exist and cannot be created: ", error]))
    };
    if name.is_empty() {
        return refuse(&message(&[b"phar error: file \"\" in phar \"", &fname, b"\" must not be empty"]));
    }
    let names = manifest_names(archive);
    let checked = match php_path_check_reason(name) {
        Ok(checked) => checked,
        Err(reason) => {
            return refuse(&message(&[b"phar error: invalid path \"", name, b"\" contains ", reason.as_bytes()]));
        }
    };
    // php drops the checked name's last byte when the name as written ends in `/`.
    let key = if name.ends_with(b"/") && !checked.is_empty() {
        &checked[..checked.len() - 1]
    } else {
        checked
    };
    let existing_file = matches!(php_entry_info_dir(&names, name, false, true), Ok(true));
    if !existing_file && names.iter().any(|(entry, _)| entry == key) {
        return refuse(&message(&[
            b"phar error: unable to add new entry \"",
            key,
            b"\" to phar \"",
            &fname,
            b"\"",
        ]));
    }
    match put_entry_bytes(archive, key, contents) {
        Some(_) => answer_ok(key),
        None => Vec::new(),
    }
}

/// `Phar::offsetUnset()`: removes the entry the manifest keys under exactly `name`, and nothing
/// when there is none.
fn offset_unset(archive: &[u8], name: &[u8]) -> Vec<u8> {
    if !manifest_names(archive).iter().any(|(entry, _)| entry == name) {
        return answer_ok(b"");
    }
    remove_manifest_entry(archive, name)
}

/// `Phar::delete()`: removes the entry the manifest keys under exactly `name`, and refuses a
/// name it does not hold.
fn delete(archive: &[u8], name: &[u8]) -> Vec<u8> {
    if !manifest_names(archive).iter().any(|(entry, _)| entry == name) {
        return answer_bad_method(&message(&[b"Entry ", name, b" does not exist and cannot be deleted"]));
    }
    remove_manifest_entry(archive, name)
}

/// Removes the manifest entry `name` and rewrites the archive as php's flush does: removing
/// `.phar/stub.php` drops the stub, and the other `.phar/` control files, which the flush writes
/// again from the archive's state, stay as they are. Like every rewrite of the archive model,
/// it keeps regular entries only.
fn remove_manifest_entry(archive: &[u8], name: &[u8]) -> Vec<u8> {
    if is_phar_control_entry(name) && name != PHAR_STUB_ENTRY {
        return answer_ok(b"");
    }
    let Ok(archive_path) = std::str::from_utf8(archive) else {
        return Vec::new();
    };
    let path = std::path::Path::new(archive_path);
    if !implicit_rebuild_allowed(path) {
        return Vec::new();
    }
    let Some(mut parsed) = parse_archive_path(path) else {
        return Vec::new();
    };
    if name == PHAR_STUB_ENTRY {
        parsed.stub.clear();
    } else {
        // A zip or native directory is matched by its key, without the stored `/`. A tar
        // directory or link record is not in the parsed entry list, and the rewrite below leaves
        // it out, as it leaves out every such record of the archive.
        let _ = remove_entry_by_key(&mut parsed.entries, name);
    }
    match build_archive_value(&parsed).and_then(|out| std::fs::write(path, out).ok()) {
        Some(()) => answer_ok(b""),
        None => Vec::new(),
    }
}
