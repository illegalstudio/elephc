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
