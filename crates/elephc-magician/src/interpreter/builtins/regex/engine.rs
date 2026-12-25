//! Purpose:
//! PCRE2 8-bit regex engine used by eval `preg_*` builtins.
//! Talks to `libpcre2-8` directly (no POSIX wrapper) so subjects may contain
//! NUL bytes, `$offset` start positions are honored, and match failures map to
//! PHP's `PREG_*` error codes for `preg_last_error()`.
//!
//! Called from:
//! - `crate::interpreter::builtins::regex::pattern`.
//! - `crate::interpreter::builtins::regex` match, replace, and split helpers.
//!
//! Key details:
//! - One `pcre2_match_data_8` is allocated per compiled pattern and reused by
//!   every match, avoiding per-call capture allocations.
//! - Match offsets are byte offsets into the original subject, matching PHP
//!   capture arrays.
//! - The last PCRE error is kept in a thread-local cell mirroring PHP's
//!   per-request `PCRE_G(error_code)`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;
use std::marker::PhantomData;

use libc::{c_int, size_t};

// PCRE2 compile options (values from pcre2.h, stable ABI).
const PCRE2_CASELESS: u32 = 0x0000_0008;
const PCRE2_DOLLAR_ENDONLY: u32 = 0x0000_0010;
const PCRE2_DOTALL: u32 = 0x0000_0020;
const PCRE2_DUPNAMES: u32 = 0x0000_0040;
const PCRE2_EXTENDED: u32 = 0x0000_0080;
const PCRE2_MULTILINE: u32 = 0x0000_0400;
const PCRE2_NO_AUTO_CAPTURE: u32 = 0x0000_2000;
const PCRE2_UCP: u32 = 0x0002_0000;
const PCRE2_UNGREEDY: u32 = 0x0004_0000;
const PCRE2_UTF: u32 = 0x0008_0000;
const PCRE2_ANCHORED: u32 = 0x8000_0000;
const PCRE2_NO_UTF_CHECK: u32 = 0x4000_0000;
const PCRE2_NOTEMPTY_ATSTART: u32 = 0x0000_0008;

// PCRE2 error codes relevant to preg error reporting.
const PCRE2_ERROR_NOMATCH: c_int = -1;
const PCRE2_ERROR_UTF8_ERR1: c_int = -3;
const PCRE2_ERROR_UTF8_ERR21: c_int = -23;
const PCRE2_ERROR_BADUTFOFFSET: c_int = -36;
const PCRE2_ERROR_JIT_STACKLIMIT: c_int = -46;
const PCRE2_ERROR_MATCHLIMIT: c_int = -47;
const PCRE2_ERROR_RECURSIONLIMIT: c_int = -53;

// One unset ovector pair marks a capture group that did not participate.
const PCRE2_UNSET: size_t = size_t::MAX;

// `pcre2_config_8` request codes.
const PCRE2_CONFIG_JIT: u32 = 1;
const PCRE2_CONFIG_VERSION: u32 = 11;

// `pcre2_pattern_info_8` request codes.
const PCRE2_INFO_NAMECOUNT: u32 = 17;
const PCRE2_INFO_NAMEENTRYSIZE: u32 = 18;
const PCRE2_INFO_NAMETABLE: u32 = 19;

/// PHP `PREG_NO_ERROR`.
pub(in crate::interpreter) const PREG_CODE_NO_ERROR: c_int = 0;
/// PHP `PREG_INTERNAL_ERROR`.
pub(in crate::interpreter) const PREG_CODE_INTERNAL_ERROR: c_int = 1;
/// PHP `PREG_BACKTRACK_LIMIT_ERROR`.
pub(in crate::interpreter) const PREG_CODE_BACKTRACK_LIMIT_ERROR: c_int = 2;
/// PHP `PREG_RECURSION_LIMIT_ERROR`.
pub(in crate::interpreter) const PREG_CODE_RECURSION_LIMIT_ERROR: c_int = 3;
/// PHP `PREG_BAD_UTF8_ERROR`.
pub(in crate::interpreter) const PREG_CODE_BAD_UTF8_ERROR: c_int = 4;
/// PHP `PREG_BAD_UTF8_OFFSET_ERROR`.
pub(in crate::interpreter) const PREG_CODE_BAD_UTF8_OFFSET_ERROR: c_int = 5;
/// PHP `PREG_JIT_STACKLIMIT_ERROR`.
pub(in crate::interpreter) const PREG_CODE_JIT_STACKLIMIT_ERROR: c_int = 6;

