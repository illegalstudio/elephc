//! Purpose:
//! Reads and publishes the PHP source position that runtime diagnostics report.
//! The generated runtime keeps it in three process globals; interpreted code moves them.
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
//!   names are interned until the web request that used them ends. A command line program
//!   keeps them for the life of the process. Each kept name stays charged against
//!   `memory_limit`: nested `eval()` calls build ever longer ones.
//! - Unit tests have no generated runtime, so they keep the position in a thread local.

use std::cell::RefCell;
use std::collections::HashMap;

use elephc_memory_contract::Charge;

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

    /// Stores the line half of the runtime slots.
    #[inline]
    pub(super) fn store_line(line: i64) {
        unsafe { DIAGNOSTIC_LINE = line }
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

/// The kept file names, each with the allocation that backs it and the charge accounting for it.
type Files = HashMap<&'static str, (*mut str, Charge)>;

thread_local! {
    /// Interned file names of this thread.
    static FILES: RefCell<Files> = RefCell::new(Files::new());
}

/// Returns a file name that stays valid until the request ends, or `None` for an empty name and
/// for one the host refused to charge.
///
/// Each name is kept once, and stays charged against `memory_limit` with its table entry. A nested `eval()` builds its name from its caller's line, so the set
/// of names is not fixed: [`release_request_names`] returns them when a web request ends.
pub(crate) fn intern(file: &str) -> Option<&'static str> {
    if file.is_empty() {
        return None;
    }
    if let Some(known) = FILES.with(|files| files.borrow().get_key_value(file).map(|(name, _)| *name)) {
        return Some(known);
    }
    // Charged outside the borrow: past the limit this call ends the program, and whatever
    // runs then may publish a position of its own. The table keeps up to two slots a name.
    let charge = Charge::new(file.len() + 2 * std::mem::size_of::<(&str, *mut str, Charge)>())?;
    FILES.with(|files| {
        let allocation = Box::into_raw(file.to_owned().into_boxed_str());
        // The allocation is freed only by `release_request_names`, once nothing reads it.
        let name: &'static str = unsafe { &*allocation };
        files.borrow_mut().insert(name, (allocation, charge));
        Some(name)
    })
}

/// Frees every interned name and unpublishes the one the runtime still points at.
///
/// # Safety
/// No declaration, frame or runtime record that holds one of these names may be read again.
pub(crate) unsafe fn release_request_names() {
    let names = FILES.with(|files| std::mem::take(&mut *files.borrow_mut()));
    let published = slots::load().0;
    if names.keys().any(|name| name.as_ptr() == published) {
        slots::store_file(std::ptr::null(), 0);
    }
    let allocations: Vec<(*mut str, Charge)> = names.into_values().collect();
    for (allocation, _charge) in allocations {
        drop(unsafe { Box::from_raw(allocation) });
    }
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

    /// Releasing the request's names unpublishes an interned file and lets it be interned again.
    #[test]
    fn released_names_are_no_longer_published() {
        enter_body(intern("/app/main.php(3) : eval()'d code"), 1);
        unsafe { release_request_names() };
        assert_eq!(DiagnosticSite::current().file(), None);
        assert_eq!(intern("/app/main.php"), Some("/app/main.php"));
    }

    /// Interning returns one address per name and refuses an empty one.
    #[test]
    fn interned_names_are_shared() {
        let first = intern("/app/shared.php").unwrap();
        let second = intern(&String::from("/app/shared.php")).unwrap();
        assert!(std::ptr::eq(first, second));
        assert_eq!(intern(""), None);
    }

    /// A kept name stays charged against `memory_limit`, once however often it is interned,
    /// until the request releases it, and a name the host refuses is not kept.
    #[test]
    fn interned_names_are_charged_once() {
        elephc_memory_contract::fake::reset();
        let name = "/app/charged.php(3) : eval()'d code";
        intern(name).unwrap();
        let charged = elephc_memory_contract::fake::live();
        assert!(charged >= name.len() as u64, "{charged}");
        intern(name).unwrap();
        assert_eq!(elephc_memory_contract::fake::live(), charged);
        elephc_memory_contract::fake::set_limit(charged);
        assert_eq!(intern("/app/refused.php"), None);
        assert_eq!(elephc_memory_contract::fake::live(), charged);
        unsafe { release_request_names() };
        assert_eq!(elephc_memory_contract::fake::live(), 0);
        elephc_memory_contract::fake::reset();
    }
}
