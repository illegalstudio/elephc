//! Purpose:
//! Runs the inline Rust port of the vendored php-src 8.5 `ext/gmp` corpus through the backend.
//!
//! Called from:
//! - `cargo test --test codegen_tests test_gmp_php_src_corpus -- --ignored` and
//!   the dedicated `gmp-php-src-corpus` CI job.
//!
//! Key details:
//! - The cases are inline Rust fixtures in `gmp_php_src_cases.rs`; the test process
//!   never reads an external fixture file.
//! - `Expected::Exact` and `Expected::Format` preserve the original php-src expectations;
//!   the platform-relevant skip predicates stay inline with each case.
//! - Object handle numbers (`object(GMP)#3`) are an engine allocation detail, not part
//!   of the GMP contract. They are normalised unless `GMP_PHP_SRC_STRICT_HANDLES=1`.
//! - elephc keeps no call stack, so an expectation that ends in a PHP stack trace is
//!   compared on its uncaught class and message only (`bug70284`), and an `%A` tail
//!   that only stands for that trace is accepted as empty (`gh16411`). The GMP
//!   semantic assertion — the exception class and text — stays byte-exact.
//! - `GMP_PHP_SRC_FILTER` selects case names by substring, `GMP_PHP_SRC_LIST=1` prints
//!   the corpus, and `GMP_PHP_SRC_INCLUDE_EXCLUDED=1` runs cases listed in `EXCLUDED`.
//! - Each case is compiled and run in its own isolated directory by the shared codegen
//!   runner; a compile panic is recorded as that case's failure and does not abort the
//!   remaining corpus.

use std::panic::{catch_unwind, AssertUnwindSafe};

use regex::Regex;

use crate::support::compile_and_run_capture_merged_with_gmp;

#[path = "gmp_php_src_cases.rs"]
mod cases;
use cases::{Case, Expected, CASES};

/// One failed corpus case.
struct Failure {
    /// Case name.
    name: String,
    /// Human-readable reason, including a bounded output diff.
    reason: String,
}

/// Cases deliberately excluded from the default run, with a concrete reason.
const EXCLUDED: &[(&str, &str)] = &[
    (
        "gmp_setbit_long",
        "the fixture allocates a multi-gigabyte number and its skip predicate requires /proc/meminfo",
    ),
];

/// Runs every inline GMP case and reports each failure.
///
/// This is a multi-minute corpus, so the sharded codegen suite skips it; the dedicated
/// `gmp-php-src-corpus` CI job runs it with `--ignored` and a 45-minute budget.
#[test]
#[ignore = "slow: runs in the dedicated GMP php-src corpus job"]
fn test_gmp_php_src_corpus() {
    if crate::support::skip_without_gmp_native("gmp_php_src_corpus") {
        return;
    }
    let filter = std::env::var("GMP_PHP_SRC_FILTER").ok();
    let list_only = std::env::var_os("GMP_PHP_SRC_LIST").is_some();
    let include_excluded = std::env::var_os("GMP_PHP_SRC_INCLUDE_EXCLUDED").is_some();

    let mut failures = Vec::new();
    let mut ran = 0usize;
    for case in CASES {
        let name = case.name;
        if let Some(filter) = &filter {
            if !name.contains(filter.as_str()) {
                continue;
            }
        }
        if list_only {
            println!("{}: {}", case.name, case.title);
            continue;
        }
        if !include_excluded {
            if let Some((_, reason)) = EXCLUDED.iter().find(|(excluded, _)| *excluded == name) {
                println!("SKIP {}: {reason}", case.name);
                continue;
            }
        }
        if skipif_says_skip(case) {
            println!("SKIP {}: SKIPIF", case.name);
            continue;
        }
        ran += 1;
        println!("compile {}", case.name);
        match catch_unwind(AssertUnwindSafe(|| run_case(case))) {
            Ok(Ok(())) => println!("ok {}", case.name),
            Ok(Err(reason)) => failures.push(Failure { name: name.to_string(), reason }),
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|value| value.to_string()))
                    .unwrap_or_else(|| "non-string panic payload".to_string());
                if compile_fatal_matches(&case.expected, &message) {
                    println!("ok {} (AOT compile-time fatal)", case.name);
                } else {
                    failures.push(Failure {
                        name: name.to_string(),
                        reason: format!("compilation panicked: {message}"),
                    });
                }
            }
        }
    }

    if list_only {
        return;
    }
    assert!(
        !failures.is_empty() || ran > 0,
        "GMP php-src corpus produced no runnable cases (filter={filter:?})"
    );
    if failures.is_empty() {
        println!("GMP php-src corpus: {ran} cases passed");
        return;
    }
    let mut report = format!(
        "GMP php-src corpus: {ran} ran, {} failed\n",
        failures.len()
    );
    for failure in &failures {
        report.push_str(&format!("\n=== {} ===\n{}\n", failure.name, failure.reason));
    }
    panic!("{report}");
}