thread_local! {
    /// Mirrors PHP's per-request `PCRE_G(error_code)` for `preg_last_error()`.
    static EVAL_PREG_LAST_ERROR: Cell<c_int> = const { Cell::new(PREG_CODE_NO_ERROR) };
    /// Mirrors PHP's `PCRE_G(pcre_cache)`: compiled patterns keyed by body+options.
    static EVAL_PREG_COMPILE_CACHE: RefCell<HashMap<(Vec<u8>, u32), Rc<Regex>>> =
        RefCell::new(HashMap::new());
}

/// Compiles a pattern body, reusing a cached compilation like php-src's pcre cache.
pub(in crate::interpreter) fn eval_preg_compile_cached(
    body: &[u8],
    modifiers: &EvalPregModifiers,
) -> Result<Rc<Regex>, PregCompileError> {
    let options = modifiers.options();
    let key = (body.to_vec(), options);
    if let Some(cached) = EVAL_PREG_COMPILE_CACHE.with(|cache| cache.borrow().get(&key).cloned()) {
        eval_preg_set_last_error(PREG_CODE_NO_ERROR);
        return Ok(cached);
    }
    let regex = Rc::new(Regex::compile(body, *modifiers)?);
    EVAL_PREG_COMPILE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 4096 {
            cache.clear();
        }
        cache.insert(key, Rc::clone(&regex));
    });
    Ok(regex)
}

