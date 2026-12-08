//! Purpose:
//! Formats compiler errors and warnings for terminal output.
//! Converts optional file and span metadata into concise source-location diagnostics.
//!
//! Called from:
//! - `crate::errors::report()` and `crate::errors::report_warning()`.
//!
//! Key details:
//! - Formatting stays intentionally simple because callers may report diagnostics during early pipeline failure.
//! - Color is a presentation layer: `terminal_style` decides it, and a piped diagnostic keeps
//!   the historical one-line text. Source snippets and `help:` lines follow an interactive
//!   stderr instead, so `NO_COLOR`/`--color=never` on a terminal still gets context.
//! - A diagnostic whose span was lexed from an included or autoloaded file names that file
//!   (`Span::source_path`), ahead of any entry-filename tag. The pipeline also registers the entry.

use super::{CompileError, CompileWarning};

/// Prints a compiler error to stderr with optional source location.
///
/// Format varies based on available metadata:
/// - With file, line, and column: `error[file:line:col]: message`
/// - With file only: `error[file]: message`
/// - With line and column only: `error[line:col]: message` (a node with no registered source)
/// - With no location metadata: `error: message`
///
/// An error whose span was lexed from an included or autoloaded file names that file
/// (`Span::source_path`), so a checker or lowering error inside a class file says which file it
/// is in, even when the pipeline tagged it with the entry filename.
///
/// On a colorized terminal, a readable source line and caret follow the heading. Plain output
/// keeps the historical one-line diagnostic.
///
/// Recursively prints any related errors attached to the main error.
pub fn print_error(error: &CompileError) {
    use crate::terminal_style::{self, Glyph, Role};
    crate::progress::failure();
    let file = diagnostic_file(&error.file, error.span);
    let plain = format_diagnostic("error", &file, error.span, &error.message);
    let interactive = terminal_style::stderr_is_term();
    if interactive || terminal_style::stderr_colors_enabled() {
        eprintln!(
            "{} {}",
            terminal_style::paint_err(Role::Error, terminal_style::glyph(Glyph::Cross)),
            terminal_style::paint_err(Role::Error, &plain)
        );
    } else {
        eprintln!("{}", plain);
    }
    if interactive {
        print_source_snippet(&file, error.span, Role::Error);
        print_help_line(error.kind, &error.message);
    }
    for related in &error.related {
        print_error(related);
    }
}

/// Prints a compiler warning to stderr with optional line and column.
///
/// Format varies based on available metadata:
/// - With a registered source file: `warning[file:line:col]: message`
/// - With line and column only: `warning[line:col]: message`
/// - With no location metadata: `warning: message`
pub fn print_warning(warning: &CompileWarning) {
    use crate::terminal_style::{self, Glyph, Role};
    if warning_span_is_internal(warning.span) {
        return;
    }
    let kind = match warning.kind {
        crate::errors::WarningKind::Warning => "warning",
        crate::errors::WarningKind::Deprecation => "deprecated",
    };
    let file = diagnostic_file(&None, warning.span);
    let plain = format_diagnostic(kind, &file, warning.span, &warning.message);
    let interactive = terminal_style::stderr_is_term();
    crate::progress::suspend(|| {
        if interactive || terminal_style::stderr_colors_enabled() {
            eprintln!(
                "{} {}",
                terminal_style::paint_err(Role::Warning, terminal_style::glyph(Glyph::Warning)),
                terminal_style::paint_err(Role::Warning, &plain)
            );
        } else {
            eprintln!("{}", plain);
        }
        if interactive {
            print_source_snippet(&file, warning.span, Role::Warning);
            print_help_line(
                crate::errors::CompileErrorKind::General,
                &warning.message,
            );
        }
    });
}

/// Returns whether a warning span belongs to compiler-generated or injected prelude code
/// whose diagnostics must stay silent instead of naming the user's entry file.
fn warning_span_is_internal(span: crate::span::Span) -> bool {
    !span.is_from_source()
        || span
            .source_path()
            .is_some_and(|path| path.starts_with("<elephc-prelude:"))
}

/// Prints a contextual `help:` suggestion below a colorized diagnostic.
fn print_help_line(kind: crate::errors::CompileErrorKind, message: &str) {
    let Some(help) = diagnostic_help(kind, message) else {
        return;
    };
    eprintln!(
        "  {} {}",
        crate::terminal_style::paint_err(crate::terminal_style::Role::Link, "help:"),
        help
    );
}

