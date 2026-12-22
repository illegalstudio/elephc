//! Purpose:
//! Routes the compiler's non-fatal output (warnings, deprecations and notes) either to the
//! terminal, as the `elephc` command line does, or into a per-thread collector that the
//! library API returns to its caller.
//!
//! Called from:
//! - `crate::errors::report_warning()` and every compile-path site that prints a note line.
//! - `crate::progress` and `crate::timings`, which stay silent while a collector is installed.
//! - `crate::api::Compiler`, which installs the collector around one compilation.
//!
//! Key details:
//! - Terminal mode is the default, so the command line keeps its exact output.
//! - The collector is thread-local: a compilation runs on one thread, and parallel
//!   compilations on other threads keep their own collectors.
//! - Guards nest: dropping one restores whatever the thread had before it.

use std::cell::RefCell;

use super::CompileWarning;

/// How serious a collected plain-text line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineSeverity {
    /// Something the user should look at, the build still succeeds.
    Warning,
    /// Information about how the compiler decided something.
    Note,
}

/// One non-fatal message raised while a collector was installed.
#[derive(Clone, Debug)]
pub enum Collected {
    /// A structured compiler warning or deprecation with its source span.
    Warning(CompileWarning),
    /// A plain-text line the command line prints verbatim on stderr.
    Line {
        /// Whether the line warns or informs.
        severity: LineSeverity,
        /// The exact text the command line would print.
        text: String,
    },
}

thread_local! {
    /// The installed collector of this thread, `None` in terminal mode.
    static COLLECTOR: RefCell<Option<Vec<Collected>>> = const { RefCell::new(None) };
}

/// Restores the previous output mode of the thread when dropped.
pub(crate) struct CollectGuard {
    /// The thread's collector before this guard was installed, `None` in terminal mode.
    previous: Option<Vec<Collected>>,
}

impl CollectGuard {
    /// Takes every message collected since the guard was installed, in the order raised.
    pub(crate) fn take(&self) -> Vec<Collected> {
        COLLECTOR.with(|slot| {
            slot.borrow_mut()
                .as_mut()
                .map(std::mem::take)
                .unwrap_or_default()
        })
    }
}

impl Drop for CollectGuard {
    /// Reinstates the thread's previous collector, or terminal mode when it had none.
    fn drop(&mut self) {
        let previous = self.previous.take();
        COLLECTOR.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Installs an empty collector on this thread until the returned guard is dropped.
pub(crate) fn begin_collecting() -> CollectGuard {
    let previous = COLLECTOR.with(|slot| slot.borrow_mut().replace(Vec::new()));
    CollectGuard { previous }
}

/// Whether this thread collects output instead of printing it.
pub(crate) fn is_collecting() -> bool {
    COLLECTOR.with(|slot| slot.borrow().is_some())
}

/// Stores `item` when a collector is installed and reports whether it did.
fn collect(item: Collected) -> Result<(), Collected> {
    COLLECTOR.with(|slot| match slot.borrow_mut().as_mut() {
        Some(collected) => {
            collected.push(item);
            Ok(())
        }
        None => Err(item),
    })
}

/// Collects a structured warning, returning `false` in terminal mode so the caller prints it.
pub(crate) fn collect_warning(warning: &CompileWarning) -> bool {
    collect(Collected::Warning(warning.clone())).is_ok()
}

/// Prints `text` on stderr in terminal mode, or collects it with `severity`.
pub(crate) fn emit_line(severity: LineSeverity, text: impl Into<String>) {
    let text = text.into();
    if let Err(Collected::Line { text, .. }) = collect(Collected::Line { severity, text }) {
        eprintln!("{text}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guard collects lines, and dropping it returns the thread to terminal mode.
    #[test]
    fn guard_collects_and_restores_terminal_mode() {
        assert!(!is_collecting());
        {
            let guard = begin_collecting();
            emit_line(LineSeverity::Note, "first");
            emit_line(LineSeverity::Warning, "second");
            let collected = guard.take();
            assert_eq!(collected.len(), 2);
            assert!(matches!(
                &collected[1],
                Collected::Line { severity: LineSeverity::Warning, text } if text == "second"
            ));
            assert!(guard.take().is_empty());
        }
        assert!(!is_collecting());
    }

    /// A nested guard keeps its own messages and gives the outer guard back its own.
    #[test]
    fn nested_guards_keep_separate_messages() {
        let outer = begin_collecting();
        emit_line(LineSeverity::Note, "outer");
        {
            let inner = begin_collecting();
            emit_line(LineSeverity::Note, "inner");
            assert_eq!(inner.take().len(), 1);
        }
        assert!(is_collecting());
        let collected = outer.take();
        assert_eq!(collected.len(), 1);
        assert!(matches!(&collected[0], Collected::Line { text, .. } if text == "outer"));
    }
}