unsafe extern "C" {
    /// Compiles a PCRE2 8-bit pattern.
    fn pcre2_compile_8(
        pattern: *const u8,
        length: size_t,
        options: u32,
        errorcode: *mut c_int,
        erroroffset: *mut size_t,
        ccontext: *mut c_void,
    ) -> *mut c_void;

    /// Releases a compiled PCRE2 pattern.
    fn pcre2_code_free_8(code: *mut c_void);

    /// Allocates a match data block sized for one compiled pattern.
    fn pcre2_set_match_limit_8(match_data: *mut c_void, limit: u32) -> c_int;
    fn pcre2_set_depth_limit_8(match_data: *mut c_void, limit: u32) -> c_int;
    fn pcre2_match_data_create_from_pattern_8(
        code: *const c_void,
        gcontext: *mut c_void,
    ) -> *mut c_void;

    /// Releases a match data block.
    fn pcre2_match_data_free_8(match_data: *mut c_void);

    /// Executes a compiled pattern against a subject byte slice.
    fn pcre2_match_8(
        code: *const c_void,
        subject: *const u8,
        length: size_t,
        startoffset: size_t,
        options: u32,
        match_data: *mut c_void,
        mcontext: *mut c_void,
    ) -> c_int;

    /// Returns the number of offset pairs in one match data block.
    fn pcre2_get_ovector_count_8(match_data: *mut c_void) -> u32;

    /// Returns the offset pair array of one match data block.
    fn pcre2_get_ovector_pointer_8(match_data: *mut c_void) -> *mut size_t;
    fn pcre2_get_mark_8(match_data: *const c_void) -> *const u8;

    /// Renders a PCRE2 error code as text.
    fn pcre2_get_error_message_8(errorcode: c_int, buffer: *mut u8, bufflen: size_t) -> c_int;

    /// Queries PCRE2 build configuration (version string, JIT support).
    fn pcre2_config_8(what: u32, r#where: *mut c_void) -> c_int;

    /// Queries compiled-pattern metadata such as the name table.
    fn pcre2_pattern_info_8(code: *const c_void, what: u32, r#where: *mut c_void) -> c_int;
}

/// Returns the last preg error code, mirroring `preg_last_error()`.
pub(in crate::interpreter) fn eval_preg_last_error() -> c_int {
    EVAL_PREG_LAST_ERROR.with(|error| error.get())
}

/// Records the last preg error code.
pub(in crate::interpreter) fn eval_preg_set_last_error(code: c_int) {
    EVAL_PREG_LAST_ERROR.with(|error| error.set(code));
}

/// Returns PHP's `preg_last_error_msg()` text for one preg error code.
pub(in crate::interpreter) fn eval_preg_error_message(code: c_int) -> &'static str {
    match code {
        PREG_CODE_NO_ERROR => "No error",
        PREG_CODE_INTERNAL_ERROR => "Internal error",
        PREG_CODE_BACKTRACK_LIMIT_ERROR => "Backtrack limit exhausted",
        PREG_CODE_RECURSION_LIMIT_ERROR => "Recursion limit exhausted",
        PREG_CODE_BAD_UTF8_ERROR => "Malformed UTF-8 characters, possibly incorrectly encoded",
        PREG_CODE_BAD_UTF8_OFFSET_ERROR => {
            "The offset did not correspond to the beginning of a valid UTF-8 code point"
        }
        PREG_CODE_JIT_STACKLIMIT_ERROR => "JIT stack limit exhausted",
        _ => "Unknown error",
    }
}

/// Returns the linked PCRE2 version string for the `PCRE_VERSION` constant.
pub(in crate::interpreter) fn eval_pcre2_version() -> String {
    let mut buffer = [0u8; 64];
    let written = unsafe { pcre2_config_8(PCRE2_CONFIG_VERSION, buffer.as_mut_ptr().cast()) };
    if written <= 0 {
        return String::new();
    }
    let len = (written as usize).min(buffer.len());
    String::from_utf8_lossy(&buffer[..len]).into_owned()
}

/// Returns whether the linked PCRE2 was built with JIT support.
pub(in crate::interpreter) fn eval_pcre2_jit_support() -> bool {
    let mut supported: c_int = 0;
    unsafe { pcre2_config_8(PCRE2_CONFIG_JIT, (&mut supported) as *mut c_int as *mut c_void) };
    supported == 1
}

/// Maps a PCRE2 match error code to PHP's `PREG_*` error code.
fn pcre2_match_error_to_preg(code: c_int) -> c_int {
    match code {
        PCRE2_ERROR_MATCHLIMIT => PREG_CODE_BACKTRACK_LIMIT_ERROR,
        PCRE2_ERROR_RECURSIONLIMIT => PREG_CODE_RECURSION_LIMIT_ERROR,
        PCRE2_ERROR_BADUTFOFFSET => PREG_CODE_BAD_UTF8_OFFSET_ERROR,
        PCRE2_ERROR_JIT_STACKLIMIT => PREG_CODE_JIT_STACKLIMIT_ERROR,
        code if (PCRE2_ERROR_UTF8_ERR21..=PCRE2_ERROR_UTF8_ERR1).contains(&code) => {
            PREG_CODE_BAD_UTF8_ERROR
        }
        _ => PREG_CODE_INTERNAL_ERROR,
    }
}

/// Renders a PCRE2 compile error code as text via `pcre2_get_error_message_8`.
fn pcre2_error_text(code: c_int) -> String {
    let mut buffer = [0u8; 256];
    let written = unsafe {
        pcre2_get_error_message_8(code, buffer.as_mut_ptr(), buffer.len())
    };
    if written < 0 {
        return "unknown error".to_string();
    }
    String::from_utf8_lossy(&buffer[..buffer.len().min(written.max(0) as usize)]).into_owned()
}

/// Supported PHP regex modifiers after delimiter stripping.
#[derive(Default, Clone, Copy)]
pub(in crate::interpreter) struct EvalPregModifiers {
    pub(in crate::interpreter) case_insensitive: bool,
    pub(in crate::interpreter) multi_line: bool,
    pub(in crate::interpreter) dot_matches_new_line: bool,
    pub(in crate::interpreter) swap_greed: bool,
    pub(in crate::interpreter) unicode: bool,
    pub(in crate::interpreter) no_auto_capture: bool,
    pub(in crate::interpreter) extended: bool,
    pub(in crate::interpreter) anchored: bool,
    pub(in crate::interpreter) dollar_end_only: bool,
    pub(in crate::interpreter) dup_names: bool,
}

/// A pattern compilation failure carrying PCRE2's message and byte offset.
pub(in crate::interpreter) struct PregCompileError {
    pub(in crate::interpreter) message: String,
    pub(in crate::interpreter) offset: usize,
}

/// A compiled PCRE2 pattern plus a reusable match data block.
pub(in crate::interpreter) struct Regex {
    code: *mut c_void,
    match_data: *mut c_void,
    captures: usize,
    names: Vec<(Vec<u8>, usize)>,
}

impl Regex {
    /// Compiles a delimiter-stripped pattern with PHP regex modifiers.
    pub(in crate::interpreter) fn compile(
        body: &[u8],
        modifiers: EvalPregModifiers,
    ) -> Result<Self, PregCompileError> {
        let mut errorcode: c_int = 0;
        let mut erroroffset: size_t = 0;
        let code = unsafe {
            pcre2_compile_8(
                body.as_ptr(),
                body.len(),
                modifiers.options(),
                &mut errorcode,
                &mut erroroffset,
                std::ptr::null_mut(),
            )
        };
        if code.is_null() {
            return Err(PregCompileError {
                message: pcre2_error_text(errorcode),
                offset: erroroffset,
            });
        }
        let match_data =
            unsafe { pcre2_match_data_create_from_pattern_8(code, std::ptr::null_mut()) };
        if !match_data.is_null() {
            // php-src defaults: pcre.backtrack_limit=1000000, pcre.recursion_limit=100000.
            unsafe {
                pcre2_set_match_limit_8(match_data, 1_000_000);
                pcre2_set_depth_limit_8(match_data, 100_000);
            }
        }
        let captures = if match_data.is_null() {
            0
        } else {
            (unsafe { pcre2_get_ovector_count_8(match_data) }) as usize
        };
        eval_preg_set_last_error(PREG_CODE_NO_ERROR);
        Ok(Self {
            code,
            match_data,
            captures,
            names: read_name_table(code),
        })
    }

    /// Returns the pattern's (name, capture index) pairs in table order.
    pub(in crate::interpreter) fn named_captures(&self) -> &[(Vec<u8>, usize)] {
        &self.names
    }

    /// Returns the capture index for a named group, if the pattern has one.
    pub(in crate::interpreter) fn capture_index_by_name(&self, name: &[u8]) -> Option<usize> {
        self.names
            .iter()
            .find(|(group_name, _)| group_name == name)
            .map(|(_, index)| *index)
    }

    /// Returns the number of capture slots including the full match at index 0.
    pub(in crate::interpreter) fn captures_len(&self) -> usize {
        self.captures
    }

    /// Returns whether this regex matches the subject.
    pub(in crate::interpreter) fn is_match(&self, subject: &[u8]) -> bool {
        self.exec_at(subject, 0).is_some()
    }

    /// Returns the first capture set for this regex and subject.
    pub(in crate::interpreter) fn captures<'a>(&self, subject: &'a [u8]) -> Option<Captures<'a>> {
        self.exec_at(subject, 0)
    }

    /// Returns the first capture set at or after a byte offset.
    pub(in crate::interpreter) fn captures_from<'a>(
        &self,
        subject: &'a [u8],
        offset: usize,
    ) -> Option<Captures<'a>> {
        self.exec_at(subject, offset)
    }

    /// Returns every non-overlapping capture set for this regex and subject.
    pub(in crate::interpreter) fn captures_iter<'a>(
        &self,
        subject: &'a [u8],
    ) -> std::vec::IntoIter<Captures<'a>> {
        self.captures_iter_from(subject, 0)
    }

    /// Returns every non-overlapping capture set at or after a byte offset.
    pub(in crate::interpreter) fn captures_iter_from<'a>(
        &self,
        subject: &'a [u8],
        offset: usize,
    ) -> std::vec::IntoIter<Captures<'a>> {
        let mut captures = Vec::new();
        let mut cursor = offset.min(subject.len());
        while cursor <= subject.len() {
            let Some(next) = self.exec_at(subject, cursor) else {
                break;
            };
            let Some(full_match) = next.get(0) else {
                break;
            };
            let end = full_match.end();
            let start = full_match.start();
            captures.push(next);
            if end > start {
                cursor = end;
                continue;
            }
            // Empty match: mirror php-src's Perl-/g protocol. First retry anchored and
            // non-empty at the match end; if that fails, advance one UTF-8 code point.
            let retry = self.exec_at_options(
                subject,
                end,
                PCRE2_NO_UTF_CHECK | PCRE2_NOTEMPTY_ATSTART | PCRE2_ANCHORED,
            );
            let retry_end = retry.as_ref().and_then(|c| c.get(0)).map(|m| m.end());
            match retry_end {
                Some(end) if end > start => {
                    captures.push(retry.expect("checked above"));
                    cursor = end;
                }
                _ => {
                    let advanced = next_char_boundary(subject, end.min(subject.len()));
                    if advanced <= start {
                        break;
                    }
                    cursor = advanced;
                }
            }
        }
        captures.into_iter()
    }

    /// Executes this regex from a byte offset, returning capture offsets on match.
    fn exec_at<'a>(&self, subject: &'a [u8], start: usize) -> Option<Captures<'a>> {
        self.exec_at_options(subject, start, 0)
    }

    /// Executes this regex from a byte offset with extra PCRE2 match options.
    fn exec_at_options<'a>(
        &self,
        subject: &'a [u8],
        start: usize,
        extra_options: u32,
    ) -> Option<Captures<'a>> {
        if start > subject.len() {
            eval_preg_set_last_error(PREG_CODE_BAD_UTF8_OFFSET_ERROR);
            return None;
        }
        let rc = unsafe {
            pcre2_match_8(
                self.code,
                subject.as_ptr(),
                subject.len(),
                start,
                extra_options,
                self.match_data,
                std::ptr::null_mut(),
            )
        };
        if rc == PCRE2_ERROR_NOMATCH {
            eval_preg_set_last_error(PREG_CODE_NO_ERROR);
            return None;
        }
        if rc < 0 {
            eval_preg_set_last_error(pcre2_match_error_to_preg(rc));
            return None;
        }
        eval_preg_set_last_error(PREG_CODE_NO_ERROR);
        let count = unsafe { pcre2_get_ovector_count_8(self.match_data) } as usize;
        let ovector = unsafe { pcre2_get_ovector_pointer_8(self.match_data) };
        let mut matches = Vec::with_capacity(count);
        for index in 0..count {
            let pair_start = unsafe { *ovector.add(index * 2) };
            let pair_end = unsafe { *ovector.add(index * 2 + 1) };
            if pair_start == PCRE2_UNSET || pair_end == PCRE2_UNSET {
                matches.push(None);
            } else {
                matches.push(Some((pair_start as usize, pair_end as usize)));
            }
        }
        let mark_ptr = unsafe { pcre2_get_mark_8(self.match_data) };
        let mark = if mark_ptr.is_null() {
            None
        } else {
            let mut len = 0usize;
            while unsafe { *mark_ptr.add(len) } != 0 {
                len += 1;
            }
            Some(unsafe { std::slice::from_raw_parts(mark_ptr, len) }.to_vec())
        };
        Some(Captures {
            matches,
            mark,
            _subject: PhantomData,
        })
    }
}