/// Returns a concrete next action for common diagnostics.
///
/// Suggestions are deliberately short and derived from the error class/message; an unknown
/// diagnostic gets no invented advice.
fn diagnostic_help(
    kind: crate::errors::CompileErrorKind,
    message: &str,
) -> Option<String> {
    use crate::errors::CompileErrorKind;
    match kind {
        CompileErrorKind::ExpectedSemicolon => {
            return Some("add the missing semicolon before the reported token".to_string());
        }
        CompileErrorKind::ExpectedVariable => {
            return Some("write this parameter or capture as a `$variable`".to_string());
        }
        CompileErrorKind::AotLiteralRequired => {
            return Some(
                "pass a compile-time literal; the AOT backend cannot defer this argument"
                    .to_string(),
            );
        }
        CompileErrorKind::UnsupportedRuntimeConstruct => {
            return Some(
                "this form is unavailable in the selected runtime profile; see \
                 https://github.com/illegalstudio/elephc/blob/main/docs/php/types.md"
                    .to_string(),
            );
        }
        CompileErrorKind::General => {}
    }

    if let Some(rest) = message
        .strip_prefix("Undefined variable: ")
        .or_else(|| message.strip_prefix("Undefined variable "))
    {
        let name = rest
            .split(|ch: char| ch.is_whitespace() || ch == '(')
            .next()
            .unwrap_or("this variable");
        return Some(format!(
            "assign {name} before this line, or check the spelling"
        ));
    }
    if message.starts_with("Undefined function: ") {
        return Some("check the function name, or declare/import it before this line".to_string());
    }
    if message.starts_with("Undefined method: ") {
        return Some("check the method name and the receiver's declared type".to_string());
    }
    if message.starts_with("Undefined class") || message.starts_with("Undefined type") {
        return Some("check the class name, its namespace, or the autoload map".to_string());
    }
    if message.contains("Array union requires both operands to be arrays") {
        return Some("ensure both operands are arrays before using `+`".to_string());
    }
    if message.contains("Array union requires compatible indexed array element types") {
        return Some("make the two array element types compatible before using `+`".to_string());
    }
    if message.contains("Unexpected token") {
        return Some(
            "complete or remove the token before the reported position".to_string(),
        );
    }
    if message.contains("expects")
        && message.contains("got")
        && (message.contains("parameter")
            || message.contains("property")
            || message.contains("return"))
    {
        return Some("convert the value or widen the expected type".to_string());
    }
    if message.contains("Cannot access protected property") {
        return Some("read it through a public accessor or from the declaring class".to_string());
    }
    if message.contains("Type error: cannot reassign") {
        return Some("use a new variable, or keep the original declared type".to_string());
    }
    None
}

/// Prints the source line and caret for a diagnostic when the file is readable.
fn print_source_snippet(
    file: &Option<String>,
    span: crate::span::Span,
    role: crate::terminal_style::Role,
) {
    let Some(path) = file else {
        return;
    };
    let Ok(source) = std::fs::read_to_string(path) else {
        return;
    };
    if let Some(snippet) = format_source_snippet(&source, span, role) {
        eprint!("{snippet}");
    }
}

