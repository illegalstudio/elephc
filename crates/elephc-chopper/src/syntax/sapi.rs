//! Purpose:
//! Holds the compile-time SAPI the front end consults while scanning.
//!
//! Called from:
//! - The syntax lexer, before a file's first token is scanned.
//! - The compiler's `sapi` module, which publishes the mode of the current compilation.
//!
//! Key details:
//! - PHP's CLI removes a leading `#!` line from every file it compiles, while a web SAPI emits
//!   those bytes as inline HTML like any other text before `<?php`. The rule is the SAPI for the
//!   whole compilation, not "the first file".
//! - Held thread-locally because one process can compile both `--web` and CLI programs.

use std::cell::Cell;

thread_local! {
    /// True while this thread compiles for a web SAPI; the CLI answer is the default, which is
    /// also what a thread that never published anything (a unit test lexing a snippet) gets.
    static WEB_SAPI: Cell<bool> = const { Cell::new(false) };
}

/// Publishes the compile mode for this thread's front end.
pub fn set_web(web: bool) {
    WEB_SAPI.with(|flag| flag.set(web));
}

/// Returns the compile mode published for this thread's front end.
pub fn is_web() -> bool {
    WEB_SAPI.with(|flag| flag.get())
}

/// Whether a leading `#!` line is removed from every compiled file, as PHP's CLI does.
pub fn skips_leading_shebang() -> bool {
    WEB_SAPI.with(|flag| !flag.get())
}

/// Splits a leading shebang line off `source` when this compile mode removes it.
///
/// Returns the source to scan and the physical line its first byte sits on. PHP keeps the
/// numbering (a `throw` on physical line 3 of a shebang file reports line 3), so the bytes go but
/// the line counter does not: the scan restarts at line 2 over the remainder.
pub fn strip_leading_shebang(source: &str) -> (&str, usize) {
    if !source.starts_with("#!") || !skips_leading_shebang() {
        return (source, 1);
    }
    match source.find('\n') {
        // The newline goes with the line: php prints `PLAIN\nhi\n`, not `\nPLAIN\nhi\n`, for a
        // shebang followed by inline text.
        Some(end) => (&source[end + 1..], 2),
        // A file that is nothing but a shebang compiles to an empty program.
        None => ("", 1),
    }
}
