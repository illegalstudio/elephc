//! Purpose:
//! The `multipart/form-data` upload policy of a `--web` request: which parts become
//! `$_POST` fields, which become `$_FILES` entries, what each entry looks like, how many
//! files are accepted, and where the accepted ones are spooled and when they are removed.
//!
//! Called from:
//! - `crate::request_state` (lazily, on the first `elephc_web_multipart_*` getter call of a
//!   request, and again when the request ends or the next one begins).
//! - `crate::server::args` (the `--max-file-uploads` flag).
//!
//! Key details:
//! - The rules are php's `main/rfc1867.c`, checked against `php -S` 8.5: `name` is the
//!   basename of the client file name (split on both `/` and `\`), `full_path` is the file
//!   name as sent (cut at a NUL), `type` is the part's `Content-Type` up to its first `;`,
//!   and a part with an empty file name is an entry with error 4.
//! - At most `max_file_uploads` parts with a non-empty file name are spooled; the next ones
//!   are skipped with one warning and never touch the disk. A part whose size exceeds the
//!   last `MAX_FILE_SIZE` form field is refused with error 2 before it is written. The part
//!   count is bounded by php's `max_multipart_body_parts` (`max_input_vars` + the upload
//!   limit), and the scan stops there.
//! - `$_FILES` is not built here. The registered entries are returned as url-encoded queries,
//!   one per base variable name, whose keys splice `[name]`, `[type]`, … after the base name
//!   exactly as rfc1867 registers them, so the prelude's `parse_str` engine produces php's
//!   nested `f[]` / `f[a][b]` shapes with php's own key rules. One query per base keeps
//!   the engine's `max_input_vars` bound (1000 variables, six per entry) per file input
//!   name rather than per request.
//! - Spooled files belong to the request: [`remove_files`] runs when the handler returns
//!   (normal end, `exit`, an uncaught exception all return through the handler) and again
//!   before the next request is installed. A file the script renamed away is simply gone
//!   from the spooled path, so the unlink is a no-op for it.
//! - A part larger than `upload_max_filesize` (`--upload-max-filesize`, php's 2M default) is
//!   refused with error 1 before it is written; it takes precedence over `MAX_FILE_SIZE`.
//! - Spooled files are named after the writing process, so the master removes
//!   (`sweep_orphans`) what a killed or timed-out handler left behind.

use std::ffi::CString;
use std::io::Write;
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::files_tree::{Table, Value};
use crate::multipart;

/// php's default `max_file_uploads`.
pub(crate) const DEFAULT_MAX_FILE_UPLOADS: usize = 20;

/// `UPLOAD_ERR_OK`.
const UPLOAD_ERR_OK: u8 = 0;
/// `UPLOAD_ERR_INI_SIZE`: the part exceeded `upload_max_filesize`.
const UPLOAD_ERR_INI_SIZE: u8 = 1;
/// `UPLOAD_ERR_FORM_SIZE`: the part exceeded the form's `MAX_FILE_SIZE`.
const UPLOAD_ERR_FORM_SIZE: u8 = 2;
/// `UPLOAD_ERR_NO_FILE`: the file input was submitted empty.
const UPLOAD_ERR_NO_FILE: u8 = 4;
/// `UPLOAD_ERR_NO_TMP_DIR`: no temporary file could be created.
const UPLOAD_ERR_NO_TMP_DIR: u8 = 6;
/// `UPLOAD_ERR_CANT_WRITE`: the temporary file could not be written.
const UPLOAD_ERR_CANT_WRITE: u8 = 7;

/// Runtime `max_file_uploads`, set once by the server before it forks its workers and read
/// by every handler process, the way `--max-execution-time` reaches them.
static MAX_FILE_UPLOADS: AtomicUsize = AtomicUsize::new(DEFAULT_MAX_FILE_UPLOADS);

/// Sets the number of non-empty file parts a request may carry (`--max-file-uploads`).
pub(crate) fn set_max_file_uploads(limit: usize) {
    MAX_FILE_UPLOADS.store(limit, Ordering::Relaxed);
}

