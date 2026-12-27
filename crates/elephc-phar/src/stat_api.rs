//! Purpose:
//! `stat()` of `phar://` URLs: the answer php's phar stream wrapper gives for a file, an
//! explicit directory, a virtual directory (any prefix of an entry name) and the archive root.
//!
//! Called from:
//! - The C ABI wrapper `elephc_phar_stat`, which backs the whole compiled stat family
//!   (`file_exists`, `is_file`, `is_dir`, `filesize`, `filemtime`, `stat`, ...).
//!
//! Key details:
//! - Mirrors `phar_wrapper_stat` / `phar_dostat` of php-src `ext/phar/stream.c`: a regular file
//!   reports its uncompressed size, its entry timestamp and `flags & 0x1ff` permissions; a
//!   virtual directory reports mode `040777` and the archive's `max_timestamp`; `dev` is 0xc,
//!   `nlink` 1, `rdev`/`blksize`/`blocks` -1.
//! - Without `phar.readonly=0` (php's default) the write bits are masked off, so files read
//!   `0444` and directories `0555`.
//! - `ino` is php's `phar_set_inode`: the low 16 bits of the DJBX33A hash of the archive name
//!   followed by the leading bytes of the entry's `zend_string` header (php copies the header,
//!   not the characters), which is why it depends on the name length but not on its bytes.
//! - Parsed archives are cached per thread (keyed by path, size and mtime) so a loop of
//!   `file_exists()` calls does not re-read, re-verify and re-decode the archive each time.

use super::*;
use std::rc::Rc;

/// What the cache remembers about one archive file.
struct StatTable {
    /// Archive path, size and modification time the table was built from.
    path: Vec<u8>,
    len: u64,
    mtime: Option<SystemTime>,
    /// Absolute archive path as php would record it in `phar->fname` (empty for tar archives,
    /// whose `fname` php has not assigned yet when it computes the inode).
    inode_prefix: Vec<u8>,
    stats: Vec<EntryStat>,
    max_timestamp: u32,
}

/// Number of archives kept parsed per thread.
const STAT_CACHE_SLOTS: usize = 8;

thread_local! {
    static STAT_CACHE: std::cell::RefCell<Vec<Rc<StatTable>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// `MAXPATHLEN` of the platform php was built for.
#[cfg(target_os = "macos")]
const MAX_PATH_LEN: usize = 1024;
#[cfg(not(target_os = "macos"))]
const MAX_PATH_LEN: usize = 4096;

/// Whether `phar.readonly` is in force (php's default); `ELEPHC_PHAR_READONLY=0` lifts it.
fn phar_readonly() -> bool {
    !matches!(
        std::env::var("ELEPHC_PHAR_READONLY")
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref(),
        Ok("0") | Ok("off") | Ok("false") | Ok("no")
    )
}

/// php's `zend_hash_func` (DJBX33A) truncated to the 16 bits `phar_set_inode` keeps.
fn djbx33a_low16(bytes: &[u8]) -> u16 {
    let mut hash: u64 = 5381;
    for &byte in bytes {
        hash = hash.wrapping_mul(33).wrapping_add(u64::from(byte));
    }
    hash as u16
}

/// php's `phar_set_inode` for an entry called `name` inside an archive recorded as `fname`.
fn entry_inode(fname: &[u8], name: &[u8]) -> u16 {
    let total = (name.len() + fname.len()).min(MAX_PATH_LEN);
    let first = fname.len().min(total);
    let second = (total - first).min(name.len());
    let mut buffer = Vec::with_capacity(total);
    buffer.extend_from_slice(&fname[..first]);
    // php passes the `zend_string*` itself to memcpy rather than its characters: refcount 1,
    // type info IS_STRING | GC_NOT_COLLECTABLE, an unset hash, the length, then the characters.
    let mut header = Vec::with_capacity(24 + name.len());
    header.extend_from_slice(&1u32.to_le_bytes());
    header.extend_from_slice(&0x16u32.to_le_bytes());
    header.extend_from_slice(&0u64.to_le_bytes());
    header.extend_from_slice(&(name.len() as u64).to_le_bytes());
    header.extend_from_slice(name);
    buffer.extend_from_slice(&header[..second]);
    djbx33a_low16(&buffer)
}

/// Splits `phar://` URL body bytes into an existing archive file and the entry path after it
/// (possibly empty, for the archive root).
fn split_stat_url(rest: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut candidates: Vec<usize> = rest
        .iter()
        .enumerate()
        .filter(|&(i, &byte)| byte == b'/' && i != 0)
        .map(|(i, _)| i)
        .collect();
    candidates.push(rest.len());
    for end in candidates {
        let candidate = std::str::from_utf8(&rest[..end]).ok()?;
        if std::path::Path::new(candidate).is_file() {
            let entry = rest.get(end + 1..).unwrap_or(&[]);
            return Some((&rest[..end], entry));
        }
    }
    None
}

/// Returns the parsed stat table of the archive at `path`, from the cache when still current.
fn stat_table(path: &[u8]) -> Option<Rc<StatTable>> {
    let text = std::str::from_utf8(path).ok()?;
    let meta = std::fs::metadata(text).ok()?;
    let (len, mtime) = (meta.len(), meta.modified().ok());
    let cached = STAT_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|table| table.path == path && table.len == len && table.mtime == mtime)
            .cloned()
    });
    if let Some(table) = cached {
        return Some(table);
    }
    let (_, archive) = read_verified_archive(std::path::Path::new(text))?;
    let inode_prefix = if matches!(archive.format, ArchiveFormat::Tar) {
        Vec::new()
    } else {
        std::path::absolute(text).ok()?.to_str()?.as_bytes().to_vec()
    };
    let table = Rc::new(StatTable {
        path: path.to_vec(),
        len,
        mtime,
        inode_prefix,
        stats: archive.stats,
        max_timestamp: archive.max_timestamp,
    });
    STAT_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.retain(|existing| existing.path != path);
        if cache.len() >= STAT_CACHE_SLOTS {
            cache.remove(0);
        }
        cache.push(Rc::clone(&table));
    });
    Some(table)
}