impl Drop for Regex {
    /// Releases the match data block and compiled pattern when dropped.
    fn drop(&mut self) {
        unsafe {
            if !self.match_data.is_null() {
                pcre2_match_data_free_8(self.match_data);
            }
            if !self.code.is_null() {
                pcre2_code_free_8(self.code);
            }
        }
    }
}

/// Reads the name table of a compiled pattern into (name, capture index) pairs.
fn read_name_table(code: *mut c_void) -> Vec<(Vec<u8>, usize)> {
    let mut name_count: u32 = 0;
    let mut entry_size: u32 = 0;
    unsafe {
        pcre2_pattern_info_8(code, PCRE2_INFO_NAMECOUNT, (&mut name_count) as *mut u32 as *mut c_void);
        pcre2_pattern_info_8(code, PCRE2_INFO_NAMEENTRYSIZE, (&mut entry_size) as *mut u32 as *mut c_void);
    }
    if name_count == 0 || entry_size < 3 {
        return Vec::new();
    }
    let mut table_ptr: *const u8 = std::ptr::null();
    unsafe {
        pcre2_pattern_info_8(
            code,
            PCRE2_INFO_NAMETABLE,
            (&mut table_ptr) as *mut *const u8 as *mut c_void,
        );
    }
    if table_ptr.is_null() {
        return Vec::new();
    }
    let table_len = name_count as usize * entry_size as usize;
    let table = unsafe { std::slice::from_raw_parts(table_ptr, table_len) };
    let mut names = Vec::with_capacity(name_count as usize);
    for entry in table.chunks(entry_size as usize) {
        if entry.len() < 3 {
            continue;
        }
        let group = (u16::from_be_bytes([entry[0], entry[1]])) as usize;
        let name_bytes = entry[2..].split(|byte| *byte == 0).next().unwrap_or(&[]);
        names.push((name_bytes.to_vec(), group));
    }
    names
}