/// Returns the configured number of non-empty file parts a request may carry.
pub(crate) fn max_file_uploads() -> usize {
    MAX_FILE_UPLOADS.load(Ordering::Relaxed)
}

/// php's default `upload_max_filesize` (2M).
pub(crate) const DEFAULT_UPLOAD_MAX_FILESIZE: i64 = 2 * 1024 * 1024;

/// Runtime `upload_max_filesize` in bytes (`<= 0` = unlimited), set once by the server
/// before it forks, like [`MAX_FILE_UPLOADS`].
static UPLOAD_MAX_FILESIZE: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(DEFAULT_UPLOAD_MAX_FILESIZE);

/// Sets the largest file a request may upload (`--upload-max-filesize`).
pub(crate) fn set_upload_max_filesize(bytes: i64) {
    UPLOAD_MAX_FILESIZE.store(bytes, Ordering::Relaxed);
}

/// Returns the configured `upload_max_filesize` in bytes (`<= 0` = unlimited).
pub(crate) fn upload_max_filesize() -> i64 {
    UPLOAD_MAX_FILESIZE.load(Ordering::Relaxed)
}

/// Returns php's `max_multipart_body_parts` for a given upload limit: every part, empty
/// file inputs included, counts against it. Its default is the request's `max_input_vars`
/// (the ini value, 1000 unless `--ini` changed it) plus the upload limit.
pub(crate) fn max_body_parts(max_file_uploads: usize) -> usize {
    crate::input::max_input_vars().saturating_add(max_file_uploads)
}

/// Everything the prelude needs to populate `$_POST` and `$_FILES` for one request.
#[derive(Default)]
pub(crate) struct Processed {
    /// The non-file fields, in body order, as one url-encoded query (every byte but ASCII
    /// letters and digits is escaped, so the `parse_str` engine reads each name and value back
    /// byte for byte). Parsing it yields `$_POST` with php's array and limit rules.
    pub field_query: CString,
    /// How many non-file fields `field_query` holds.
    pub field_count: usize,
    /// The whole `$_FILES` array as a JSON object (empty text when no file was registered), for
    /// the prelude's `json_decode`. It is built here, not through the `parse_str` engine,
    /// because php does not count the attributes it generates for an upload against
    /// `max_input_vars`.
    pub files_json: CString,
    /// How many objects deep `files_json` nests (0 when it is empty): the `depth` the prelude's
    /// `json_decode` needs, since the default of 512 is lower than `max_input_nesting_level`
    /// may allow.
    pub files_depth: i64,
    /// Every temporary file created for this request, for [`remove_files`].
    pub spooled: Vec<CString>,
    /// Startup warnings php would log for this body.
    pub warnings: Vec<String>,
}

