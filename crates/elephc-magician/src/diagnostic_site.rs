//! Purpose:
//! Reads and publishes the PHP source position that runtime diagnostics report.
//! The generated runtime keeps it in process globals; interpreted code moves them.
//!
//! Called from:
//! - Eval, include and dynamic-callable entry, which publish a file and its first line.
//! - `EvalStmt::Line` and `EvalExpr::AtLine`, which move the line inside a body.
//! - `trigger_error()`, backtraces and warnings, which read the position.
//!
//! Key details:
//! - Compiled code publishes its own position before each call, so interpreted code restores
//!   the previous one whenever it returns, and republishes its own after calling out.
//! - The runtime keeps the published file pointer (`headers_sent()` reports it later), so file
//!   names are interned for the life of the process.
//! - Unit tests have no generated runtime, so they keep the position in a thread local.

use elephc_memory_contract::Charge;
use std::collections::HashSet;
use std::sync::Mutex;

#[cfg(not(test))]
mod slots {
    unsafe extern "C" {
        /// File named by the next runtime diagnostic, or null before the first one is published.
        #[link_name = "\u{1}_php_diagnostic_file"]
        static mut DIAGNOSTIC_FILE: *const u8;
        /// Byte length of `DIAGNOSTIC_FILE`.
        #[link_name = "\u{1}_php_diagnostic_file_len"]
        static mut DIAGNOSTIC_FILE_LEN: usize;
        /// Line named by the next runtime diagnostic.
        #[link_name = "\u{1}_php_diagnostic_line"]
        static mut DIAGNOSTIC_LINE: i64;
        /// Call line the next compiled PHP frame records for its backtrace and its warnings.
        #[link_name = "\u{1}_php_backtrace_next_line"]
        static mut BACKTRACE_NEXT_LINE: i64;
    }

    /// Loads the three runtime slots.
    #[inline]
    pub(super) fn load() -> (*const u8, usize, i64) {
        unsafe { (DIAGNOSTIC_FILE, DIAGNOSTIC_FILE_LEN, DIAGNOSTIC_LINE) }
    }

    /// Stores the file half of the runtime slots.
    #[inline]
    pub(super) fn store_file(file: *const u8, length: usize) {
        unsafe {
            DIAGNOSTIC_FILE = file;
            DIAGNOSTIC_FILE_LEN = length;
        }
    }

    /// Stores the line half of the runtime slots, for this frame and for one it may call.
    #[inline]
    pub(super) fn store_line(line: i64) {
        unsafe {
            DIAGNOSTIC_LINE = line;
            BACKTRACE_NEXT_LINE = line;
        }
    }
}

#[cfg(test)]
mod slots {
    use std::cell::Cell;

    thread_local! {
        static SITE: Cell<(*const u8, usize, i64)> = const { Cell::new((std::ptr::null(), 0, 0)) };
    }

    /// Loads the test thread's position.
    pub(super) fn load() -> (*const u8, usize, i64) {
        SITE.with(Cell::get)
    }

    /// Stores the file half of the test thread's position.
    pub(super) fn store_file(file: *const u8, length: usize) {
        SITE.with(|site| site.set((file, length, site.get().2)));
    }

    /// Stores the line half of the test thread's position.
    pub(super) fn store_line(line: i64) {
        SITE.with(|site| site.set((site.get().0, site.get().1, line)));
    }
}

/// One published source position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiagnosticSite {
    file: *const u8,
    length: usize,
    line: i64,
}

impl DiagnosticSite {
    /// Reads the position the runtime would report now.
    #[inline]
    pub(crate) fn current() -> Self {
        let (file, length, line) = slots::load();
        Self { file, length, line }
    }

    /// Makes this the reported position again.
    #[inline]
    pub(crate) fn publish(self) {
        slots::store_file(self.file, self.length);
        slots::store_line(self.line);
    }

    /// Returns the file name, or `None` before any position was published.
    pub(crate) fn file(&self) -> Option<String> {
        if self.file.is_null() || self.length == 0 {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(self.file, self.length) };
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    /// Returns the line number.
    pub(crate) const fn line(&self) -> i64 {
        self.line
    }
}

/// Restores the position that was current at its creation when it goes out of scope.
pub(crate) struct SiteGuard(DiagnosticSite);

impl SiteGuard {
    /// Remembers the current position without changing it, for a call that leaves the interpreter.
    #[inline]
    pub(crate) fn new() -> Self {
        Self(DiagnosticSite::current())
    }

