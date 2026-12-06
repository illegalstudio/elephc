//! Purpose:
//! The history list behind `readline_add_history()`, `readline_list_history()`,
//! `readline_clear_history()` and the editor's history commands, and its file format
//! for `readline_read_history()` / `readline_write_history()`.
//!
//! Called from:
//! - `crate::abi` (the PHP functions) and `crate::editor` (previous/next history,
//!   incremental search, write-back of edited entries).
//!
//! Key details:
//! - The file format is GNU History's with its defaults: one entry per line. Reading
//!   skips empty lines, accepts `\r\n`, and ignores a last line that has no newline,
//!   exactly as GNU's `read_history()` does; `#123` lines are ordinary entries because
//!   PHP never sets `history_comment_char`.
//! - Writing creates the file with mode 0600 and replaces its contents; an entry that
//!   contains a newline is written as is, so it reads back as two entries, as in GNU.
//!   An existing regular file is replaced through a temporary file and a rename, as
//!   GNU's `history_do_write` does, so it also ends up with mode 0600, and is given
//!   back its previous owner and group when the process may change them.
//! - Without a filename both functions use `$HOME/.history`, GNU's default, and fail
//!   with `EINVAL` when `HOME` is unset.
//! - Entries are byte strings: PHP passes binary-safe strings, and GNU stores C strings,
//!   so an entry is cut at its first NUL byte.
//! - GNU's history position (`history_offset`) lives here, because the PHP functions move
//!   it too: a line starts at the end of the list (`using_history`), clearing the list
//!   sets it to 0, and adding entries leaves it alone, so entries a completion callback
//!   adds while a line is edited appear under the editor's position as in GNU.
//! - Each entry carries the undo list GNU stores in its `data` field when the editor
//!   writes an edited line back into it (`replace_history_entry`), and keeps it across
//!   lines; see `crate::editor` for how it decides between keeping, replacing and
//!   reverting, and `crate::undo` for the lists.

use std::ffi::OsString;
use std::io::Write;
use std::os::unix::ffi::OsStringExt;
use std::os::fd::IntoRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::rc::Rc;

use crate::undo::{starts_with, UndoList, UndoStep};

/// One history entry: its text and the undo list stored with it, if any.
#[derive(Clone, Debug)]
struct Entry {
    line: Vec<u8>,
    data: UndoList,
}

/// The process-wide history list.
#[derive(Clone, Debug, Default)]
pub struct History {
    entries: Vec<Entry>,
    /// GNU's `history_offset`: the entry the editor is on, or the length of the list
    /// for the line being typed.
    offset: usize,
    /// Whether an entry was ever added: GNU allocates its history array on the first
    /// `add_history()` and `clear_history()` keeps it, and the history commands behave
    /// differently before that (`history_list()` is NULL).
    allocated: bool,
}

impl History {
    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether an entry was ever added, even if the list was cleared since.
    pub fn allocated(&self) -> bool {
        self.allocated
    }

    /// Returns entry `index`, oldest first.
    pub fn get(&self, index: usize) -> Option<&[u8]> {
        self.entries.get(index).map(|entry| entry.line.as_slice())
    }

    /// Returns the undo list stored with entry `index`; `None` when there is no entry.
    pub fn data(&self, index: usize) -> Option<&UndoList> {
        self.entries.get(index).map(|entry| &entry.data)
    }

    /// Appends `line`, cut at its first NUL byte like the C string GNU stores. The
    /// position does not move, as in GNU's `add_history`.
    pub fn add(&mut self, line: &[u8]) {
        self.entries.push(Entry { line: c_string(line).to_vec(), data: None });
        self.allocated = true;
    }

    /// Replaces entry `index` with `line` and the undo list `data` (GNU's
    /// `replace_history_entry`).
    pub fn replace(&mut self, index: usize, line: &[u8], data: UndoList) {
        if let Some(entry) = self.entries.get_mut(index) {
            *entry = Entry { line: c_string(line).to_vec(), data };
        }
    }

    /// Gives every entry whose undo list starts with `released` the list `next` instead
    /// (GNU's `_hs_replace_history_data` after an undo).
    pub fn relink(&mut self, released: &Rc<UndoStep>, next: &UndoList) {
        for entry in &mut self.entries {
            if starts_with(&entry.data, released) {
                entry.data = next.clone();
            }
        }
    }