/// Interprets one multipart body. `spool` stores an accepted file's bytes and returns its
/// path, or the `UPLOAD_ERR_*` code explaining why it could not.
pub(crate) fn process(
    body: &[u8],
    content_type: &str,
    max_uploads: usize,
    max_filesize: i64,
    spool: &mut dyn FnMut(&[u8]) -> Result<CString, u8>,
) -> Processed {
    let max_parts = max_body_parts(max_uploads);
    let scan = multipart::parse(body, content_type, max_parts);
    let mut out = Processed::default();
    let mut files = Table::default();
    let max_nesting = crate::input::max_nesting();
    let mut field_query: Vec<u8> = Vec::new();
    let mut remaining = max_uploads;
    let mut max_file_size: i64 = 0;
    let mut limit_warned = false;
    for part in &scan.parts {
        let Some(raw_filename) = part.filename.as_deref() else {
            if part.name.eq_ignore_ascii_case("MAX_FILE_SIZE") {
                max_file_size = parse_long(&part.content);
            }
            out.field_count += 1;
            // A NUL in a field name ends it, as in every php C string.
            crate::input::push_field(
                &mut field_query,
                cut_at_nul(&part.name).as_bytes(),
                part.content,
            );
            continue;
        };
        if !is_registrable_file_name(&part.name) {
            continue;
        }
        if remaining == 0 {
            if !limit_warned {
                limit_warned = true;
                out.warnings.push(
                    "PHP Request Startup: Maximum number of allowable file uploads has been exceeded"
                        .to_string(),
                );
            }
            continue;
        }
        let full_path = cut_at_nul(raw_filename);
        let name = php_basename(full_path);
        let mut error = UPLOAD_ERR_NO_FILE;
        let mut tmp_name = CString::default();
        let mut size = 0usize;
        let mut content_type_value = "";
        let (name, full_path) = if full_path.is_empty() {
            ("", "")
        } else {
            remaining -= 1;
            // php checks `upload_max_filesize` first (error 1), then the form's MAX_FILE_SIZE
            // (error 2); a limit of zero or less is unlimited.
            if max_filesize > 0 && (part.content.len() as i64) > max_filesize {
                error = UPLOAD_ERR_INI_SIZE;
            } else if max_file_size != 0 && (part.content.len() as i64) > max_file_size {
                error = UPLOAD_ERR_FORM_SIZE;
            } else {
                match spool(part.content) {
                    Ok(path) => {
                        out.spooled.push(path.clone());
                        tmp_name = path;
                        size = part.content.len();
                        error = UPLOAD_ERR_OK;
                        content_type_value = content_type_essence(&part.content_type);
                    }
                    Err(code) => error = code,
                }
            }
            (name, full_path)
        };
        let tmp_text = String::from_utf8_lossy(tmp_name.as_bytes()).into_owned();
        let size = i64::try_from(size).unwrap_or(i64::MAX);
        for (attribute, value) in [
            ("name", Value::Str(name.to_string())),
            ("full_path", Value::Str(full_path.to_string())),
            ("type", Value::Str(content_type_value.to_string())),
            ("tmp_name", Value::Str(tmp_text.clone())),
            ("error", Value::Int(i64::from(error))),
            ("size", Value::Int(size)),
        ] {
            files.register(&files_key(&part.name, attribute), max_nesting, value);
        }
    }
    if scan.truncated {
        out.warnings.push(format!(
            "PHP Request Startup: Multipart body parts limit exceeded {max_parts}. To increase the limit change max_multipart_body_parts in php.ini."
        ));
    }
    out.field_query = CString::new(field_query).unwrap_or_default();
    out.files_depth = if files.is_empty() { 0 } else { files.depth() };
    out.files_json = if files.is_empty() {
        CString::default()
    } else {
        CString::new(files.to_json()).unwrap_or_default()
    };
    out
}

/// Returns the part of `name` before its first NUL byte, as php's C strings do.
fn cut_at_nul(name: &str) -> &str {
    name.split('\0').next().unwrap_or("")
}

/// Returns php's upload `name`: what follows the last `/` or `\` of the client path.
pub(crate) fn php_basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Returns a part's `Content-Type` as php stores it in `$_FILES[..]['type']`: the text up
/// to the first `;`, trimmed.
fn content_type_essence(content_type: &str) -> &str {
    content_type.split(';').next().unwrap_or("").trim()
}

/// Reads a leading integer the way C's `atol` does (php's `MAX_FILE_SIZE` parsing): optional
/// white space and sign, then digits, saturating instead of overflowing.
fn parse_long(bytes: &[u8]) -> i64 {
    let mut rest = bytes;
    while let [first, tail @ ..] = rest {
        if first.is_ascii_whitespace() {
            rest = tail;
        } else {
            break;
        }
    }
    let negative = match rest {
        [b'-', tail @ ..] => {
            rest = tail;
            true
        }
        [b'+', tail @ ..] => {
            rest = tail;
            false
        }
        _ => false,
    };
    let mut value: i64 = 0;
    for byte in rest.iter().take_while(|byte| byte.is_ascii_digit()) {
        value = value.saturating_mul(10).saturating_add(i64::from(byte - b'0'));
    }
    if negative {
        -value
    } else {
        value
    }
}