/// The thirteen values of a PHP `stat()` array, in index order:
/// dev, ino, mode, nlink, uid, gid, rdev, size, atime, mtime, ctime, blksize, blocks.
pub type StatFields = [i64; 13];

/// Builds the `stat()` fields for a `phar://` URL, or `None` when php would fail the stat.
pub fn stat_url_fields(url: &[u8]) -> Option<StatFields> {
    let rest = strip_phar_scheme(url)?;
    let rest = &*resolve_alias(rest);
    let (archive_path, entry) = split_stat_url(rest)?;
    let table = stat_table(archive_path)?;
    let mut entry = entry;
    while entry.last() == Some(&b'/') {
        entry = &entry[..entry.len() - 1];
    }
    // (size, timestamp, mode, inode)
    let (size, timestamp, mut mode, inode): (u64, u32, u32, u64) = if entry.is_empty() {
        (0, table.max_timestamp, 0o040777, 0)
    } else if let Some(found) = table.stats.iter().find(|stat| stat.name == entry) {
        let kind = if found.is_dir { 0o040000 } else { 0o100000 };
        let inode = u64::from(entry_inode(&table.inode_prefix, &found.name));
        (found.size, found.timestamp, found.perms | kind, inode)
    } else if table.stats.iter().any(|stat| {
        stat.name.len() > entry.len()
            && stat.name.starts_with(entry)
            && stat.name[entry.len()] == b'/'
    }) {
        (0, table.max_timestamp, 0o040777, 0)
    } else {
        return None;
    };
    if phar_readonly() {
        mode = (mode & 0o555) | (mode & !0o777);
    }
    let time = i64::from(timestamp);
    Some([
        0xc,
        inode as i64,
        i64::from(mode),
        1,
        0,
        0,
        -1,
        size as i64,
        time,
        time,
        time,
        -1,
        -1,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The inode formula reproduces values observed from php 8.5 (native, tar and zip archives).
    #[test]
    fn inode_follows_php_set_inode() {
        let native = b"/private/tmp/p/u.phar";
        assert_eq!(entry_inode(b"", b"x.txt"), 6332);
        assert_eq!(entry_inode(b"", b"sub/y.txt"), 5820);
        assert_eq!(
            entry_inode(native, b"x.txt"),
            entry_inode(native, b"w.txt"),
            "only the name length reaches the hash"
        );
    }

    /// A `phar://` URL naming no existing archive fails like php.
    #[test]
    fn missing_archive_fails() {
        assert!(stat_url_fields(b"phar:///definitely/not/here.phar/x").is_none());
    }
}