    /// Removes every entry and moves the position to 0, as GNU's `clear_history` does.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.offset = 0;
    }

    /// GNU's `where_history`.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// GNU's `using_history`: the position goes past the last entry, onto the line
    /// being typed.
    pub fn start_using(&mut self) {
        self.offset = self.entries.len();
    }

    /// GNU's `previous_history`: moves one entry back and returns its index, or `None`
    /// at the first entry.
    pub fn previous(&mut self) -> Option<usize> {
        if self.offset == 0 {
            return None;
        }
        self.offset -= 1;
        Some(self.offset)
    }

    /// GNU's `next_history`: moves one entry forward and returns its index. From the
    /// last entry the position moves onto the line being typed and `None` is returned;
    /// there it stays.
    pub fn next(&mut self) -> Option<usize> {
        if self.offset >= self.entries.len() {
            return None;
        }
        self.offset += 1;
        (self.offset < self.entries.len()).then_some(self.offset)
    }

    /// Reads `path` (or `~/.history`) and appends its entries.
    ///
    /// Returns `Err(errno)` when the file cannot be opened or read; the list is
    /// unchanged then.
    pub fn read_file(&mut self, path: Option<&[u8]>) -> Result<(), i32> {
        let path = history_path(path)?;
        let contents = std::fs::read(&path).map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
        let mut start = 0;
        for (index, &byte) in contents.iter().enumerate() {
            if byte != b'\n' {
                continue;
            }
            let mut line = &contents[start..index];
            if line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            let line = c_string(line);
            if !line.is_empty() {
                self.entries.push(Entry { line: line.to_vec(), data: None });
                self.allocated = true;
            }
            start = index + 1;
        }
        Ok(())
    }

    /// Writes every entry, one per line, to `path` (or `~/.history`).
    ///
    /// Returns `Err(errno)` when the file cannot be created or written.
    pub fn write_file(&self, path: Option<&[u8]>) -> Result<(), i32> {
        let path = history_path(path)?;
        let mut contents = Vec::new();
        for entry in &self.entries {
            contents.extend_from_slice(&entry.line);
            contents.push(b'\n');
        }
        let errno = |error: std::io::Error| error.raw_os_error().unwrap_or(libc::EIO);
        // GNU writes beside the real file (a symlink is followed first) and renames.
        let target = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let replaced = std::fs::metadata(&target).ok().filter(|meta| meta.is_file());
        let replace = replaced.is_some();
        let output = if replace {
            let mut temp = target.clone().into_os_string();
            temp.push(format!("-{}.tmp", std::process::id()));
            PathBuf::from(temp)
        } else {
            target.clone()
        };
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&output)
            .and_then(|mut file| {
                file.write_all(&contents)?;
                // A failed close (a deferred ENOSPC, a quota or NFS error) is a failed
                // write, as in GNU's `history_do_write`: dropping the file would hide it.
                // SAFETY: the descriptor is owned here and closed exactly once.
                if unsafe { libc::close(file.into_raw_fd()) } != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        if let Err(error) = written {
            if replace {
                let _ = std::fs::remove_file(&output);
            }
            return Err(errno(error));
        }
        if let Some(replaced) = replaced {
            if let Err(error) = std::fs::rename(&output, &target) {
                let _ = std::fs::remove_file(&output);
                return Err(errno(error));
            }
            // GNU gives the new file the replaced one's owner and group, so a history
            // file shared through sudo does not end up owned by root; failure is ignored.
            let _ = std::os::unix::fs::chown(&target, Some(replaced.uid()), Some(replaced.gid()));
        }
        Ok(())
    }
}

/// GNU History's `history_word_delimiters` and quote characters.
const WORD_DELIMITERS: &[u8] = b" \t\n;&()|<>";
const QUOTE_CHARACTERS: &[u8] = b"\"'`";

/// GNU History's `history_tokenize`: splits `line` into the words the shell would see,
/// keeping quotes and backslashes, and making shell operators (`;`, `|`, `>&2`, ...)
/// words of their own. `yank-last-arg` inserts the last one.
pub fn tokenize(line: &[u8]) -> Vec<&[u8]> {
    let at = |i: usize| line.get(i).copied().unwrap_or(0);
    let mut words = Vec::new();
    let mut i = 0;
    while at(i) != 0 {
        while matches!(at(i), b' ' | b'\t' | b'\n') {
            i += 1;
        }
        if at(i) == 0 {
            break;
        }
        let start = i;
        i = tokenize_word(line, start);
        if i == start {
            i += 1;
            while member(at(i), WORD_DELIMITERS) {
                i += 1;
            }
        }
        words.push(&line[start..i.min(line.len())]);
    }
    words
}

