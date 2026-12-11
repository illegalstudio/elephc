//! Purpose:
//! The completion rules of GNU Readline as PHP configures it: which word is being
//! completed, how the candidates a PHP callback returns become a match list, the
//! filename completion GNU falls back to, and how matches are listed.
//!
//! Called from:
//! - `crate::editor` (`complete`, `possible-completions`) when the prelude hands back
//!   the candidates of the PHP completion callback.
//!
//! Key details:
//! - Word boundaries are GNU's `rl_basic_word_break_characters`; PHP sets no quote
//!   characters, so quoting plays no part.
//! - Candidates go through php-src's `_readline_command_generator`: each one is a C
//!   string (cut at NUL) kept when the word is a prefix of it. GNU then sorts the
//!   matches, drops duplicates and computes the longest common prefix.
//! - An empty candidate array is special in php-src: it yields the single "match" `""`,
//!   which inserts nothing but still appends the completion character.
//! - Filename completion follows GNU's `rl_filename_completion_function`: `~` expands to
//!   `$HOME`, hidden files match, `.` and `..` only match a non-empty prefix, and
//!   directories are listed with a trailing `/`.

use crate::text;

/// GNU's `rl_basic_word_break_characters`, the default word separators.
pub const WORD_BREAK_CHARS: &[u8] = b" \t\n\"\\'`@$><=;|&{(";

/// GNU's `rl_completion_query_items`: listing this many matches asks first.
pub const QUERY_ITEMS: usize = 100;

/// A computed match list in GNU's layout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matches {
    /// What replaces the word: the single match, or the longest common prefix.
    pub replacement: Vec<u8>,
    /// The distinct matches, sorted; empty when there is exactly one match.
    pub alternatives: Vec<Vec<u8>>,
    /// Whether these are filenames (GNU's `rl_filename_completion_desired`).
    pub filenames: bool,
}

impl Matches {
    /// Returns whether more than one distinct match exists.
    pub fn is_ambiguous(&self) -> bool {
        !self.alternatives.is_empty()
    }

    /// Returns the entries a listing shows: every alternative, or the single match.
    pub fn listed(&self) -> Vec<&[u8]> {
        if self.alternatives.is_empty() {
            vec![self.replacement.as_slice()]
        } else {
            self.alternatives.iter().map(Vec::as_slice).collect()
        }
    }
}

/// Returns where the word being completed starts, for a cursor at `point`.
///
/// Scans back from the cursor to the last word-break character and starts after it,
/// as GNU's `_rl_find_completion_word` does when no quote characters are configured.
pub fn word_start(line: &[u8], point: usize) -> usize {
    let point = point.min(line.len());
    let mut pos = point;
    while pos > 0 {
        let prev = text::prev_char(line, pos);
        if prev + 1 == pos && WORD_BREAK_CHARS.contains(&line[prev]) {
            return pos;
        }
        pos = prev;
    }
    0
}

/// Builds GNU's match list from the PHP callback's candidates.
///
/// `candidates` are the array entries already converted to strings. Returns `None`
/// when nothing matches (GNU then tries filename completion), and the special
/// single empty match when the array itself was empty.
pub fn from_candidates(word: &[u8], candidates: &[Vec<u8>]) -> Option<Matches> {
    if candidates.is_empty() {
        return Some(Matches::default());
    }
    let word = crate::history::c_string(word);
    let found: Vec<Vec<u8>> = candidates
        .iter()
        .map(|candidate| crate::history::c_string(candidate))
        .filter(|candidate| candidate.starts_with(word))
        .map(<[u8]>::to_vec)
        .collect();
    build(found, false)
}

/// Builds a match list from raw matches: GNU's `rl_completion_matches` followed by
/// `remove_duplicate_matches`.
pub fn build(found: Vec<Vec<u8>>, filenames: bool) -> Option<Matches> {
    if found.is_empty() {
        return None;
    }
    let replacement = if found.len() == 1 {
        found[0].clone()
    } else {
        let mut prefix = found[0].len();
        for other in &found[1..] {
            prefix = prefix.min(text::common_prefix_len(&found[0][..prefix], other));
        }
        found[0][..prefix].to_vec()
    };
    let mut alternatives = found;
    alternatives.sort();
    alternatives.dedup();
    if alternatives.len() == 1 && alternatives[0] == replacement {
        alternatives.clear();
    }
    Some(Matches {
        replacement,
        alternatives,
        filenames,
    })
}

