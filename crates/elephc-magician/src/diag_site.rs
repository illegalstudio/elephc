//! Purpose:
//! Publishes the eval'd code's file and line into the native diagnostic site words
//! (`_php_diagnostic_file`, `_php_diagnostic_file_len`, `_php_diagnostic_line`), so every
//! native reader (warnings, notices, fatals, `last_error`, throwable creation) reports
//! `FILE(N) : eval()'d code` and the line inside the fragment instead of the `eval()` call site.
//!
//! Called from:
//! - `crate::ffi::execute` and `crate::interpreter::include_exec` around each eval run.
//! - `EvalStmt::Line` execution through `ElephcEvalContext::publish_site_line()`.
//!
//! Key details:
//! - File strings are interned for the life of the process: the native words keep raw pointers,
//!   and a throwable or a log record may read them after the fragment returned.
//! - A run saves the caller's three words and restores them when it ends, on every exit path
//!   (the run is wrapped in a closure, so `?` returns and thrown outcomes restore too).
//! - Test builds keep the words in thread-local cells because the generated runtime that
//!   defines the real symbols is not linked into the crate's unit tests.

use std::collections::HashMap;
use std::sync::Mutex;

#[cfg(not(test))]
unsafe extern "C" {
    // The generated runtime defines these as `_php_diagnostic_*` on every target; Mach-O adds
    // its own leading underscore to a C name, so the macOS link name drops ours.
    #[cfg_attr(target_vendor = "apple", link_name = "php_diagnostic_file")]
    #[cfg_attr(not(target_vendor = "apple"), link_name = "_php_diagnostic_file")]
    static mut _php_diagnostic_file: usize;
    #[cfg_attr(target_vendor = "apple", link_name = "php_diagnostic_file_len")]
    #[cfg_attr(not(target_vendor = "apple"), link_name = "_php_diagnostic_file_len")]
    static mut _php_diagnostic_file_len: u64;
    #[cfg_attr(target_vendor = "apple", link_name = "php_diagnostic_line")]
    #[cfg_attr(not(target_vendor = "apple"), link_name = "_php_diagnostic_line")]
    static mut _php_diagnostic_line: u64;
}

#[cfg(test)]
thread_local! {
    static TEST_SITE: std::cell::Cell<(usize, u64, u64)> = const { std::cell::Cell::new((0, 0, 0)) };
}

/// One published diagnostic site: file pointer, file length and one-based line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Site {
    pub file: usize,
    pub file_len: u64,
    pub line: u64,
}

/// Interned file strings keyed by their text; entries are leaked so published pointers stay valid.
static INTERNED: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);

/// Returns the process-lifetime copy of `text`, creating it on first use.
pub(crate) fn intern(text: &str) -> &'static str {
    let mut guard = INTERNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    if let Some(found) = table.get(text) {
        return found;
    }
    let leaked: &'static str = Box::leak(text.to_owned().into_boxed_str());
    table.insert(text.to_owned(), leaked);
    leaked
}

/// Capacity of the site table the native location decoder indexes (entry 0 is never used).
const SITE_CAPACITY: usize = 1 << 14;

/// The process-wide table of eval file strings: one 16-byte `{ptr, len}` entry per distinct site.
struct SiteTable {
    base: usize,
    ids: HashMap<usize, u32>,
    next: u32,
}

/// Lazily created table; its address is published once to the native `_eval_site_table` word.
static SITES: Mutex<Option<SiteTable>> = Mutex::new(None);

thread_local! {
    /// Site id of the eval fragment running on this thread, or 0 outside eval.
    static ACTIVE_ID: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(not(test))]
unsafe extern "C" {
    // Defined by the generated runtime next to the diagnostic words; same Mach-O naming rule.
    #[cfg_attr(target_vendor = "apple", link_name = "eval_site_table")]
    #[cfg_attr(not(target_vendor = "apple"), link_name = "_eval_site_table")]
    static mut _eval_site_table: usize;
    fn __elephc_eval_throwable_set_site(cell: *mut crate::value::RuntimeCell, site_id: u64, line: u64);
}