/// GNU's `member`: whether `byte` is a non-NUL byte of `set`.
fn member(byte: u8, set: &[u8]) -> bool {
    byte != 0 && set.contains(&byte)
}

/// GNU History's `history_tokenize_word`: the end of the word starting at `start`.
fn tokenize_word(line: &[u8], start: usize) -> usize {
    let at = |i: usize| line.get(i).copied().unwrap_or(0);
    let mut i = start;
    let (mut delimiter, mut nested, mut open) = (0u8, 0usize, 0u8);
    if member(at(i), b"()\n") {
        return i + 1;
    }
    let mut operator = true;
    if at(i).is_ascii_digit() {
        let mut j = i;
        while at(j).is_ascii_digit() {
            j += 1;
        }
        if at(j) == 0 {
            return j;
        }
        // Digits before a redirection are a file descriptor; otherwise part of a word.
        operator = at(j) == b'<' || at(j) == b'>';
        i = j;
    }
    if operator && member(at(i), b"<>;&|") {
        let (current, peek) = (at(i), at(i + 1));
        if peek == current {
            if peek == b'<' && matches!(at(i + 2), b'-' | b'<') {
                i += 1;
            }
            return i + 2;
        } else if peek == b'&' && (current == b'>' || current == b'<') {
            let mut j = i + 2;
            while at(j).is_ascii_digit() {
                j += 1;
            }
            if at(j) == b'-' {
                j += 1;
            }
            return j;
        } else if (peek == b'>' && current == b'&') || (peek == b'|' && current == b'>') {
            return i + 2;
        } else if peek == b'(' && (current == b'>' || current == b'<') {
            i += 2;
            (delimiter, nested, open) = (b')', 1, b'(');
        } else {
            return i + 1;
        }
    }
    if delimiter == 0 && member(at(i), QUOTE_CHARACTERS) {
        delimiter = at(i);
        i += 1;
    }
    while at(i) != 0 {
        let byte = at(i);
        if byte == b'\\' && at(i + 1) == b'\n' {
            i += 2;
            continue;
        }
        // GNU's `slashify_in_quotes` always holds the backslash itself.
        if byte == b'\\' && delimiter != b'\'' {
            i += 1;
            if at(i) == 0 {
                break;
            }
            i += 1;
            continue;
        }
        if nested > 0 && byte == open {
            nested += 1;
        } else if nested > 0 && byte == delimiter {
            nested -= 1;
            if nested == 0 {
                delimiter = 0;
            }
        } else if delimiter != 0 && byte == delimiter {
            delimiter = 0;
        } else if nested == 0 && delimiter == 0 && member(byte, b"<>$!@?+*") && at(i + 1) == b'(' {
            // Command and process substitution, extended globs: up to the closing `)`.
            i += 1;
            if at(i + 1) == 0 {
                break;
            }
            (delimiter, nested, open) = (b')', 1, b'(');
        } else if delimiter == 0 && member(byte, WORD_DELIMITERS) {
            break;
        } else if delimiter == 0 && member(byte, QUOTE_CHARACTERS) {
            delimiter = byte;
        }
        i += 1;
    }
    i
}

/// Returns `bytes` up to its first NUL byte.
pub fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