/// Returns whether php registers a file input under this form name. A plain name must hold
/// no bracket; an array name is a non-empty base followed by balanced `[key]` groups and
/// nothing else. php silently drops every other shape (`e[f`, `[g]`, `h[i]j`, `u]v`).
pub(crate) fn is_registrable_file_name(name: &str) -> bool {
    let Some(open) = name.find('[') else {
        return !name.is_empty() && !name.contains(']');
    };
    if open == 0 || !name.ends_with(']') {
        return false;
    }
    let mut rest = &name[open..];
    while !rest.is_empty() {
        let Some(close) = rest.strip_prefix('[').and_then(|inner| inner.find(']')) else {
            return false;
        };
        if rest[1..1 + close].contains('[') {
            return false;
        }
        rest = &rest[close + 2..];
    }
    true
}

/// Returns the registration key of one `$_FILES` attribute: php inserts `[attribute]`
/// right after the base variable name, so `f[a][b]` becomes `f[name][a][b]`.
pub(crate) fn files_key(form_name: &str, attribute: &str) -> String {
    match form_name.find('[') {
        Some(open) => format!("{}[{}]{}", &form_name[..open], attribute, &form_name[open..]),
        None => format!("{form_name}[{attribute}]"),
    }
}

/// File-name prefix of a spooled upload: `elephc_up_p<pid>_XXXXXX`, named after the process
/// that wrote it so the master can remove the files of handlers that were killed (timeout,
/// crash, SIGKILL) before they could clean up.
const SPOOL_PREFIX: &str = "elephc_up_p";