#[cfg(not(test))]
unsafe extern "C" {
    // The activation-record chain head and the published call-site line: runtime comm symbols.
    #[cfg_attr(target_vendor = "apple", link_name = "exc_call_frame_top")]
    #[cfg_attr(not(target_vendor = "apple"), link_name = "_exc_call_frame_top")]
    static mut _exc_call_frame_top: usize;
    #[cfg_attr(target_vendor = "apple", link_name = "php_backtrace_next_line")]
    #[cfg_attr(not(target_vendor = "apple"), link_name = "_php_backtrace_next_line")]
    static mut _php_backtrace_next_line: u64;
    /// Frame reader of the eval() pseudo-frame (prints it, or builds its backtrace element).
    fn __elephc_eval_frame_reader();
}

/// Flag and id encoding shared with the native location words (`THROWABLE_EVAL_SITE_FLAG`).
const SITE_FLAG: u64 = 1 << 62;

/// Encodes a source line as a call-site word: plain outside eval, flagged with the site id inside.
fn call_site_word(line: u64, id: u32) -> u64 {
    if id == 0 { line } else { SITE_FLAG | (u64::from(id) << 32) | (line & 0xffff_ffff) }
}

/// Publishes the running fragment's current line as the call site of the next compiled call.
///
/// A compiled callee's activation record copies `_php_backtrace_next_line`, so its trace frame
/// prints `FILE(N) : eval()'d code(LINE)` instead of a stale compiled call site.
pub(crate) fn publish_next_call_site() {
    let id = ACTIVE_ID.with(|active| active.get());
    if id == 0 {
        return;
    }
    #[cfg(not(test))]
    unsafe {
        std::ptr::addr_of_mut!(_php_backtrace_next_line).write(call_site_word(current().line, id));
    }
}

/// A stack activation record linked into the native chain while an eval fragment runs.
///
/// Layout follows the compiled activation prefix (`[0]` link, `[8]` cleanup, `[16]` frame,
/// `[24]` reader, `[32]` caller line, `[40]` owner visitor) plus the `eval()` call-site word at
/// `[48]`. Cleanup, frame, line and visitor stay zero, so only trace walkers act on it.
///
/// The record lives in storage the caller keeps on the running native stack (never the Rust heap):
/// the collector walking a suspended coroutine's saved chain accepts only records inside that
/// coroutine's mapped stack, and stops at the first foreign one, which would hide every compiled
/// activation below it and leak the owners they hold.
pub(crate) struct EvalFrame<'a> {
    words: &'a mut [u64; 8],
}

impl<'a> EvalFrame<'a> {
    /// Links an `eval()` pseudo-frame stored in `words` whose call site is `caller_word`,
    /// hiding nothing else.
    pub(crate) fn enter(words: &'a mut [u64; 8], caller_word: u64) -> Self {
        *words = [0u64; 8];
        words[6] = caller_word;
        #[cfg(not(test))]
        unsafe {
            words[0] = std::ptr::addr_of!(_exc_call_frame_top).read() as u64;
            words[3] = __elephc_eval_frame_reader as *const () as usize as u64;
            std::ptr::addr_of_mut!(_exc_call_frame_top).write(words.as_ptr() as usize);
        }
        Self { words }
    }
}

impl Drop for EvalFrame<'_> {
    /// Unlinks the record, restoring the chain head the fragment started from.
    fn drop(&mut self) {
        #[cfg(not(test))]
        unsafe {
            std::ptr::addr_of_mut!(_exc_call_frame_top).write(self.words[0] as usize);
        }
    }
}

/// Encodes the call-site word of an `eval()` made from the code that is running now.
pub(crate) fn enclosing_call_site_word(call_line: u64) -> u64 {
    call_site_word(call_line, ACTIVE_ID.with(|active| active.get()))
}