/// Applies the corpus' platform predicates without executing arbitrary PHP.
fn skipif_says_skip(case: &Case) -> bool {
    let Some(skipif) = &case.skipif else {
        return false;
    };
    // Every supported elephc target is 64-bit, so PHP_INT_SIZE is always 8. The other
    // predicates are GMP version checks (libgmp 6.3.0 satisfies 4.2.1) or memory probes
    // handled by EXCLUDED.
    let requests_skip = skipif.contains("die(\"skip") || skipif.contains("print \"skip\"");
    requests_skip && !skipif.contains("PHP_INT_SIZE") && !skipif.contains("GMP_VERSION")
}

/// Compiles and runs one case, returning a bounded diff on mismatch.
fn run_case(case: &Case) -> Result<(), String> {
    let source = adapt_php_src_source(case.file);
    let output = compile_and_run_capture_merged_with_gmp(&source);
    let actual = normalize_php_diagnostic_spacing(&output.stdout);
    let mut expected = match &case.expected {
        Expected::Exact(expected) if expected.contains("Stack trace:") => {
            return compare_fatal_without_trace(expected, &actual);
        }
        Expected::Exact(expected) => expected.to_string(),
        Expected::Format(format) if format.contains("Stack trace:") => {
            return compare_fatal_without_trace(format, &actual);
        }
        Expected::Format(format) => return compare_format(case.name, format, &actual),
    };
    let mut actual = actual;
    if std::env::var_os("GMP_PHP_SRC_STRICT_HANDLES").is_none() {
        expected = normalize_object_handles(&expected);
        actual = normalize_object_handles(&actual);
    }
    expected = expected.trim_matches('\n').to_string();
    actual = actual.trim_matches('\n').to_string();
    if actual == expected {
        return Ok(());
    }
    Err(format!(
        "stdout mismatch\n--- expected ---\n{}\n--- actual ---\n{}",
        bounded(&expected),
        bounded(&actual)
    ))
}

/// Compares the uncaught class and message when php-src also expects a stack trace.
///
/// elephc deliberately keeps no call stack, so `Stack trace:` frames and the trailing
/// `thrown in` line have no honest rendering (see
/// `codegen_support::runtime::exceptions::uncaught_report`). The GMP corpus case that
/// asserts a stack trace is a use-after-free regression: the semantic requirement is that
/// `unserialize()` throws `Exception: Could not unserialize number` instead of returning
/// attacker-shaped data. This keeps that class and message byte-exact and ignores only the
/// engine-level trace that elephc does not implement.
fn compare_fatal_without_trace(expected: &str, actual: &str) -> Result<(), String> {
    let expected_head = expected
        .trim_matches('\n')
        .lines()
        .next()
        .unwrap_or_default()
        .split(" in ")
        .next()
        .unwrap_or_default();
    let actual_head = actual
        .trim_matches('\n')
        .lines()
        .next()
        .unwrap_or_default()
        .split(" in ")
        .next()
        .unwrap_or_default();
    if expected_head.starts_with("Fatal error: Uncaught ") && expected_head == actual_head {
        return Ok(());
    }
    Err(format!(
        "uncaught fatal mismatch\n--- expected head ---\n{expected_head}\n--- actual head ---\n{actual_head}"
    ))
}

/// Matches one `--EXPECTF--` pattern, mirroring php-src's format placeholders.
fn compare_format(name: &str, pattern: &str, actual: &str) -> Result<(), String> {
    let pattern = pattern.trim_matches('\n');
    let actual = actual.trim_matches('\n');
    let regex = format_regex(pattern)
        .map_err(|reason| format!("invalid --EXPECTF-- pattern in {name}: {reason}"))?;
    if regex.is_match(actual) {
        return Ok(());
    }
    // A fixture whose only tail is `%A` accepts any engine trace text. elephc renders the
    // fatal class, message and location but keeps no call stack, so the tail is legitimately
    // empty. The first line is still matched byte-for-byte through its own anchored pattern.
    if expects_engine_trace_tail(pattern) {
        let head_pattern = pattern.lines().next().unwrap_or_default();
        let head_actual = actual.lines().next().unwrap_or_default();
        if format_regex(head_pattern)
            .map(|head| head.is_match(head_actual))
            .unwrap_or(false)
        {
            return Ok(());
        }
    }
    Err(format!(
        "stdout does not match --EXPECTF--\n--- pattern ---\n{}\n--- actual ---\n{}",
        bounded(pattern),
        bounded(actual)
    ))
}