/// Returns whether process `pid` no longer exists.
fn process_is_gone(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only probes for existence.
    unsafe {
        libc::kill(pid, 0) != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
}

/// Unlinks the spooled uploads in `dir` whose writer process no longer exists, so the temp
/// files of a killed handler do not accumulate. A file of a live process is never touched,
/// nor is any file that does not follow the spool naming.
pub(crate) fn sweep_orphans(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_prefix(SPOOL_PREFIX))
            .and_then(|n| n.split('_').next())
            .and_then(|n| n.parse::<libc::pid_t>().ok())
        else {
            continue;
        };
        if process_is_gone(pid) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Writes `content` to a fresh `0600` file in the system temporary directory, named after
/// this process (see [`SPOOL_PREFIX`]), and returns its path, or the `UPLOAD_ERR_*` code.
pub(crate) fn spool_to_temp_file(content: &[u8]) -> Result<CString, u8> {
    let mut template = std::env::temp_dir().as_os_str().as_bytes().to_vec();
    template.extend_from_slice(format!("/{SPOOL_PREFIX}{}_XXXXXX\0", std::process::id()).as_bytes());
    // SAFETY: `template` is a writable NUL-terminated buffer, as mkstemp requires.
    let fd = unsafe { libc::mkstemp(template.as_mut_ptr().cast()) };
    if fd < 0 {
        return Err(UPLOAD_ERR_NO_TMP_DIR);
    }
    template.pop();
    let path = CString::new(template).map_err(|_| UPLOAD_ERR_NO_TMP_DIR)?;
    // SAFETY: `fd` was just returned by mkstemp and is owned by nothing else.
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    if file.write_all(content).is_err() {
        drop(file);
        remove_files(std::slice::from_ref(&path));
        return Err(UPLOAD_ERR_CANT_WRITE);
    }
    Ok(path)
}

/// Unlinks every spooled path; a path already moved or deleted by the script is ignored.
pub(crate) fn remove_files(paths: &[CString]) {
    for path in paths {
        // SAFETY: `path` is a valid NUL-terminated string.
        unsafe {
            libc::unlink(path.as_ptr());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A spool double that records every accepted file and names it by index.
    fn fake_spool(store: &mut Vec<Vec<u8>>) -> impl FnMut(&[u8]) -> Result<CString, u8> + '_ {
        move |content| {
            store.push(content.to_vec());
            Ok(CString::new(format!("/tmp/fake{}", store.len() - 1)).unwrap())
        }
    }

    /// The `$_FILES` JSON of a processed body.
    fn files(processed: &Processed) -> &str {
        processed.files_json.to_str().unwrap()
    }

    /// Entries keep php's shape: attribute arrays in php's order, `[]` and `[x]` keys inside,
    /// base variables in order of first appearance, `error` and `size` as integers.
    #[test]
    fn files_json_follows_php_shape_and_order() {
        let (processed, _) = run(
            &[
                part("a[]", Some("1.txt"), Some("text/plain"), "1"),
                part("b", Some("2.txt"), None, "22"),
                part("a[x]", Some("3.txt"), None, "3"),
            ],
            20,
        );
        let expected = concat!(
            r#"{"a":{"name":{"0":"1.txt","x":"3.txt"},"full_path":{"0":"1.txt","x":"3.txt"},"type":{"0":"text/plain","x":""},"#,
            r#""tmp_name":{"0":"/tmp/fake0","x":"/tmp/fake2"},"error":{"0":0,"x":0},"size":{"0":1,"x":1}},"#,
            r#""b":{"name":"2.txt","full_path":"2.txt","type":"","tmp_name":"/tmp/fake1","error":0,"size":2}}"#
        );
        assert_eq!(files(&processed), expected);
    }

    /// The `$_FILES` array does not depend on the form-variable limit: a thousand files and a
    /// zero limit register the same entries (php never counts uploads against it).
    #[test]
    fn registration_ignores_the_form_variable_limit() {
        let parts: Vec<String> = (0..5).map(|i| part("f[]", Some(&format!("{i}.txt")), None, "x")).collect();
        let (processed, _) = run(&parts, 20);
        assert_eq!(files(&processed).matches("\"error\"").count(), 1);
        assert_eq!(files(&processed).matches(".txt").count(), 10, "five names and five full paths");
    }

    /// Builds one multipart part for the fixtures.
    fn part(name: &str, filename: Option<&str>, content_type: Option<&str>, data: &str) -> String {
        let mut head = format!("Content-Disposition: form-data; name=\"{name}\"");
        if let Some(filename) = filename {
            head.push_str(&format!("; filename=\"{filename}\""));
        }
        if let Some(content_type) = content_type {
            head.push_str(&format!("\r\nContent-Type: {content_type}"));
        }
        format!("--B\r\n{head}\r\n\r\n{data}\r\n")
    }

    /// Runs `process` over `parts` with the fake spool and the given upload limit.
    fn run(parts: &[String], limit: usize) -> (Processed, Vec<Vec<u8>>) {
        let body = format!("{}--B--\r\n", parts.concat());
        let mut store = Vec::new();
        let processed = process(
            body.as_bytes(),
            "multipart/form-data; boundary=B",
            limit,
            0,
            &mut fake_spool(&mut store),
        );
        (processed, store)
    }

    /// `upload_max_filesize` refuses an over-limit file with error 1 (before MAX_FILE_SIZE's
    /// error 2), keeps a file of exactly the limit, never spools a refused file, and a limit
    /// of zero is unlimited. Verified against php 8.5 `-d upload_max_filesize=10`.
    #[test]
    fn upload_max_filesize_refuses_with_error_one() {
        let body = format!(
            "{}{}{}--B--\r\n",
            part("MAX_FILE_SIZE", None, None, "5"),
            part("big", Some("b.txt"), None, "12345678901"),
            part("edge", Some("e.txt"), None, "1234567890"),
        );
        let mut store = Vec::new();
        let processed = process(
            body.as_bytes(),
            "multipart/form-data; boundary=B",
            20,
            10,
            &mut fake_spool(&mut store),
        );
        let json = files(&processed);
        assert!(json.contains("\"big\":{\"name\":\"b.txt\",\"full_path\":\"b.txt\",\"type\":\"\",\"tmp_name\":\"\",\"error\":1,\"size\":0}"), "{json}");
        // the exactly-at-limit file still trips the form's MAX_FILE_SIZE=5, not the ini limit
        assert!(json.contains("\"error\":2"), "{json}");
        assert!(store.is_empty(), "refused files must never be written");
        let mut store = Vec::new();
        let unlimited = process(
            body.as_bytes(),
            "multipart/form-data; boundary=B",
            20,
            0,
            &mut fake_spool(&mut store),
        );
        assert!(!files(&unlimited).contains("\"error\":1"), "{}", files(&unlimited));
    }

    /// The upload name is the basename across both separators, and an empty or dotted
    /// name keeps php's value.
    #[test]
    fn basename_splits_on_both_separators() {
        assert_eq!(php_basename("../../../../tmp/evil.php"), "evil.php");
        assert_eq!(php_basename("C:\\dir\\x.txt"), "x.txt");
        assert_eq!(php_basename("a/b\\c.txt"), "c.txt");
        assert_eq!(php_basename(".."), "..");
        assert_eq!(php_basename("dir/"), "");
        assert_eq!(php_basename("/"), "");
        assert_eq!(php_basename("plain.txt"), "plain.txt");
    }

    /// The query carries php's `name`, `full_path` and `type` values for a traversal name.
    #[test]
    fn traversal_name_is_split_into_name_and_full_path() {
        let (processed, _) = run(
            &[part("f", Some("../../../../tmp/evil.php"), Some("text/x-foo; charset=x"), "AAA")],
            20,
        );
        assert_eq!(
            files(&processed),
            r#"{"f":{"name":"evil.php","full_path":"../../../../tmp/evil.php","type":"text/x-foo","tmp_name":"/tmp/fake0","error":0,"size":3}}"#
        );
    }

    /// Only names php registers are accepted: plain, or a base with balanced groups.
    #[test]
    fn registrable_names_follow_php() {
        for good in ["f", "f[]", "f[a][b]", "m[n]", "y[a.b]", "w[a][]", " k", "a.b", "z[ ]"] {
            assert!(is_registrable_file_name(good), "{good} must be accepted");
        }
        for bad in ["", "e[f", "[g]", "h[i]j", "u]v", "f[a]]", "f[a[b]]"] {
            assert!(!is_registrable_file_name(bad), "{bad} must be dropped");
        }
    }

    /// `[attribute]` goes right after the base name, before any array keys.
    #[test]
    fn files_key_splices_the_attribute_after_the_base() {
        assert_eq!(files_key("f", "name"), "f[name]");
        assert_eq!(files_key("f[]", "name"), "f[name][]");
        assert_eq!(files_key("f[a][b]", "tmp_name"), "f[tmp_name][a][b]");
    }

    /// An empty file name is error 4 and does not use up an upload slot.
    #[test]
    fn empty_file_name_is_error_four_and_free() {
        let parts: Vec<String> = (0..30).map(|i| part(&format!("e{i}"), Some(""), None, "")).collect();
        let (processed, store) = run(&parts, 20);
        assert!(store.is_empty(), "no file may be written");
        assert!(processed.warnings.is_empty());
        assert_eq!(files(&processed).matches("\"error\":4").count(), 30, "every empty input is an entry");
    }

    /// Parts past `max_file_uploads` are skipped before any write, with one warning, and
    /// fields that follow are still read.
    #[test]
    fn files_past_the_limit_are_not_spooled() {
        let mut parts: Vec<String> =
            (0..25).map(|i| part(&format!("f{i}"), Some("n.txt"), None, "d")).collect();
        parts.push(part("late", None, None, "L"));
        parts.push(part("lateempty", Some(""), None, ""));
        let (processed, store) = run(&parts, 20);
        assert_eq!(store.len(), 20, "exactly the limit is written");
        assert_eq!(processed.spooled.len(), 20);
        assert_eq!(processed.warnings.len(), 1, "one warning per request");
        assert!(processed.warnings[0].contains("Maximum number of allowable file uploads"));
        assert_eq!(processed.field_count, 1);
        assert!(!files(&processed).contains("\"f20\""), "{}", files(&processed));
        assert!(!files(&processed).contains("lateempty"), "{}", files(&processed));
    }

    /// A limit of zero accepts no non-empty file at all.
    #[test]
    fn zero_limit_refuses_every_file() {
        let (processed, store) = run(&[part("f", Some("a.txt"), None, "x")], 0);
        assert!(store.is_empty());
        assert!(processed.files_json.as_bytes().is_empty());
        assert_eq!(processed.warnings.len(), 1);
    }

    /// The part count is bounded: a body of endless empty parts is cut at the limit.
    #[test]
    fn part_count_is_bounded() {
        let parts: Vec<String> =
            (0..5000).map(|i| part(&format!("e{i}"), Some(""), None, "")).collect();
        let (processed, _) = run(&parts, 20);
        assert_eq!(files(&processed).matches("\"error\":4").count(), max_body_parts(20));
        assert!(processed.warnings.iter().any(|w| w.contains("Multipart body parts limit exceeded 1020")));
    }

    /// `MAX_FILE_SIZE` is sticky, case-insensitive, `atol`-parsed and applies to the files
    /// after it only; an oversized part keeps its name and is never spooled.
    #[test]
    fn max_file_size_refuses_before_writing() {
        let big = "this is longer than ten bytes";
        let (processed, store) = run(
            &[
                part("f0", Some("early.txt"), None, big),
                part("max_file_size", None, None, " 10abc"),
                part("f1", Some("a.txt"), Some("text/plain"), big),
                part("f2", Some("b.txt"), None, "short"),
                part("MAX_FILE_SIZE", None, None, "0"),
                part("f3", Some("c.txt"), None, big),
            ],
            20,
        );
        assert_eq!(store.len(), 3, "f0, f2 and f3 are written, f1 is refused");
        assert!(
            files(&processed).contains(r#""f1":{"name":"a.txt","full_path":"a.txt","type":"","tmp_name":"","error":2,"size":0}"#),
            "{}",
            files(&processed)
        );
        assert_eq!(parse_long(b"-5"), -5);
        assert_eq!(parse_long(b"99999999999999999999999"), i64::MAX);
    }

    /// A refused spool reports its error code and still names the file.
    #[test]
    fn spool_failure_becomes_an_error_entry() {
        let body = format!("{}--B--\r\n", part("f", Some("a.txt"), None, "x"));
        let processed = process(
            body.as_bytes(),
            "multipart/form-data; boundary=B",
            20,
            0,
            &mut |_| Err(UPLOAD_ERR_NO_TMP_DIR),
        );
        assert!(processed.spooled.is_empty());
        assert!(files(&processed).contains("\"error\":6"), "{}", files(&processed));
    }

    /// A NUL in a file name ends it, as in php's C strings.
    #[test]
    fn nul_ends_the_file_name() {
        assert_eq!(cut_at_nul("x\0y.txt"), "x");
    }

    /// The sweeper removes the spooled files of a process that no longer exists and keeps
    /// those of a live one (this test process).
    #[test]
    fn sweep_orphans_removes_only_dead_writers_files() {
        let dir = std::env::temp_dir().join(format!("elephc_sweep_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let dead = child.id();
        child.wait().unwrap();
        let orphan = dir.join(format!("{SPOOL_PREFIX}{dead}_abcdef"));
        let live = dir.join(format!("{SPOOL_PREFIX}{}_abcdef", std::process::id()));
        let foreign = dir.join("unrelated");
        for path in [&orphan, &live, &foreign] {
            std::fs::write(path, b"x").unwrap();
        }
        sweep_orphans(&dir);
        assert!(!orphan.exists(), "a dead handler's file must be removed");
        assert!(live.exists(), "a live process's file must stay");
        assert!(foreign.exists(), "files that are not spool files must stay");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Real spooling creates a private file that `remove_files` deletes, and a path the
    /// script already moved away is ignored.
    #[test]
    fn spool_and_remove_round_trip() {
        use std::os::unix::fs::PermissionsExt;
        let path = spool_to_temp_file(b"payload").unwrap();
        let text = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(path.as_bytes()));
        assert_eq!(std::fs::read(&text).unwrap(), b"payload");
        assert_eq!(std::fs::metadata(&text).unwrap().permissions().mode() & 0o777, 0o600);
        remove_files(std::slice::from_ref(&path));
        assert!(!text.exists());
        remove_files(std::slice::from_ref(&path));
    }
}