/// Returns the table id of an eval site, registering it on first use; 0 when the table is full.
///
/// The native `getFile()` decoder reads `{file ptr, file len}` at `base + id * 16`, so entries
/// are written once and never moved: the table is a fixed-capacity leaked allocation.
pub(crate) fn site_id(site: Site) -> u32 {
    let mut guard = SITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(|| {
        let entries: &'static mut [(usize, u64)] =
            Box::leak(vec![(0usize, 0u64); SITE_CAPACITY].into_boxed_slice());
        let base = entries.as_mut_ptr() as usize;
        #[cfg(not(test))]
        unsafe {
            std::ptr::addr_of_mut!(_eval_site_table).write(base);
        }
        SiteTable { base, ids: HashMap::new(), next: 1 }
    });
    if let Some(id) = table.ids.get(&site.file) {
        return *id;
    }
    if table.next as usize >= SITE_CAPACITY {
        return 0;
    }
    let id = table.next;
    table.next += 1;
    unsafe {
        let entry = (table.base as *mut (usize, u64)).add(id as usize);
        entry.write((site.file, site.file_len));
    }
    table.ids.insert(site.file, id);
    id
}

/// Replaces the active eval site id and returns the previous one.
pub(crate) fn set_active_id(id: u32) -> u32 {
    ACTIVE_ID.with(|cell| cell.replace(id))
}

/// Stamps a freshly allocated Throwable with the running eval fragment's file and current line.
///
/// A no-op outside eval, for non-Throwable objects (the native setter checks) and in unit tests.
pub(crate) fn stamp_throwable(cell: *mut crate::value::RuntimeCell) {
    let id = ACTIVE_ID.with(|active| active.get());
    if id == 0 {
        return;
    }
    #[cfg(not(test))]
    unsafe {
        __elephc_eval_throwable_set_site(cell, u64::from(id), current().line & 0xffff_ffff);
    }
    #[cfg(test)]
    let _ = cell;
}

/// Reads the currently published native site.
pub(crate) fn current() -> Site {
    #[cfg(not(test))]
    unsafe {
        Site {
            file: std::ptr::addr_of!(_php_diagnostic_file).read(),
            file_len: std::ptr::addr_of!(_php_diagnostic_file_len).read(),
            line: std::ptr::addr_of!(_php_diagnostic_line).read(),
        }
    }
    #[cfg(test)]
    TEST_SITE.with(|cell| {
        let (file, file_len, line) = cell.get();
        Site { file, file_len, line }
    })
}

/// Publishes a complete site (file pointer, length and line).
pub(crate) fn publish(site: Site) {
    #[cfg(not(test))]
    unsafe {
        std::ptr::addr_of_mut!(_php_diagnostic_file).write(site.file);
        std::ptr::addr_of_mut!(_php_diagnostic_file_len).write(site.file_len);
        std::ptr::addr_of_mut!(_php_diagnostic_line).write(site.line);
    }
    #[cfg(test)]
    TEST_SITE.with(|cell| cell.set((site.file, site.file_len, site.line)));
}

/// Publishes only the line, keeping the published file.
pub(crate) fn publish_line(line: u64) {
    let mut site = current();
    site.line = line;
    publish(site);
}

/// Runs a call into compiled code and re-publishes the site that was current before it.
///
/// Compiled statements overwrite the native site words with their own file and line, so a
/// warning raised in eval right after such a call would otherwise report the callee's location.
/// The cost is three loads and three stores per call-out, not per statement.
pub(crate) fn preserved<R>(run: impl FnOnce() -> R) -> R {
    let before = current();
    publish_next_call_site();
    let result = run();
    publish(before);
    result
}

/// Builds the site for an interned eval file name at a line.
pub(crate) fn site_for(file: &str, line: u64) -> Site {
    let file = intern(file);
    Site { file: file.as_ptr() as usize, file_len: file.len() as u64, line }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Interning returns one stable pointer per text.
    #[test]
    fn interning_is_stable() {
        let first = intern("a.php(3) : eval()'d code");
        let second = intern("a.php(3) : eval()'d code");
        assert_eq!(first.as_ptr(), second.as_ptr());
    }

    /// A published site reads back whole, and a saved site can be restored.
    #[test]
    fn publish_and_restore_round_trip() {
        let saved = current();
        let site = site_for("x.php(1) : eval()'d code", 7);
        publish(site);
        assert_eq!(current(), site);
        publish(saved);
        assert_eq!(current(), saved);
    }
}