/// GNU's default completion: the files whose names start with `word`.
pub fn filename_matches(word: &[u8]) -> Option<Matches> {
    use std::os::unix::ffi::OsStrExt;

    let (dir_part, name_part) = match word.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => (&word[..=slash], &word[slash + 1..]),
        None => (&b""[..], word),
    };
    let directory = if dir_part.is_empty() {
        b".".to_vec()
    } else {
        tilde_expand(dir_part)
    };
    let entries = std::fs::read_dir(std::ffi::OsStr::from_bytes(&directory)).ok()?;
    let mut names: Vec<Vec<u8>> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().as_bytes().to_vec())
        .collect();
    // read_dir never yields `.` and `..`; GNU offers them for a non-empty prefix.
    if !name_part.is_empty() {
        names.push(b".".to_vec());
        names.push(b"..".to_vec());
    }
    let found: Vec<Vec<u8>> = names
        .into_iter()
        .filter(|name| name.starts_with(name_part))
        .map(|name| {
            let mut full = dir_part.to_vec();
            full.extend_from_slice(&name);
            full
        })
        .collect();
    build(found, true)
}

/// Expands a leading `~` or `~/` to `$HOME` (the current user's home when `HOME` is
/// unset), and `~user` to that user's home, as GNU's `tilde_expand_word`; a user the
/// password database does not know leaves the path unchanged.
pub fn tilde_expand(path: &[u8]) -> Vec<u8> {
    if path.first() != Some(&b'~') {
        return path.to_vec();
    }
    let end = path.iter().position(|&byte| byte == b'/').unwrap_or(path.len());
    let user = &path[1..end];
    let home = if user.is_empty() {
        match std::env::var_os("HOME") {
            Some(home) => {
                use std::os::unix::ffi::OsStringExt;
                Some(home.into_vec())
            }
            None => current_user_home(),
        }
    } else {
        user_home(user)
    };
    match home {
        Some(mut home) => {
            home.extend_from_slice(&path[end..]);
            home
        }
        None => path.to_vec(),
    }
}

/// Looks up the home directory of `user` in the password database.
fn user_home(user: &[u8]) -> Option<Vec<u8>> {
    let name = std::ffi::CString::new(user).ok()?;
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0 as libc::c_char; 4096];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer refers to a live local; getpwnam_r writes into `entry`
    // and `buffer` and points `result` at `entry` on success.
    let status = unsafe {
        libc::getpwnam_r(name.as_ptr(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut result)
    };
    passwd_home(status, result, &entry)
}

/// Looks up the current user's home directory in the password database, as GNU's
/// `sh_get_home_dir` does when `HOME` is unset.
fn current_user_home() -> Option<Vec<u8>> {
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0 as libc::c_char; 4096];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer refers to a live local; getpwuid_r writes into `entry`
    // and `buffer` and points `result` at `entry` on success.
    let status = unsafe {
        libc::getpwuid_r(libc::getuid(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut result)
    };
    passwd_home(status, result, &entry)
}

/// The home directory of a `getpw*_r` lookup, if it found an entry with one.
fn passwd_home(status: libc::c_int, result: *mut libc::passwd, entry: &libc::passwd) -> Option<Vec<u8>> {
    if status != 0 || result.is_null() || entry.pw_dir.is_null() {
        return None;
    }
    // SAFETY: pw_dir points into the caller's buffer, NUL-terminated by getpw*_r.
    Some(unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) }.to_bytes().to_vec())
}

/// Returns whether `path` (after tilde expansion) names a directory, following links.
pub fn is_directory(path: &[u8]) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let expanded = tilde_expand(path);
    std::fs::metadata(std::ffi::OsStr::from_bytes(&expanded)).is_ok_and(|meta| meta.is_dir())
}

/// Returns what a listing prints for `entry`: the part after the last `/` for
/// filenames (with `/` appended to directories), the entry itself otherwise.
pub fn printable(entry: &[u8], filenames: bool) -> Vec<u8> {
    if !filenames {
        return entry.to_vec();
    }
    let trimmed = entry.strip_suffix(b"/").unwrap_or(entry);
    let base = match trimmed.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => &trimmed[slash + 1..],
        None => trimmed,
    };
    let mut shown = if base.is_empty() { entry.to_vec() } else { base.to_vec() };
    if is_directory(entry) && shown.last() != Some(&b'/') {
        shown.push(b'/');
    }
    shown
}

