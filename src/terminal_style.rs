//! Purpose:
//! Owns semantic terminal styling for the CLI: the Ember palette, color capability
//! detection, help rendering, and the Unicode/ASCII glyph set used by progress and
//! diagnostics.
//!
//! Called from:
//! - `crate::entry::run()` before command dispatch.
//! - `crate::cli` help print sites, `crate::progress`, `crate::timings`, and
//!   `crate::errors::report`.
//!
//! Key details:
//! - Call sites name a semantic role, never a terminal color.
//! - The 16-color roles adapt to the user's terminal theme; 256-color accents are
//!   used only when the terminal advertises them.
//! - `NO_COLOR`, `--color=never`, `TERM=dumb`, and non-TTY streams disable color.
//!   `--color=always` is an explicit override. `--quiet` only suppresses progress
//!   decoration; it does not remove diagnostic color.
//! - Plain output remains byte-identical when color is disabled.

use std::sync::{Mutex, MutexGuard, OnceLock};

/// User color policy selected by `--color`.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

impl ColorChoice {
    /// Parses a `--color` value.
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "auto" => Ok(Self::Auto),
            "always" => Ok(Self::Always),
            "never" => Ok(Self::Never),
            other => Err(format!(
                "invalid --color '{other}' (expected auto|always|never)"
            )),
        }
    }
}

/// Semantic styling role.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum Role {
    Brand,
    Link,
    Success,
    Warning,
    Error,
    Muted,
    Heading,
}

/// A CLI glyph with an ASCII fallback.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum Glyph {
    Check,
    Cross,
    Warning,
    Bullet,
}

/// Process-wide style state.
#[derive(Copy, Clone, Debug)]
struct State {
    choice: ColorChoice,
    ascii: bool,
    stdout_enabled: bool,
    stderr_enabled: bool,
    colors_256: bool,
    stderr_is_term: bool,
}