/// Builds the gutter, context lines, and caret for one diagnostic span.
///
/// Line text keeps its columns stable by expanding tabs to four spaces. A line wider than
/// [`SNIPPET_WIDTH`] is clipped around the caret so a minified or generated file cannot put
/// the error off-screen.
fn format_source_snippet(
    source: &str,
    span: crate::span::Span,
    role: crate::terminal_style::Role,
) -> Option<String> {
    const SNIPPET_WIDTH: usize = 100;
    const TAB_WIDTH: usize = 4;
    use crate::terminal_style::{self, Role};

    if span.line == 0 {
        return None;
    }
    let lines: Vec<&str> = source.lines().collect();
    let line_index = usize::try_from(span.line).ok()?.checked_sub(1)?;
    if line_index >= lines.len() {
        return None;
    }
    let first = line_index.saturating_sub(1);
    let last = (line_index + 1).min(lines.len().saturating_sub(1));
    let number_width = (last + 1).to_string().len();
    let caret_width = span
        .end_column()
        .saturating_sub(span.col)
        .max(1) as usize;
    let gutter_char = if terminal_style::is_ascii() { "|" } else { "\u{2502}" };
    let ellipsis = if terminal_style::is_ascii() { "..." } else { "\u{2026}" };

    let mut snippet = String::new();
    let blank_gutter = format!("{} {}", " ".repeat(number_width), gutter_char);
    snippet.push_str(&terminal_style::paint_err(Role::Muted, &blank_gutter));
    snippet.push('\n');
    for index in first..=last {
        let expanded = expand_tabs(lines[index], TAB_WIDTH);
        let caret_column = expanded_column(lines[index], span.col as usize, TAB_WIDTH);
        let (display, caret_start) =
            clip_line(&expanded, caret_column + 1, SNIPPET_WIDTH, ellipsis);
        let gutter = format!("{:>number_width$} {} ", index + 1, gutter_char);
        snippet.push_str(&terminal_style::paint_err(Role::Muted, &gutter));
        snippet.push_str(&display);
        snippet.push('\n');
        if index == line_index {
            let marker_gutter = format!("{} {} ", " ".repeat(number_width), gutter_char);
            snippet.push_str(&terminal_style::paint_err(Role::Muted, &marker_gutter));
            snippet.push_str(&" ".repeat(caret_start));
            snippet.push_str(&terminal_style::paint_err(
                role,
                &"^".repeat(caret_width.min(SNIPPET_WIDTH.saturating_sub(caret_start)).max(1)),
            ));
            snippet.push('\n');
        }
    }
    snippet.push_str(&terminal_style::paint_err(Role::Muted, &blank_gutter));
    snippet.push('\n');
    Some(snippet)
}

/// Returns the zero-based display column of a one-based source column after tab expansion.
fn expanded_column(line: &str, column: usize, tab_width: usize) -> usize {
    line.chars()
        .take(column.saturating_sub(1))
        .map(|ch| if ch == '\t' { tab_width } else { 1 })
        .sum()
}

/// Expands tabs to a fixed number of spaces while preserving every other character.
fn expand_tabs(line: &str, width: usize) -> String {
    let mut expanded = String::with_capacity(line.len());
    for ch in line.chars() {
        if ch == '\t' {
            expanded.push_str(&" ".repeat(width));
        } else {
            expanded.push(ch);
        }
    }
    expanded
}

/// Clips one line around the caret column and returns the visible text and caret offset.
fn clip_line(line: &str, column: usize, width: usize, ellipsis: &str) -> (String, usize) {
    let chars: Vec<char> = line.chars().collect();
    let caret = column.saturating_sub(1).min(chars.len());
    if chars.len() <= width {
        return (line.to_string(), caret);
    }
    let ellipsis_width = ellipsis.chars().count();
    let content_width = width.saturating_sub(ellipsis_width * 2);
    let mut start = caret.saturating_sub(content_width / 2);
    if start + content_width > chars.len() {
        start = chars.len().saturating_sub(content_width);
    }
    let end = (start + content_width).min(chars.len());
    let mut display: String = chars[start..end].iter().collect();
    let mut adjusted = caret.saturating_sub(start);
    if start > 0 {
        display.insert_str(0, ellipsis);
        adjusted += ellipsis_width;
    }
    if end < chars.len() {
        display.push_str(ellipsis);
    }
    (display, adjusted)
}

/// Returns the file a diagnostic names: the included or autoloaded file its span was lexed
/// from, else the file it was tagged with.
///
/// Checker diagnostics carry only a span, so this is what puts `file:line:col` on an error
/// inside an included or autoloaded file. The span wins over the tag because the pipeline tags
/// every lowering, export and `--emit-ir` refusal with the ENTRY filename: preferring that tag
/// printed an included file's line and column under the entry file's name. A tag still names
/// the file when the span has no position or no registered source, which covers every
/// standalone span outside the pipeline. The pipeline registers the entry as identity 0.
fn diagnostic_file(file: &Option<String>, span: crate::span::Span) -> Option<String> {
    if span.line != 0 {
        if let Some(path) = span.source_path() {
            return Some(path);
        }
    }
    file.clone()
}

/// Builds the plain `kind[location]: message` diagnostic text shared by both
/// `print_error` and `print_warning`, independent of decoration.
fn format_diagnostic(
    kind: &str,
    file: &Option<String>,
    span: crate::span::Span,
    message: &str,
) -> String {
    match (file, span.line > 0) {
        (Some(file), true) => format!("{}[{}:{}:{}]: {}", kind, file, span.line, span.col, message),
        (Some(file), false) => format!("{}[{}]: {}", kind, file, message),
        (None, true) => format!("{}[{}:{}]: {}", kind, span.line, span.col, message),
        (None, false) => format!("{}: {}", kind, message),
    }
}