    /// Enters a body: `file` when its declaring file is known, and the line it starts on.
    pub(crate) fn enter(file: Option<&'static str>, line: i64) -> Self {
        let guard = Self::new();
        enter_body(file, line);
        guard
    }
}

impl Drop for SiteGuard {
    /// Publishes the remembered position.
    #[inline]
    fn drop(&mut self) {
        self.0.publish();
    }
}

/// Publishes the start of a body whose caller keeps the previous position itself.
pub(crate) fn enter_body(file: Option<&'static str>, line: i64) {
    if let Some(file) = file {
        slots::store_file(file.as_ptr(), file.len());
    }
    slots::store_line(line);
}

/// Moves the reported line inside the current file and returns the line it replaced.
#[inline]
pub(crate) fn set_line(line: i64) -> i64 {
    let previous = slots::load().2;
    slots::store_line(line);
    previous
}

/// Returns a file name that lives as long as the process, or `None` for an empty name.
///
/// The runtime keeps the pointer, so each name is kept once and stays charged against
/// `memory_limit`: nested `eval()` builds names from the running line, so PHP code decides how
/// many there are.
pub(crate) fn intern(file: &str) -> Option<&'static str> {
    static FILES: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    if file.is_empty() {
        return None;
    }
    let mut files = FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let files = files.get_or_insert_with(HashSet::new);
    if let Some(known) = files.get(file) {
        return Some(known);
    }
    // The charge is never released, like the name it accounts for.
    std::mem::forget(Charge::new(file.len() + std::mem::size_of::<&str>())?);
    let name: &'static str = Box::leak(file.to_owned().into_boxed_str());
    files.insert(name);
    Some(name)
}

/// Returns the current file as an interned name, for a declaration that remembers it.
pub(crate) fn current_file() -> Option<&'static str> {
    DiagnosticSite::current().file().and_then(|file| intern(&file))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entering a body reports its file and line, and leaving it restores the caller's.
    #[test]
    fn guard_restores_the_callers_position() {
        let outer = SiteGuard::enter(intern("/app/main.php"), 3);
        {
            let _inner = SiteGuard::enter(intern("/app/lib.php"), 10);
            assert_eq!(set_line(12), 10);
            assert_eq!(DiagnosticSite::current().file().as_deref(), Some("/app/lib.php"));
            assert_eq!(DiagnosticSite::current().line(), 12);
        }
        assert_eq!(DiagnosticSite::current().file().as_deref(), Some("/app/main.php"));
        assert_eq!(DiagnosticSite::current().line(), 3);
        drop(outer);
    }

    /// A body whose declaring file is unknown keeps the caller's file.
    #[test]
    fn unknown_file_keeps_the_current_one() {
        let _outer = SiteGuard::enter(intern("/app/main.php"), 3);
        let _inner = SiteGuard::enter(None, 7);
        assert_eq!(DiagnosticSite::current().file().as_deref(), Some("/app/main.php"));
        assert_eq!(DiagnosticSite::current().line(), 7);
    }

    /// Interning returns one address per name and refuses an empty one.
    #[test]
    fn interned_names_are_shared() {
        let first = intern("/app/shared.php").unwrap();
        let second = intern(&String::from("/app/shared.php")).unwrap();
        assert!(std::ptr::eq(first, second));
        assert_eq!(intern(""), None);
    }

    /// A new name is charged once, and one over `memory_limit` is not kept.
    #[test]
    fn interned_names_are_charged() {
        use elephc_memory_contract::fake;
        fake::reset();
        intern("/app/charged.php").unwrap();
        let charged = fake::live();
        assert!(charged >= "/app/charged.php".len() as u64);
        intern("/app/charged.php").unwrap();
        assert_eq!(fake::live(), charged);
        fake::set_limit(charged);
        assert_eq!(intern("/app/refused.php"), None);
        fake::reset();
    }
}