impl Default for State {
    /// Starts with every capability off until `configure()` inspects the streams.
    fn default() -> Self {
        Self {
            choice: ColorChoice::Auto,
            ascii: false,
            stdout_enabled: false,
            stderr_enabled: false,
            colors_256: false,
            stderr_is_term: false,
        }
    }
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

/// Returns the process-wide style state, recovering a poisoned lock.
fn state() -> MutexGuard<'static, State> {
    STATE
        .get_or_init(|| Mutex::new(State::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Initializes the global style policy before command dispatch.
pub(crate) fn init(choice: ColorChoice, ascii: bool) {
    let mut state = state();
    state.choice = choice;
    state.ascii = ascii;
}

/// Recomputes color support for the current streams and environment.
pub(crate) fn configure() {
    let stdout_tty = console::Term::stdout().is_term();
    let stderr_tty = console::Term::stderr().is_term();
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
    let forced = std::env::var("CLICOLOR_FORCE")
        .is_ok_and(|value| !value.is_empty() && value != "0");
    let dumb = std::env::var("TERM").is_ok_and(|value| value == "dumb");
    let colors_256 = std::env::var("COLORTERM")
        .is_ok_and(|value| value == "truecolor" || value == "24bit")
        || std::env::var("TERM").is_ok_and(|value| value.contains("256color"));

    let mut state = state();
    let explicit = state.choice;
    let auto = |is_tty: bool| (is_tty || forced) && !no_color && !dumb;
    state.stdout_enabled = match explicit {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => auto(stdout_tty),
    };
    state.stderr_enabled = match explicit {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => auto(stderr_tty),
    };
    state.colors_256 = colors_256;
    state.stderr_is_term = stderr_tty;
    console::set_colors_enabled(state.stdout_enabled);
    console::set_colors_enabled_stderr(state.stderr_enabled);
}

/// Returns whether the argument before `index` consumes the following value.
///
/// A presentation token can legally be another option's value (for example a
/// `--filter --color` pattern); in that position it must not be consumed as a
/// global flag. Keep this list in sync with every parser that accepts a split
/// value: `parse_compile_args`, `test_command`, `monitor`, `native` and `extension`.
pub(crate) fn previous_flag_takes_value(args: &[String], index: usize) -> bool {
    if index == 0 {
        return false;
    }
    matches!(
        args[index - 1].as_str(),
        "--filter"
            | "--junit"
            | "--timeout"
            | "--define"
            | "-D"
            | "--ini"
            | "--with"
            | "--apm-collector"
            | "--apm-transaction"
            | "--heap-size"
            | "--target"
            | "--php-version"
            | "--emit"
            | "--output"
            | "-o"
            | "--link"
            | "-l"
            | "--link-path"
            | "-L"
            | "--framework"
            | "--export-constant"
            | "--web-isolation"
            | "--web-lifecycle"
            | "--null-repr"
            | "--regalloc"
            | "--ir-opt"
            | "--out"
            | "--pprof"
            | "--dot"
            | "--html"
            | "--json"
            | "--fail-on"
            | "--trace"
            | "--serve"
            | "--key"
            | "--baseline"
            | "--assert"
            | "--assert-file"
            | "--save"
            | "--attach"
            | "--duration"
            | "--stitch"
            | "--otlp"
            | "--prometheus"
            | "--store"
            | "--retention"
            | "--retention-full"
            | "--retention-minute"
            | "--resolution"
            | "--route"
            | "--capture-every"
            | "--alert"
            | "--alert-window"
            | "--alert-exec"
            | "--fail-on-regression"
            | "--listen"
            | "--manifest-path"
            | "--path"
    )
}

/// Reads `--color`/`--color=WHEN` and `--ascii` from the process arguments and
/// installs the global policy. Invalid `--color` values are ignored here; the
/// argument parser reports them with the normal usage error.
pub(crate) fn init_from_args(args: &[String]) {
    let mut choice = ColorChoice::Auto;
    let mut ascii = false;
    let mut index = 1;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--" {
            break;
        }
        if previous_flag_takes_value(args, index) {
            index += 1;
            continue;
        }
        if arg == "--ascii" {
            ascii = true;
        } else if let Some(value) = arg.strip_prefix("--color=") {
            if let Ok(parsed) = ColorChoice::parse(value) {
                choice = parsed;
            }
        } else if arg == "--color" {
            if let Some(value) = args.get(index + 1) {
                if let Ok(parsed) = ColorChoice::parse(value) {
                    choice = parsed;
                }
                index += 1;
            }
        }
        index += 1;
    }
    init(choice, ascii);
    configure();
}

/// Returns whether stdout color is enabled.
pub(crate) fn stdout_colors_enabled() -> bool {
    state().stdout_enabled
}

/// Returns whether stderr color is enabled.
pub(crate) fn stderr_colors_enabled() -> bool {
    state().stderr_enabled
}

/// Returns whether stderr is an interactive terminal.
///
/// Diagnostics use this — not color — to decide whether to add a source snippet: a
/// terminal with `NO_COLOR` keeps the snippet uncolored, while a pipe stays one line.
pub(crate) fn stderr_is_term() -> bool {
    state().stderr_is_term
}

/// Returns whether the terminal advertises a 256-color palette.
pub(crate) fn colors_256() -> bool {
    state().colors_256
}

/// Returns whether ASCII glyphs are selected.
pub(crate) fn is_ascii() -> bool {
    state().ascii
}

/// Returns the indicatif spinner style spec for the brand accent.
pub(crate) fn spinner_spec() -> &'static str {
    if state().colors_256 {
        ".208.bold"
    } else {
        ".yellow.bold"
    }
}

/// Paints `text` for stdout with the current palette.
pub(crate) fn paint(role: Role, text: &str) -> String {
    let state = state();
    paint_with(role, text, state.stdout_enabled, state.colors_256)
}

/// Paints `text` for stderr with the current palette.
pub(crate) fn paint_err(role: Role, text: &str) -> String {
    let state = state();
    paint_with(role, text, state.stderr_enabled, state.colors_256)
}

/// Returns the selected glyph, falling back to ASCII.
pub(crate) fn glyph(value: Glyph) -> &'static str {
    glyph_with(state().ascii, value)
}

/// Prints help text with the Ember palette applied to headings, commands, and flags.
pub(crate) fn print_help(text: &str) {
    let state = state();
    print!(
        "{}",
        render_help_with(text, state.stdout_enabled, state.colors_256, state.ascii)
    );
}