/// A diagnostic reduced to its location and the one-line text that plain output prints.
pub(crate) struct PlainDiagnostic {
    /// The file the diagnostic points at, when known.
    pub(crate) file: Option<String>,
    /// The 1-based line, when the diagnostic has a position.
    pub(crate) line: Option<u32>,
    /// The 1-based column, when the diagnostic has a position.
    pub(crate) column: Option<u32>,
    /// The `kind[location]: message` text, without color or snippet.
    pub(crate) text: String,
}

/// Builds the location and plain text of one diagnostic, as `print_error` and `print_warning`
/// would print them on a non-interactive stderr.
fn plain(kind: &str, file: &Option<String>, span: crate::span::Span, message: &str) -> PlainDiagnostic {
    let file = diagnostic_file(file, span);
    let text = format_diagnostic(kind, &file, span, message);
    let positioned = span.line > 0;
    PlainDiagnostic {
        file,
        line: positioned.then_some(span.line),
        column: positioned.then_some(span.col),
        text,
    }
}

/// Reduces a compiler error (without its related errors) to its plain form.
pub(crate) fn plain_error(error: &CompileError) -> PlainDiagnostic {
    plain("error", &error.file, error.span, &error.message)
}

/// Reduces a compiler warning or deprecation to its plain form.
pub(crate) fn plain_warning(warning: &CompileWarning) -> PlainDiagnostic {
    let kind = match warning.kind {
        crate::errors::WarningKind::Warning => "warning",
        crate::errors::WarningKind::Deprecation => "deprecated",
    };
    plain(kind, &None, warning.span, &warning.message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;

    /// Strips ANSI escapes so snippet assertions compare visible characters.
    fn plain(text: &str) -> String {
        let mut output = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\u{1b}' {
                if chars.peek() == Some(&'[') {
                    chars.next();
                }
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                output.push(ch);
            }
        }
        output
    }

    /// Builds a span with an explicit end for snippet tests.
    fn span(line: u32, col: u32, end_line: u32, end_col: u32) -> Span {
        let mut span = Span::new(line, col);
        span.end_line = end_line;
        span.end_col = end_col;
        span
    }

    /// Sources show one line of context on each side plus a caret under the span.
    #[test]
    fn source_snippet_points_at_the_span() {
        let source = "<?php\n\n$name = \"world\";\necho $foo;\n";
        let snippet = format_source_snippet(source, span(4, 6, 4, 10), crate::terminal_style::Role::Error)
            .expect("snippet");
        let snippet = plain(&snippet);
        assert!(snippet.contains("3 \u{2502} $name = \"world\";"), "{snippet:?}");
        assert!(snippet.contains("4 \u{2502} echo $foo;"), "{snippet:?}");
        assert!(snippet.contains("  \u{2502}      ^^^^"), "{snippet:?}");
    }

    /// Tabs expand before the caret is placed so the marker aligns with the source.
    #[test]
    fn source_snippet_expands_tabs() {
        let source = "\techo $x;\n";
        let snippet = format_source_snippet(source, span(1, 2, 1, 5), crate::terminal_style::Role::Error)
            .expect("snippet");
        let snippet = plain(&snippet);
        assert!(snippet.contains("1 \u{2502}     echo $x;"), "{snippet:?}");
        assert!(snippet.contains("  \u{2502}     ^^^"), "{snippet:?}");
    }

    /// Undefined-variable suggestions name the variable from the diagnostic.
    #[test]
    fn help_names_the_undefined_variable() {
        let help = diagnostic_help(
            crate::errors::CompileErrorKind::General,
            "Undefined variable: $foo (treated as null)",
        )
        .expect("help");
        assert!(help.contains("$foo"), "{help}");
    }

    /// Array-union diagnostics point at the operand types.
    #[test]
    fn help_explains_the_array_union_requirement() {
        let help = diagnostic_help(
            crate::errors::CompileErrorKind::General,
            "Array union requires both operands to be arrays",
        )
        .expect("help");
        assert!(help.contains("both operands are arrays"), "{help}");
    }

    /// Classified parser errors get their own next action.
    #[test]
    fn help_covers_classified_parser_errors() {
        let help = diagnostic_help(
            crate::errors::CompileErrorKind::ExpectedSemicolon,
            "missing semicolon",
        )
        .expect("help");
        assert!(help.contains("semicolon"), "{help}");
        assert!(diagnostic_help(
            crate::errors::CompileErrorKind::General,
            "no actionable suggestion"
        )
        .is_none());
        assert!(diagnostic_help(
            crate::errors::CompileErrorKind::General,
            "foo() expects at least 2 arguments, got 1"
        )
        .is_none());
    }

    /// Long-line clipping keeps the visible excerpt within its width budget.
    #[test]
    fn snippet_clipping_reserves_its_ellipses() {
        let line = "x".repeat(200);
        let (display, caret) = clip_line(&line, 150, 100, "...");
        assert!(display.chars().count() <= 100, "{}", display.chars().count());
        assert!(display.starts_with("...") && display.ends_with("..."));
        assert!(caret <= display.chars().count());
        assert!(display.chars().filter(|ch| *ch == 'x').count() <= 94);
    }

    /// A span outside the source has no snippet instead of panicking.
    #[test]
    fn source_snippet_rejects_out_of_range_lines() {
        assert!(format_source_snippet("<?php\n", Span::new(9, 1), crate::terminal_style::Role::Error)
            .is_none());
    }

    /// Verifies diagnostics include both a filename and a concrete source position.
    #[test]
    fn format_diagnostic_file_line_col() {
        let msg = format_diagnostic("error", &Some("a.php".to_string()), Span::new(3, 5), "bad");
        assert_eq!(msg, "error[a.php:3:5]: bad");
    }

    /// Verifies diagnostics retain a filename when no line or column is available.
    #[test]
    fn format_diagnostic_file_only() {
        let msg = format_diagnostic("error", &Some("a.php".to_string()), Span::new(0, 0), "bad");
        assert_eq!(msg, "error[a.php]: bad");
    }

    /// Verifies diagnostics retain a source position when no filename is available.
    #[test]
    fn format_diagnostic_line_col_only() {
        let msg = format_diagnostic("warning", &None, Span::new(3, 5), "bad");
        assert_eq!(msg, "warning[3:5]: bad");
    }

    /// A diagnostic names the registered file its span was lexed from, even when it was tagged
    /// with the entry filename; an unregistered or entry-file span keeps its tag, or names none.
    #[test]
    fn diagnostic_file_falls_back_to_the_span_source() {
        let span = Span::new_in_source(4, 2, 9_201);
        Span::register_source_path(9_201, "vendor/a/B.php");
        assert_eq!(diagnostic_file(&None, span).as_deref(), Some("vendor/a/B.php"));
        assert_eq!(
            diagnostic_file(&Some("main.php".to_string()), span).as_deref(),
            Some("vendor/a/B.php"),
            "an entry-file tag must not rename an included file's position"
        );
        let entry = Span::new(4, 2);
        assert_eq!(
            diagnostic_file(&Some("main.php".to_string()), entry).as_deref(),
            Some("main.php")
        );
        assert_eq!(
            diagnostic_file(&Some("main.php".to_string()), Span::dummy()).as_deref(),
            Some("main.php")
        );
        assert_eq!(diagnostic_file(&None, Span::new_in_source(4, 2, 9_202)), None);
        assert_eq!(diagnostic_file(&None, entry), None);
        assert_eq!(
            format_diagnostic("warning", &diagnostic_file(&None, span), span, "bad"),
            "warning[vendor/a/B.php:4:2]: bad"
        );
    }

    /// Verifies prelude and compiler-generated warning spans stay silent while user spans print.
    #[test]
    fn warning_suppression_hides_preludes_and_generated_spans() {
        assert!(!warning_span_is_internal(Span::new(2, 3)));
        assert!(warning_span_is_internal(Span::dummy()));
        assert!(warning_span_is_internal(Span::synthetic()));
        let prelude = Span::fresh_source_id();
        Span::register_source_path(prelude, "<elephc-prelude:tokenizer>");
        assert!(warning_span_is_internal(Span::new_in_source(3, 1, prelude)));
        let user = Span::fresh_source_id();
        Span::register_source_path(user, "vendor/a/B.php");
        assert!(!warning_span_is_internal(Span::new_in_source(3, 1, user)));
    }

    /// Verifies diagnostics omit the location brackets when no location is available.
    #[test]
    fn format_diagnostic_no_location() {
        let msg = format_diagnostic("warning", &None, Span::new(0, 0), "bad");
        assert_eq!(msg, "warning: bad");
    }
}
