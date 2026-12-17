//! Purpose:
//! Runs php-src's `parse_ini_file()` / `parse_ini_string()` phpt cases against compiled code and
//! against the `eval()` interpreter.
//!
//! Called from:
//! - `cargo test` through the codegen integration harness.
//!
//! Key details:
//! - The cases live in the generated sibling module `parse_ini_php_src_cases.rs`
//!   (`pad/ini-phpt.sh` regenerates it from php-src 8.5.10); this module holds the runner.
//! - Every case runs twice: as a compiled program, and with its body inside `eval()`.
//! - An `EXPECTF` section becomes an anchored regular expression. A diagnostic that names the
//!   phpt's own script (`%sNAME.php`) names `test.php`, or the eval wrapper, here, so that
//!   spelling is relaxed to `%s`.

use crate::support::*;
use regex::RegexBuilder;

#[path = "parse_ini_php_src_cases.rs"]
mod cases;

/// What a case's output must equal.
pub enum Expect {
    /// A php-src `--EXPECT--` section.
    Exact(&'static str),
    /// A php-src `--EXPECTF--` section.
    Format(&'static str),
}

/// Converts a php-src `EXPECTF` section into an anchored regular expression.
fn expectf_to_regex(wanted: &str, name: &str) -> String {
    let wanted = wanted
        .replace("\r\n", "\n")
        .replace(&format!("%s{name}.php"), "%s")
        .replace(&format!("%s{name}.inc"), "%s");
    let mut regex = regex::escape(&wanted);
    for (token, replacement) in [
        ("%e", "/".to_string()),
        ("%s", r"[^\r\n]+".to_string()),
        ("%S", r"[^\r\n]*".to_string()),
        ("%a", r".+?".to_string()),
        ("%A", r".*?".to_string()),
        ("%w", r"\s*".to_string()),
        ("%i", r"[+-]?\d+".to_string()),
        ("%d", r"\d+".to_string()),
        ("%x", r"[0-9a-fA-F]+".to_string()),
        ("%f", r"[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[Ee][+-]?\d+)?".to_string()),
        ("%c", ".".to_string()),
    ] {
        regex = regex.replace(&regex::escape(token), &replacement);
    }
    regex
}

/// Asserts that `out` satisfies `expected`, naming the variant that failed.
fn check(variant: &str, name: &str, out: &str, expected: &Expect) {
    let out = out.replace("\r\n", "\n");
    let out = out.trim();
    match expected {
        Expect::Exact(wanted) => {
            assert_eq!(out, wanted.trim(), "{variant} run of {name}");
        }
        Expect::Format(wanted) => {
            let pattern = format!("^{}$", expectf_to_regex(wanted.trim(), name));
            let matcher = RegexBuilder::new(&pattern)
                .dot_matches_new_line(true)
                .build()
                .expect("expectf pattern");
            assert!(
                matcher.is_match(out),
                "{variant} run of {name} did not match\n--- expected ---\n{}\n--- got ---\n{out}",
                wanted.trim()
            );
        }
    }
}

/// Puts `setup` on the opening PHP line, so later line numbers are unchanged.
fn with_setup(source: &str, setup: &str) -> String {
    source.replacen("<?php", &format!("<?php {setup}"), 1)
}

/// Compiles and runs one case, then runs its body again inside `eval()`.
pub fn run_case(name: &str, source: &str, expected: Expect, setup: &str) {
    let compiled = with_setup(source, setup);
    check("compiled", name, &compile_and_run_capture_php_stdout(&compiled).stdout, &expected);

    let body = with_setup(source, setup);
    // inside eval() the magic constant names the eval'd code, not the script file
    let body = body.replacen("<?php", "", 1).replace("__FILE__", "$GLOBALS['ini_phpt_file']");
    let wrapped = format!("<?php\n$ini_phpt_file = __FILE__;\neval(<<<'__INI_PHPT__'\n{body}\n__INI_PHPT__\n);\n");
    check("eval", name, &compile_and_run_capture_php_stdout(&wrapped).stdout, &expected);
}
