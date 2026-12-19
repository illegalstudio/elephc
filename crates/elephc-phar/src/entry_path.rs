//! Purpose:
//! The path inside a `phar://` URL as php 8.5.10 names an entry with it: `phar_fix_filepath()`
//! folds the path when the URL is split, `url_stat` looks the folded name up as it is, and an
//! open checks it first with `phar_path_check()` (`phar_get_entry_info_dir()`).
//!
//! Called from:
//! - `crate::streams::split_archive_entry()` and `crate::streams::split_write_url_entry()`.
//! - `crate::archive_api` (reads, writes, deletes) and `crate::native` (per-file metadata).
//!
//! Key details:
//! - Folding never climbs above the archive root, and any segment of two or more dots climbs
//!   one level (`IS_DIRECTORY_UP`); a path with no `/` after its first segment is kept as it
//!   is, so `//a.ini` names `/a.ini` for `url_stat` while an open reads `a.ini`.
//! - An open refuses `\`, `*`, a `.`/`..` name, a byte php's UTF-8 scanner rejects (controls
//!   below 0x1A, malformed sequences) and an empty name, and ends the name at a `?`.

/// Folds `path`, an entry path starting with `/`, as php's `phar_fix_filepath()` does (without
/// its `use_cwd` mode), and returns the folded path, which starts with `/` too.
pub(super) fn php_fix_filepath(path: &[u8]) -> Vec<u8> {
    let len = path.len();
    let next_slash = |from: usize| path[from..].iter().position(|&byte| byte == b'/').map(|at| from + at);
    let mut tok = usize::from(path.first() == Some(&b'/'));
    // A slash right where a segment starts is an empty segment: skip it with the segment start.
    let mut slash = next_slash(tok);
    while slash == Some(tok) {
        tok += 1;
        slash = next_slash(tok);
    }
    let Some(mut end) = slash else {
        return match &path[tok..] {
            b"" | b"." | b".." => b"/".to_vec(),
            _ => path.to_vec(),
        };
    };
    let mut folded = vec![b'/'];
    loop {
        let segment = &path[tok..end];
        if segment.len() >= 2 && segment.iter().all(|&byte| byte == b'.') {
            while folded.len() > 1 && folded.last() != Some(&b'/') {
                folded.pop();
            }
            if folded.len() > 1 {
                folded.pop();
            }
        } else if segment != b"." {
            if folded.len() > 1 {
                folded.push(b'/');
            }
            folded.extend_from_slice(segment);
        }
        if end == len {
            return folded;
        }
        tok = end + 1;
        slash = next_slash(tok);
        while slash == Some(tok) {
            tok += 1;
            slash = next_slash(tok);
        }
        end = match slash {
            Some(at) => at,
            None if tok < len => len,
            None => return folded,
        };
    }
}

/// The entry name php's phar wrapper takes from the path part of a `phar://` URL: the path
/// folded by [`php_fix_filepath`] without its leading `/` (`resource->path + 1`). An empty
/// result names the archive root.
pub(super) fn php_internal_file(path_with_slash: &[u8]) -> Vec<u8> {
    let mut folded = php_fix_filepath(path_with_slash);
    folded.remove(0);
    folded
}

/// Checks an entry name as php's `phar_path_check()` does and returns the name it leaves: one
/// leading `/` dropped and the name ended at a `?`, or `None` for a name php refuses (`.` or
/// `..`, `//`, a `/.` or `/..` segment, `\`, `*`, an embedded NUL, or a byte outside its UTF-8
/// scanner's accepted sequences, which start at 0x1A).
pub(super) fn php_path_check(name: &[u8]) -> Option<&[u8]> {
    php_path_check_reason(name).ok()
}

/// [`php_path_check`] with the reason php's check gives for a refused name, as its error
/// texts spell it: `current directory reference`, `upper directory reference`, `double slash`,
/// `back-slash`, `star` or `illegal character`.
pub(super) fn php_path_check_reason(name: &[u8]) -> Result<&[u8], &'static str> {
    const CURRENT: &str = "current directory reference";
    const UPPER: &str = "upper directory reference";
    const ILLEGAL: &str = "illegal character";
    if name == b"." {
        return Err(CURRENT);
    }
    if name == b".." {
        return Err(UPPER);
    }
    let start = usize::from(name.first() == Some(&b'/'));
    let at = |index: usize| name.get(index).copied().unwrap_or(0);
    let mut p = 0usize;
    loop {
        let byte = at(p);
        if p >= name.len() {
            return Ok(&name[start..]);
        }
        if byte == b'/' {
            if at(p + 1) == b'/' {
                return Err("double slash");
            }
            let dots = if at(p + 1) == b'.' && at(p + 2) == b'.' { 2 } else { usize::from(at(p + 1) == b'.') };
            if dots > 0 && (at(p + 1 + dots) == b'/' || p + 1 + dots >= name.len() || at(p + 1 + dots) == 0) {
                return Err(if dots == 2 { UPPER } else { CURRENT });
            }
        }
        match byte {
            b'\\' => return Err("back-slash"),
            b'*' => return Err("star"),
            0 => return Err(ILLEGAL),
            b'?' => return Ok(&name[start..p]),
            0x1A..=0x7F => p += 1,
            _ => p += php_utf8_sequence_len(&name[p..]).ok_or(ILLEGAL)?,
        }
    }
}

/// The length of the multi-byte UTF-8 sequence starting `bytes` that php's path scanner
/// accepts (`UTF8_2` to `UTF8_4`: no overlong forms, no surrogates, nothing past U+10FFFF).
fn php_utf8_sequence_len(bytes: &[u8]) -> Option<usize> {
    let tail = |index: usize, low: u8, high: u8| bytes.get(index).is_some_and(|byte| (low..=high).contains(byte));
    let cont = |index: usize| tail(index, 0x80, 0xBF);
    match bytes[0] {
        0xC2..=0xDF => cont(1).then_some(2),
        0xE0 => (tail(1, 0xA0, 0xBF) && cont(2)).then_some(3),
        0xE1..=0xEC | 0xEE..=0xEF => (cont(1) && cont(2)).then_some(3),
        0xED => (tail(1, 0x80, 0x9F) && cont(2)).then_some(3),
        0xF0 => (tail(1, 0x90, 0xBF) && cont(2) && cont(3)).then_some(4),
        0xF1..=0xF3 => (cont(1) && cont(2) && cont(3)).then_some(4),
        0xF4 => (tail(1, 0x80, 0x8F) && cont(2) && cont(3)).then_some(4),
        _ => None,
    }
}

/// The manifest name an open looks up for `internal`, as php's `phar_get_entry_info_dir()`
/// derives it: `None` for an empty name or one [`php_path_check`] refuses, and a name that
/// ended in `/` before the check loses its last byte (a lone `/` names nothing).
pub(super) fn php_open_entry_name(internal: &[u8]) -> Option<&[u8]> {
    if internal.is_empty() {
        return None;
    }
    let is_dir = internal.last() == Some(&b'/');
    let checked = php_path_check(internal)?;
    if is_dir {
        if checked.len() <= 1 {
            return None;
        }
        return Some(&checked[..checked.len() - 1]);
    }
    Some(checked)
}