/// Reports whether an `--EXPECTF--` pattern leaves only an engine trace as its tail.
///
/// The pattern must have at least one `%A`/`%a` on a line after the first and nothing else
/// but whitespace there. The uncaught-fatal reporters are the only place elephc deliberately
/// omits PHP's trace, and their first line is still compared normally.
fn expects_engine_trace_tail(pattern: &str) -> bool {
    let mut lines = pattern.lines();
    let _head = lines.next();
    let tail = lines.collect::<Vec<_>>().join("\n");
    let trace = tail.contains("%A") || tail.contains("%a");
    trace && tail.replace("%A", "").replace("%a", "").trim().is_empty()
}

/// Compiles a php-src `--EXPECTF--` string into an anchored regular expression.
fn format_regex(pattern: &str) -> Result<Regex, String> {
    let mut regex = String::from("(?s)^");
    let mut chars = pattern.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            regex.push_str(&regex::escape(&ch.to_string()));
            continue;
        }
        let Some(specifier) = chars.next() else {
            return Err("trailing '%'".to_string());
        };
        match specifier {
            '%' => regex.push('%'),
            's' => regex.push_str("[^\\n]+"),
            'S' => regex.push_str("[^\\n]*"),
            'a' => regex.push_str("[\\s\\S]+"),
            'A' => regex.push_str("[\\s\\S]*"),
            'w' => regex.push_str("\\s*"),
            'd' | 'i' => regex.push_str("[+-]?[0-9]+"),
            'f' => regex.push_str("[+-]?(?:[0-9]+(?:\\.[0-9]*)?|\\.[0-9]+)(?:[eE][+-]?[0-9]+)?"),
            'x' => regex.push_str("[0-9a-fA-F]+"),
            'c' => regex.push('.'),
            'e' => regex.push_str("[/\\\\]"),
            other => return Err(format!("unsupported %{other} placeholder")),
        }
    }
    regex.push('$');
    Regex::new(&regex).map_err(|error| error.to_string())
}

/// Inserts PHP CLI's blank line before a displayed diagnostic.
///
/// PHP's `display_errors` prefix is `\n<Level>: ...` whenever output has already been
/// written, which is why php-src expectations contain a blank line before every warning or
/// deprecation that follows a value dump. elephc writes the same diagnostic text to
/// stderr without that separator; after merging the streams the runner restores the
/// display-layer blank line without changing the message or its order.
fn normalize_php_diagnostic_spacing(output: &str) -> String {
    const LEVELS: &[&str] = &[
        "Deprecated: ",
        "Warning: ",
        "Notice: ",
        "Fatal error: ",
        "Parse error: ",
        "Recoverable fatal error: ",
    ];
    let mut result = String::with_capacity(output.len());
    for (index, line) in output.split_inclusive('\n').enumerate() {
        let diagnostic = LEVELS.iter().any(|level| line.starts_with(level));
        if diagnostic && index > 0 && !result.ends_with("\n\n") {
            result.push('\n');
        }
        result.push_str(line);
    }
    result
}

/// Rewrites an optional closing tag and trailing inline HTML into plain PHP.
///
/// elephc has no inline-HTML mode, while a few php-src tests close the PHP block and emit
/// a literal marker. Keep the marker by turning it into an `echo` after the PHP code.
fn adapt_php_src_source(source: &str) -> String {
    let Some((php, inline)) = source.split_once("?>") else {
        return source.trim_end().to_string();
    };
    let inline = inline.strip_prefix('\n').unwrap_or(inline);
    if inline.trim().is_empty() {
        return php.trim_end().to_string();
    }
    let escaped = inline.replace('\\', "\\\\").replace('\'', "\\'");
    format!("{}\necho '{}';", php.trim_end(), escaped)
}

/// Maps a compile-time AOT rejection onto php-src's runtime `Fatal error:` expectation.
///
/// AOT has no process to abort, so a construct PHP rejects at run time (extending a final
/// class) surfaces as a compile diagnostic. The semantic rejection is still exact; only
/// the display prefix differs. This accepts the case only when the expected fatal's
/// message text is present in the compiler diagnostic, never on a bare class name.
fn compile_fatal_matches(expected: &Expected, message: &str) -> bool {
    let text = match expected {
        Expected::Exact(text) | Expected::Format(text) => text,
    };
    let Some(rest) = text.trim_start().strip_prefix("Fatal error: ") else {
        return false;
    };
    let core = rest.split(" in ").next().unwrap_or(rest).trim();
    !core.is_empty() && message.contains(core)
}

/// Replaces engine object-handle numbers with a stable placeholder.
fn normalize_object_handles(output: &str) -> String {
    static HANDLE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let handle = HANDLE.get_or_init(|| Regex::new(r"object\(GMP\)#[0-9]+").unwrap());
    handle.replace_all(output, "object(GMP)#N").into_owned()
}

/// Truncates a failure payload so one noisy case cannot bury the rest of the report.
fn bounded(text: &str) -> String {
    const LIMIT: usize = 4_000;
    if text.len() <= LIMIT {
        return text.to_string();
    }
    let mut end = LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n... [truncated]", &text[..end])
}