/// Paints one role with explicit capability, kept pure for tests.
pub(crate) fn paint_with(role: Role, text: &str, enabled: bool, colors_256: bool) -> String {
    if !enabled {
        return text.to_string();
    }
    let style = console::style(text).force_styling(true);
    let style = match role {
        Role::Brand => {
            if colors_256 {
                style.color256(208).bold()
            } else {
                style.yellow().bold()
            }
        }
        Role::Link => {
            if colors_256 {
                style.color256(75)
            } else {
                style.blue()
            }
        }
        Role::Success => style.green().bold(),
        Role::Warning => style.yellow().bold(),
        Role::Error => style.red().bold(),
        Role::Muted => {
            if colors_256 {
                style.color256(245)
            } else {
                style.bright().black()
            }
        }
        Role::Heading => style.bold(),
    };
    style.to_string()
}

/// Returns one glyph with explicit ASCII selection, kept pure for tests.
pub(crate) fn glyph_with(ascii: bool, value: Glyph) -> &'static str {
    match (ascii, value) {
        (false, Glyph::Check) => "\u{2713}",
        (false, Glyph::Cross) => "\u{2717}",
        (false, Glyph::Warning) => "\u{26a0}",
        (false, Glyph::Bullet) => "\u{2022}",
        (true, Glyph::Check) => "ok",
        (true, Glyph::Cross) => "x",
        (true, Glyph::Warning) => "!",
        (true, Glyph::Bullet) => "-",
    }
}

/// Formats one line of help output, preserving every visible character.
fn render_help_line(line: &str, enabled: bool, colors_256: bool, ascii: bool) -> String {
    if !enabled {
        return line.to_string();
    }
    let paint = |role: Role, text: &str| paint_with(role, text, enabled, colors_256);

    if line.is_empty() {
        return String::new();
    }

    // Section headings are single words: `Commands:`, `Options:`, `Linking:`, … Prose that
    // happens to end with a colon stays plain.
    if !line.starts_with(' ')
        && line
            .strip_suffix(':')
            .is_some_and(|name| !name.is_empty() && !name.contains(' '))
    {
        let marker = if ascii { ">" } else { "\u{25b8}" };
        return format!(
            "{} {}",
            paint(Role::Brand, marker),
            paint(Role::Heading, line)
        );
    }

    // First usage line: brand the command, keep the placeholders readable.
    if let Some(rest) = line.strip_prefix("Usage: ") {
        return format!("{} {}", paint(Role::Heading, "Usage:"), paint_usage(rest, colors_256));
    }
    if let Some(rest) = line.strip_prefix("       ") {
        if rest.starts_with("elephc") {
            return format!("       {}", paint_usage(rest, colors_256));
        }
    }

    // Command/flag rows use exactly two spaces of indentation; wrapped
    // description lines are indented further and stay plain.
    if let Some(rest) = line.strip_prefix("  ") {
        if !rest.starts_with(' ') && !rest.is_empty() {
            if rest.starts_with('-') {
                let (spec, tail) = split_help_columns(rest);
                return format!("  {}{}", paint(Role::Link, spec), tail);
            }
            let (token, tail) = split_first_token(rest);
            let styled = if is_command_token(token) {
                paint(Role::Link, token)
            } else {
                token.to_string()
            };
            return format!("  {}{}", styled, tail);
        }
    }

    // `Version: 1.2.3` keeps the label bold and the value muted.
    if let Some(version) = line.strip_prefix("Version: ") {
        return format!("{} {}", paint(Role::Heading, "Version:"), paint(Role::Muted, version));
    }

    // Footer hints name command invocations; color the command word.
    if line.starts_with("Run `elephc") {
        return color_command_words(line, enabled, colors_256);
    }

    line.to_string()
}

/// Renders help text with an explicit color/Unicode policy, kept pure for tests.
pub(crate) fn render_help_with(
    text: &str,
    enabled: bool,
    colors_256: bool,
    ascii: bool,
) -> String {
    if !enabled {
        return text.to_string();
    }
    let mut rendered = help_header(text, colors_256, ascii);
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            rendered.push('\n');
        }
        rendered.push_str(&render_help_line(line, enabled, colors_256, ascii));
    }
    rendered
}