/// Resolves the history file: the given path, or `$HOME/.history` like GNU's
/// `history_filename`, which gives up when `HOME` is unset.
fn history_path(path: Option<&[u8]>) -> Result<PathBuf, i32> {
    if let Some(path) = path {
        return Ok(PathBuf::from(OsString::from_vec(c_string(path).to_vec())));
    }
    let home = std::env::var_os("HOME").ok_or(libc::EINVAL)?;
    let mut path = home.into_vec();
    path.extend_from_slice(b"/.history");
    Ok(PathBuf::from(OsString::from_vec(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words split like GNU History's `history_tokenize`: quotes and substitutions stay
    /// whole, shell operators are words of their own.
    #[test]
    fn tokenizes_like_gnu_history() {
        let cases: [(&[u8], &[&[u8]]); 7] = [
            (b"echo \"a b\"", &[b"echo", b"\"a b\""]),
            (b"ls -l;", &[b"ls", b"-l", b";"]),
            (b"cmd 2>&1", &[b"cmd", b"2>&1"]),
            (b"a | b && c", &[b"a", b"|", b"b", b"&&", b"c"]),
            (b"x $(foo bar) 'it''s'", &[b"x", b"$(foo bar)", b"'it''s'"]),
            (b"a\\ b c<<-EOF", &[b"a\\ b", b"c", b"<<-", b"EOF"]),
            (b"   ", &[]),
        ];
        for (line, words) in cases {
            assert_eq!(tokenize(line), words, "{line:?}");
        }
    }

    /// Replacing a history file gives it back its owner and group. The fixture is first
    /// moved to another group of the process (as root, to another owner and group), which
    /// the rewritten file would not get without the `chown`.
    #[test]
    fn replacing_keeps_the_owner() {
        let dir = scratch("owner");
        let file = dir.join("h");
        std::fs::write(&file, b"old\n").expect("write fixture");
        let current = std::fs::metadata(&file).expect("stat fixture");
        // SAFETY: geteuid has no preconditions.
        let (uid, gid) = if unsafe { libc::geteuid() } == 0 {
            (65534, 65534)
        } else if let Some(gid) = other_group(current.gid()) {
            (current.uid(), gid)
        } else {
            let _ = std::fs::remove_dir_all(&dir);
            eprintln!("skipped: the process has no other group to move the fixture to");
            return;
        };
        std::os::unix::fs::chown(&file, Some(uid), Some(gid)).expect("move the fixture to another owner or group");
        let mut history = History::default();
        history.add(b"new");
        history.write_file(Some(file.as_os_str().as_encoded_bytes())).expect("write history");
        let after = std::fs::metadata(&file).expect("stat history");
        assert_eq!((after.uid(), after.gid()), (uid, gid));
        assert_eq!(std::fs::read(&file).expect("read history"), b"new\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Returns a supplementary group of the process other than `gid`.
    fn other_group(gid: u32) -> Option<u32> {
        // SAFETY: a zero size only asks for the count; the second call fills `groups`.
        let count = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
        if count <= 0 {
            return None;
        }
        let mut groups = vec![0 as libc::gid_t; count as usize];
        let count = unsafe { libc::getgroups(count, groups.as_mut_ptr()) };
        groups.truncate(count.max(0) as usize);
        groups.into_iter().find(|&group| group != gid)
    }

    /// Creates a fresh directory under the system temp dir for one test.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("elephc-readline-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Reading follows GNU: empty lines are skipped, `\r\n` is stripped, `#123` is an
    /// entry, and a final line without a newline is ignored.
    #[test]
    fn read_follows_gnu_line_rules() {
        let dir = scratch("read");
        let file = dir.join("h");
        std::fs::write(&file, b"one\n\ntwo\r\n#123\nthree").expect("write fixture");
        let mut history = History::default();
        history
            .read_file(Some(file.as_os_str().as_encoded_bytes()))
            .expect("read history");
        let entries: Vec<&[u8]> = (0..history.len()).filter_map(|i| history.get(i)).collect();
        assert_eq!(entries, vec![&b"one"[..], b"two", b"#123"]);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    /// Writing puts one entry per line, keeps empty entries, and creates a 0600 file.
    #[test]
    fn write_puts_one_entry_per_line_with_private_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("write");
        let file = dir.join("h");
        let mut history = History::default();
        history.add(b"foo");
        history.add(b"");
        history.add(b"1");
        history.add(b"a\nb");
        history
            .write_file(Some(file.as_os_str().as_encoded_bytes()))
            .expect("write history");
        assert_eq!(std::fs::read(&file).expect("read back"), b"foo\n\n1\na\nb\n");
        let mode = std::fs::metadata(&file).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // An existing file with wider permissions is replaced by a private one.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        history.clear();
        history.add(b"x");
        history
            .write_file(Some(file.as_os_str().as_encoded_bytes()))
            .expect("rewrite history");
        assert_eq!(std::fs::read(&file).expect("read back"), b"x\n");
        let mode = std::fs::metadata(&file).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_dir(&dir).expect("list").count(), 1);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    /// A missing file and an unwritable path report an errno and change nothing.
    #[test]
    fn io_errors_report_errno() {
        let mut history = History::default();
        assert_eq!(history.read_file(Some(b"/nonexistent/elephc/history")), Err(libc::ENOENT));
        assert!(history.write_file(Some(b"/nonexistent/elephc/history")).is_err());
        assert_eq!(history.len(), 0);
    }

    /// Entries are C strings: a NUL byte ends them.
    #[test]
    fn entries_stop_at_nul() {
        let mut history = History::default();
        history.add(b"ab\0cd");
        assert_eq!(history.get(0), Some(&b"ab"[..]));
    }
}
