//! Purpose:
//! Normalizes php CLI display diagnostics for the integration suites that assert a program's
//! own output and its diagnostics on separate streams.
//!
//! Called from:
//! - Each suite that spawns a compiled binary mounts it with `#[path = "support/display_diagnostics.rs"]`.
//!
//! Key details:
//! - `display_errors=1` (php CLI's default) renders `\nWarning: <msg> in <file> on line <n>\n`
//!   through the output layer, so the released binary interleaves diagnostics with program
//!   output exactly as php does. The unit suites predate that surface and assert diagnostics on
//!   stderr; this helper recovers their assertion model without touching the binary.
//! - TWO MODES, because the suites pin different things. `split` moves the display line
//!   verbatim (php's separator newline and ` in <file> on line <n>` tail included), which is
//!   what a suite that pins the full location expects. `split_message` moves the bare message
//!   and drops the separator, for suites pinned against php's message body alone.
//! - THE LOCATION IS PHP-VISIBLE. Neither mode changes the binary; the php-src audit
//!   (`scripts/curl/php_src_tests/run_php_src_tests.py`) compares the raw stdout/stderr against
//!   php and remains the authority for the complete display surface.

/// One diagnostic level php's display copy spells at the start of a line.
const LEVELS: [&str; 4] = ["Warning: ", "Notice: ", "Deprecated: ", "Strict Standards: "];

/// Moves each display line to stderr verbatim, keeping php's separator and location.
pub fn split(stdout: String, stderr: String) -> (String, String) {
    split_with(stdout, stderr, true)
}

/// Moves each display line to stderr as php's message body alone (no separator, no location).
pub fn split_message(stdout: String, stderr: String) -> (String, String) {
    split_with(stdout, stderr, false)
}

/// Shared scanner: one display line is the separator newline (optional) plus a level prefix;
/// everything else is program output.
fn split_with(stdout: String, stderr: String, verbatim: bool) -> (String, String) {
    let mut program = String::with_capacity(stdout.len());
    let mut diagnostics = stderr;
    let chunks: Vec<&str> = stdout.split_inclusive('\n').collect();
    for (index, chunk) in chunks.iter().enumerate() {
        let text = chunk.trim_end_matches('\n');
        let is_level = LEVELS.iter().any(|level| text.starts_with(level));
        if is_level {
            // php writes one newline before the display line; keep it in verbatim mode.
            if verbatim {
                diagnostics.push('\n');
                diagnostics.push_str(text);
            } else {
                diagnostics.push_str(strip_location(text));
            }
            diagnostics.push('\n');
            continue;
        }
        // The separator newline is the blank line php writes immediately before a display line.
        let precedes_display = text.is_empty()
            && chunks.get(index + 1).is_some_and(|next| {
                LEVELS.iter().any(|level| next.trim_end_matches('\n').starts_with(level))
            });
        if precedes_display {
            continue;
        }
        program.push_str(chunk);
    }
    (program, diagnostics)
}

/// Keeps the display lines on stdout but drops php's separator and location tail.
///
/// For suites that pin the display copy in place on stdout (php's real surface) while asserting
/// php's message body alone.
pub fn normalize_stdout(stdout: String) -> String {
    let mut out = String::with_capacity(stdout.len());
    for chunk in stdout.split_inclusive('\n') {
        // php writes one newline before every display line; keep it (it is part of the CLI
        // surface) and strip only the location tail so the suite can pin php's message body.
        let body = chunk.strip_prefix('\n').unwrap_or(chunk);
        let text = body.trim_end_matches('\n');
        let is_level = LEVELS.iter().any(|level| text.starts_with(level));
        if is_level {
            if chunk.starts_with('\n') {
                out.push('\n');
            }
            out.push_str(strip_location(text));
            out.push('\n');
        } else {
            out.push_str(chunk);
        }
    }
    out
}

/// Removes php's ` in <file> on line <n>` tail from one display line, when present.
fn strip_location(line: &str) -> &str {
    let Some(on_line) = line.rfind(" on line ") else {
        return line;
    };
    if !line[on_line + " on line ".len()..].bytes().all(|byte| byte.is_ascii_digit()) {
        return line;
    }
    let Some(in_file) = line[..on_line].rfind(" in ") else {
        return line;
    };
    &line[..in_file]
}

#[cfg(test)]
mod tests {
    use super::{split, split_message};

    /// The verbatim mode keeps php's separator newline and location on stderr.
    #[test]
    fn verbatim_mode_keeps_separator_and_location() {
        let (program, diagnostics) = split(
            "A\n\nWarning: boom in /tmp/a.php on line 3\ndone\n".to_string(),
            String::new(),
        );
        assert_eq!(program, "A\ndone\n");
        assert_eq!(diagnostics, "\nWarning: boom in /tmp/a.php on line 3\n");
    }

    /// The message mode drops both, matching suites pinned against php's message body.
    #[test]
    fn message_mode_drops_separator_and_location() {
        let (program, diagnostics) = split_message(
            "A\n\nWarning: boom in /tmp/a.php on line 3\ndone\n".to_string(),
            String::new(),
        );
        assert_eq!(program, "A\ndone\n");
        assert_eq!(diagnostics, "Warning: boom\n");
    }

    /// A message that merely contains " in " without the location tail is preserved verbatim.
    #[test]
    fn message_without_a_location_tail_is_untouched() {
        let (program, diagnostics) =
            split_message("\nNotice: found it in the list\nB\n".to_string(), String::new());
        assert_eq!(program, "B\n");
        assert_eq!(diagnostics, "Notice: found it in the list\n");
    }

    /// The in-place mode keeps the message on stdout without the separator or location.
    #[test]
    fn in_place_mode_keeps_the_message_on_stdout() {
        let normalized = super::normalize_stdout(
            "A\n\nWarning: boom in /tmp/a.php on line 3\ndone\n".to_string(),
        );
        assert_eq!(normalized, "A\n\nWarning: boom\ndone\n");
    }

    /// Pre-existing stderr content is kept ahead of the moved display lines.
    #[test]
    fn existing_stderr_is_preserved() {
        let (_, diagnostics) = split_message(
            "Warning: second in /tmp/a.php on line 9\n".to_string(),
            "Warning: first\n".to_string(),
        );
        assert_eq!(diagnostics, "Warning: first\nWarning: second\n");
    }
}