/// Renders the brand title and rule that precede a colorized help reference.
fn help_header(text: &str, colors_256: bool, ascii: bool) -> String {
    let subject = help_subject(text);
    let tagline = if ascii { "PHP -> native" } else { "PHP \u{2192} native" };
    let separator = if ascii { "*" } else { "\u{00b7}" };
    let rule = if ascii { "-" } else { "\u{2501}" };
    let title = format!(
        "{} {}  {}  {}",
        paint_with(Role::Brand, &subject, true, colors_256),
        paint_with(Role::Muted, env!("CARGO_PKG_VERSION"), true, colors_256),
        paint_with(Role::Muted, separator, true, colors_256),
        paint_with(Role::Muted, tagline, true, colors_256),
    );
    format!(
        "{}\n{}\n\n",
        title,
        paint_with(Role::Brand, &rule.repeat(64), true, colors_256),
    )
}

/// Extracts the command from the first usage line, e.g. `elephc build` or `elephc`.
fn help_subject(text: &str) -> String {
    let first = text.lines().next().unwrap_or("").trim();
    let usage = first.strip_prefix("Usage: ").unwrap_or("elephc");
    let mut words = usage.split_whitespace();
    let command = words.next().unwrap_or("elephc");
    match words.next() {
        Some(next) if !next.starts_with('[') && !next.starts_with('<') => {
            format!("{command} {next}")
        }
        _ => command.to_string(),
    }
}

/// Paints the command portion of a usage line and leaves placeholders plain.
fn paint_usage(rest: &str, colors_256: bool) -> String {
    let (command, tail) = split_first_token(rest);
    format!(
        "{}{}",
        paint_with(Role::Brand, command, true, colors_256),
        tail
    )
}

/// Splits the first whitespace-delimited token from the remaining text.
fn split_first_token(text: &str) -> (&str, &str) {
    match text.find(char::is_whitespace) {
        Some(index) => (&text[..index], &text[index..]),
        None => (text, ""),
    }
}

/// Splits a flag specification from its description at the first column gap.
fn split_help_columns(text: &str) -> (&str, &str) {
    // Aligned rows use two or more spaces; a long flag can leave only one before a
    // description that still starts at the shared column.
    match text.find("  ").or_else(|| text.find(' ')) {
        Some(index) => (&text[..index], &text[index..]),
        None => (text, ""),
    }
}

/// Returns whether `token` names a top-level command in the help summary.
fn is_command_token(token: &str) -> bool {
    matches!(
        token,
        "build"
            | "run"
            | "scan"
            | "check"
            | "test"
            | "repl"
            | "monitor"
            | "apm"
            | "trace"
            | "native"
            | "extension"
            | "capabilities"
            | "doctor"
            | "init"
            | "help"
    )
}