/// Returns the byte offset of the next UTF-8 code point after `index`.
fn next_char_boundary(subject: &[u8], index: usize) -> usize {
    let mut next = index + 1;
    while next < subject.len() && (subject[next] & 0xC0) == 0x80 {
        next += 1;
    }
    next
}

impl EvalPregModifiers {
    /// Converts parsed PHP modifiers into PCRE2 compile options.
    fn options(&self) -> u32 {
        let mut options = 0;
        if self.case_insensitive {
            options |= PCRE2_CASELESS;
        }
        if self.multi_line {
            options |= PCRE2_MULTILINE;
        }
        if self.dot_matches_new_line {
            options |= PCRE2_DOTALL;
        }
        if self.swap_greed {
            options |= PCRE2_UNGREEDY;
        }
        if self.unicode {
            options |= PCRE2_UTF | PCRE2_UCP;
        }
        if self.no_auto_capture {
            options |= PCRE2_NO_AUTO_CAPTURE;
        }
        if self.extended {
            options |= PCRE2_EXTENDED;
        }
        if self.anchored {
            options |= PCRE2_ANCHORED;
        }
        if self.dollar_end_only {
            options |= PCRE2_DOLLAR_ENDONLY;
        }
        if self.dup_names {
            options |= PCRE2_DUPNAMES;
        }
        options
    }
}