/// Lays out `entries` in columns for a `cols`-wide terminal, top to bottom then left to
/// right like `ls`, returning one byte string per output line.
///
/// Column width is the widest entry plus two; every entry is padded to it except one
/// in the last column a row can hold, as GNU's `rl_display_match_list` does.
pub fn layout(entries: &[Vec<u8>], cols: usize) -> Vec<Vec<u8>> {
    let max = entries.iter().map(|entry| text::display_width(entry)).max().unwrap_or(0) + 2;
    let mut per_line = cols / max;
    if per_line != 1 && per_line * max == cols {
        per_line -= 1;
    }
    let per_line = per_line.max(1);
    let lines = entries.len().div_ceil(per_line);
    let mut out = Vec::with_capacity(lines);
    for row in 0..lines {
        let mut line = Vec::new();
        let mut index = row;
        let mut column = 0;
        while column < per_line && index < entries.len() {
            let entry = &entries[index];
            let mut shown = Vec::new();
            let mut pos = 0;
            while pos < entry.len() {
                let (glyph, len) = text::decode_at(entry, pos);
                text::push_printable(&mut shown, glyph);
                pos += len;
            }
            let width = text::display_width(entry);
            line.extend_from_slice(&shown);
            if column + 1 < per_line {
                let pad = if max <= width { 1 } else { max - width };
                line.extend(std::iter::repeat_n(b' ', pad));
            }
            index += lines;
            column += 1;
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Collects owned byte strings from string literals.
    fn owned(items: &[&str]) -> Vec<Vec<u8>> {
        items.iter().map(|item| item.as_bytes().to_vec()).collect()
    }

    /// The word starts after the last break character before the cursor.
    #[test]
    fn finds_the_word_before_the_cursor() {
        assert_eq!(word_start(b"x he", 4), 2);
        assert_eq!(word_start(b"echo $fo", 8), 6);
        assert_eq!(word_start(b"abc", 3), 0);
        assert_eq!(word_start(b"a(b", 3), 2);
        assert_eq!(word_start(b"ab cd", 2), 0);
    }

    /// Candidates are prefix-filtered, sorted, deduplicated, and reduced to their
    /// common prefix, as php-src and GNU do together.
    #[test]
    fn builds_gnu_match_lists() {
        let matches = from_candidates(b"fo", &owned(&["foo", "foobar", "fox", "12", "foo"])).expect("matches");
        assert_eq!(matches.replacement, b"fo");
        assert_eq!(matches.alternatives, owned(&["foo", "foobar", "fox"]));
        let single = from_candidates(b"he", &owned(&["hello", "x"])).expect("single");
        assert_eq!(single.replacement, b"hello");
        assert!(!single.is_ambiguous());
        let lcd = from_candidates(b"a", &owned(&["alpha", "alps"])).expect("lcd");
        assert_eq!(lcd.replacement, b"alp");
        assert_eq!(lcd.alternatives, owned(&["alpha", "alps"]));
    }

    /// No matching candidate is no match; an empty array is the empty match.
    #[test]
    fn distinguishes_no_match_from_an_empty_array() {
        assert_eq!(from_candidates(b"fob", &owned(&["foo"])), None);
        let empty = from_candidates(b"ab", &[]).expect("empty array is a match");
        assert_eq!(empty.replacement, b"");
        assert!(!empty.is_ambiguous());
    }

    /// Candidates are C strings, and duplicates of the single match collapse.
    #[test]
    fn candidates_are_c_strings() {
        let matches = from_candidates(b"ab", &[b"abc\0zzz".to_vec(), b"abc".to_vec()]).expect("matches");
        assert_eq!(matches.replacement, b"abc");
        assert!(!matches.is_ambiguous());
    }

    /// The listing pads columns to the widest entry plus two, top to bottom.
    #[test]
    fn lays_out_columns_like_gnu() {
        // GNU pads every column the row could hold, so the last match keeps its padding.
        let lines = layout(&owned(&["foo", "foobar", "fox"]), 80);
        assert_eq!(lines, vec![b"foo     foobar  fox     ".to_vec()]);
        let narrow = layout(&owned(&["a", "b", "c", "d"]), 7);
        assert_eq!(narrow, vec![b"a  c".to_vec(), b"b  d".to_vec()]);
    }

    /// Filename completion lists directory entries, marks directories, and keeps the
    /// typed directory prefix.
    #[test]
    fn completes_filenames() {
        let dir = std::env::temp_dir().join(format!("elephc-readline-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("subdir")).expect("mkdir");
        std::fs::write(dir.join("file.txt"), b"").expect("touch");
        let prefix = format!("{}/", dir.display());
        let word = format!("{prefix}su");
        let matches = filename_matches(word.as_bytes()).expect("one match");
        assert_eq!(matches.replacement, format!("{prefix}subdir").as_bytes());
        assert!(is_directory(&matches.replacement));
        let all = filename_matches(prefix.as_bytes()).expect("two matches");
        assert_eq!(all.alternatives.len(), 2);
        assert_eq!(printable(&all.alternatives[1], true), b"subdir/");
        assert_eq!(filename_matches(format!("{prefix}zz").as_bytes()), None);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }
}