/// Paints `elephc` command words inside a footer hint.
fn color_command_words(line: &str, enabled: bool, colors_256: bool) -> String {
    let mut output = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(index) = rest.find("elephc") {
        output.push_str(&rest[..index]);
        output.push_str(&paint_with(Role::Link, "elephc", enabled, colors_256));
        rest = &rest[index + "elephc".len()..];
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strips ANSI escape sequences so tests can compare visible text.
    fn strip_ansi(text: &str) -> String {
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

    /// `--color` accepts only the documented values.
    #[test]
    fn color_choice_parses_the_documented_values() {
        assert_eq!(ColorChoice::parse("auto"), Ok(ColorChoice::Auto));
        assert_eq!(ColorChoice::parse("always"), Ok(ColorChoice::Always));
        assert_eq!(ColorChoice::parse("never"), Ok(ColorChoice::Never));
        assert!(ColorChoice::parse("sometimes").is_err());
    }

    /// The scan's split value flags are registered so global style stripping cannot eat
    /// the token in value position.
    #[test]
    fn scan_value_flags_are_value_taking() {
        let args: Vec<String> = [
            "elephc", "scan", "--json", "out.json", "--fail-on", "stub", "--html", "page.html",
        ]
        .iter()
        .map(|arg| (*arg).to_string())
        .collect();
        assert!(super::previous_flag_takes_value(&args, 3));
        assert!(super::previous_flag_takes_value(&args, 5));
        assert!(super::previous_flag_takes_value(&args, 7));
    }

    /// Disabled color leaves text byte-identical, with no escape codes.
    #[test]
    fn disabled_color_is_plain_text() {
        assert_eq!(paint_with(Role::Error, "error", false, false), "error");
        assert_eq!(paint_with(Role::Brand, "elephc", false, true), "elephc");
        let help = "Usage: elephc build\n\nCommands:\n  build   Compile\n";
        assert_eq!(render_help_with(help, false, true, true), help);
    }

    /// Enabled color emits ANSI and keeps the text intact.
    #[test]
    fn enabled_color_emits_ansi() {
        let painted = paint_with(Role::Error, "error", true, false);
        assert!(painted.contains('\u{1b}'), "{painted:?}");
        assert!(painted.contains("error"));
    }

    /// The Ember accent is the 256-color orange used by arrows, rules, and timing bars.
    #[test]
    fn brand_accent_uses_the_ember_orange() {
        let painted = paint_with(Role::Brand, "x", true, true);
        assert!(painted.contains("38;5;208"), "{painted:?}");
    }

    /// Colorized help adds the brand header, rule, and section markers while
    /// keeping the original reference text intact.
    #[test]
    fn help_rendering_adds_the_ember_header_and_rule() {
        let help = "Usage: elephc build [OPTIONS]\n\nCommands:\n  build   Compile\n  check   Analyze\n\nOptions:\n  --color WHEN  auto, always, never\n";
        let rendered = render_help_with(help, true, false, false);
        let plain = strip_ansi(&rendered);
        assert!(rendered.contains('\u{1b}'));
        assert!(plain.starts_with(&format!("elephc build {}", env!("CARGO_PKG_VERSION"))));
        assert!(plain.contains("PHP \u{2192} native"));
        assert!(plain.contains("\u{25b8} Commands:"));
        assert!(plain.contains('\u{2501}'));
        assert!(plain.replace("\u{25b8} ", "").ends_with(help));
    }

    /// ASCII mode uses `->`, `>`, and a plain hyphen rule instead of Unicode.
    #[test]
    fn ascii_help_uses_ascii_decorations() {
        let help = "Usage: elephc build [OPTIONS]\n\nCommands:\n  build   Compile\n";
        let plain = strip_ansi(&render_help_with(help, true, false, true));
        assert!(plain.contains("PHP -> native"));
        assert!(plain.contains("> Commands:"));
        assert!(plain.contains("----"));
        assert!(!plain.contains('\u{00b7}'));
        assert!(plain.replace("> ", "").ends_with(help));
    }

    /// Both spinner specs are valid indicatif templates, including the
    /// 256-color numeric accent.
    #[test]
    fn spinner_specs_parse_in_indicatif_templates() {
        for spec in [".208.bold", ".yellow.bold"] {
            let template = format!("{{spinner:{spec}}} {{msg}}");
            assert!(
                indicatif::ProgressStyle::with_template(&template).is_ok(),
                "{template:?}"
            );
        }
    }

    /// A single-gap row still splits its flag specification from the description.
    #[test]
    fn a_long_flag_row_splits_at_one_space() {
        assert_eq!(
            split_help_columns("--with-monitoring=NAMES Alias for --instrument=NAMES"),
            ("--with-monitoring=NAMES", " Alias for --instrument=NAMES")
        );
        assert_eq!(
            split_help_columns("--color WHEN  Color output"),
            ("--color WHEN", "  Color output")
        );
    }

    /// Prose ending with a colon is not promoted to a section heading.
    #[test]
    fn prose_ending_with_a_colon_is_not_a_heading() {
        let rendered = render_help_with(
            "production host is not how you profile:\nOptions:\n  --color WHEN  x\n",
            true,
            false,
            false,
        );
        let plain = strip_ansi(&rendered);
        let prose = plain
            .lines()
            .find(|line| line.contains("production host"))
            .expect("prose line");
        assert!(!prose.starts_with('\u{25b8}'), "{prose:?}");
        let heading = plain
            .lines()
            .find(|line| line.contains("Options:"))
            .expect("heading line");
        assert!(heading.starts_with('\u{25b8}'), "{heading:?}");
    }

    /// ASCII mode selects word-shaped fallbacks for every semantic glyph.
    #[test]
    fn glyphs_have_ascii_fallbacks() {
        assert_eq!(glyph_with(false, Glyph::Check), "\u{2713}");
        assert_eq!(glyph_with(true, Glyph::Check), "ok");
        assert_eq!(glyph_with(true, Glyph::Cross), "x");
        assert_eq!(glyph_with(true, Glyph::Warning), "!");
        assert_eq!(glyph_with(true, Glyph::Bullet), "-");
    }
}