/// One regex match span.
#[derive(Clone, Copy)]
pub(in crate::interpreter) struct Match {
    start: usize,
    end: usize,
}

impl Match {
    /// Returns the match start byte offset.
    pub(in crate::interpreter) fn start(&self) -> usize {
        self.start
    }

    /// Returns the match end byte offset.
    pub(in crate::interpreter) fn end(&self) -> usize {
        self.end
    }
}

/// Capture offsets for one regex match.
pub(in crate::interpreter) struct Captures<'a> {
    matches: Vec<Option<(usize, usize)>>,
    mark: Option<Vec<u8>>,
    _subject: PhantomData<&'a [u8]>,
}

impl Captures<'_> {
    /// Returns the number of capture slots including the full match.
    pub(in crate::interpreter) fn len(&self) -> usize {
        self.matches.len()
    }

    /// Returns whether there are no capture slots.
    pub(in crate::interpreter) fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    /// Returns the match span for one capture slot.
    pub(in crate::interpreter) fn get(&self, index: usize) -> Option<Match> {
        let (start, end) = self.matches.get(index).copied().flatten()?;
        Some(Match { start, end })
    }

    /// Returns the `(*MARK:name)` payload of this match, if any.
    pub(in crate::interpreter) fn mark(&self) -> Option<&[u8]> {
        self.mark.as_deref()
    }
}
