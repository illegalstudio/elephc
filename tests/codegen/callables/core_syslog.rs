//! Purpose:
//! End-to-end tests for `openlog()`, `syslog()` and `closelog()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_syslog_`.
//!
//! Key details:
//! - The fixtures open the log with `LOG_PERROR`, so the C library copies each entry to stderr,
//!   which the tests read. glibc writes `<prefix>: <entry>`; other C libraries may decorate the
//!   line, so the tests compare the whole stderr on Linux and look for the entries elsewhere.
//! - The expectations follow PHP 8.5.13 and later: a `syslog()` after `closelog()` opens the log
//!   again as `php` without `LOG_PERROR` (php-src's GH-24308 fix), so nothing reaches stderr.
//!   PHP 8.5.10 printed those entries under the program's name; PHP 8.6 refuses a NUL byte in
//!   the prefix, which PHP 8.5 passes to the C library, which reads the prefix up to it. The
//!   other lines match `php -n` 8.5.10 and 8.6.0 on the same fixtures.

use crate::support::*;

/// Checks the captured stderr: the exact glibc lines on Linux, the entries elsewhere, and none
/// of the entries that must not reach stderr.
fn assert_logged(stderr: &str, linux: &str, entries: &[&str], absent: &[&str]) {
    if cfg!(target_os = "linux") {
        assert_eq!(stderr, linux);
    }
    for entry in entries {
        assert!(stderr.contains(entry), "missing entry {entry:?} in {stderr:?}");
    }
    for entry in absent {
        assert!(!stderr.contains(entry), "unexpected entry {entry:?} in {stderr:?}");
    }
}

/// Verifies `syslog()` writes control bytes as `\xNN` and splits entries on newlines, keeps `%`
/// literal, binds coercively, opens the log again as `php` after `closelog()`, and that
/// `openlog()` keeps an object prefix's text and reads a prefix up to its NUL byte.
#[test]
fn test_core_syslog_filters_entries_and_reopens_after_close() {
    let out = compile_and_run_capture(r##"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
class Name { public function __toString(): string { return "from object"; } }
var_dump(openlog("t", LOG_PERROR, LOG_USER));
var_dump(syslog(LOG_WARNING, "a\tb\nc\x00dé\r!%s%m\x7f"));
var_dump(syslog(LOG_ERR, ""), syslog(LOG_ERR, "x\n"));
var_dump(syslog(LOG_ERR, new Name()), syslog("3", 42), syslog(LOG_ERR, 1.5), syslog(LOG_ERR, true));
var_dump(syslog(null, null));
var_dump(openlog(new Name(), LOG_PERROR, LOG_USER), syslog(LOG_ERR, "object prefix"));
var_dump(closelog());
var_dump(syslog(LOG_ERR, "after close"));
var_dump(closelog(), closelog());
var_dump(openlog("a\0b", LOG_PERROR, LOG_USER), syslog(LOG_ERR, "nul prefix"));"##);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    let deprecations = "[8192] syslog(): Passing null to parameter #1 ($priority) of type int is deprecated\n\
                        [8192] syslog(): Passing null to parameter #2 ($message) of type string is deprecated\n";
    assert_eq!(out.stdout, format!("{}{deprecations}{}", "bool(true)\n".repeat(8), "bool(true)\n".repeat(9)));
    assert_logged(
        &out.stderr,
        "t: a\\x09b\nt: c\\x00dé\\x0d!%s%m\\x7f\nt: \nt: x\nt: \nt: from object\nt: 42\nt: 1.5\nt: 1\nt: \n\
         from object: object prefix\na: nul prefix\n",
        &["a\\x09b", "c\\x00dé\\x0d!%s%m\\x7f", "from object", "object prefix", "nul prefix"],
        &["after close"],
    );
}

/// Verifies the arguments bind left to right with PHP's `TypeError`s and deprecation, and that
/// first-class callables, `call_user_func()`, `call_user_func_array()` with named entries, a
/// spread, named arguments, a run-time name, a case-insensitive name and `eval()` reach the
/// same logger.
#[test]
fn test_core_syslog_binds_like_php_through_every_call_form() {
    let out = compile_and_run_capture(r##"<?php
function pick(mixed $v): mixed { return $v; }
foreach ([
    fn() => openlog(pick([]), 0, 0),
    fn() => openlog("p", pick("x"), 0),
    fn() => openlog("p", 0, pick(new stdClass())),
    fn() => syslog(pick("x"), "m"),
    fn() => syslog(LOG_ERR, pick([])),
    fn() => syslog(pick("x"), new stdClass()),
] as $f) {
    try { $f(); echo "ok\n"; } catch (\TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
var_dump(openlog(null, LOG_PERROR, LOG_USER));
$log = syslog(...);
var_dump($log(LOG_ERR, "first-class"));
var_dump(call_user_func('syslog', LOG_ERR, "call_user_func"));
var_dump(call_user_func_array('openlog', ['prefix' => 'named', 'flags' => LOG_PERROR, 'facility' => LOG_USER]));
var_dump(syslog(...[LOG_ERR, "spread"]), syslog(message: "named arguments", priority: LOG_ERR));
$name = pick("closelog");
var_dump($name());
$name = pick("syslog");
var_dump($name(LOG_ERR, "dynamic after close"));
var_dump(\SYSLOG(LOG_ERR, "upper case"));
eval('openlog("ev", LOG_PERROR, LOG_USER); var_dump(syslog(LOG_ERR, "from eval"), closelog());');"##);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "\
         TypeError: openlog(): Argument #1 ($prefix) must be of type string, array given\n\
         TypeError: openlog(): Argument #2 ($flags) must be of type int, string given\n\
         TypeError: openlog(): Argument #3 ($facility) must be of type int, stdClass given\n\
         TypeError: syslog(): Argument #1 ($priority) must be of type int, string given\n\
         TypeError: syslog(): Argument #2 ($message) must be of type string, array given\n\
         TypeError: syslog(): Argument #1 ($priority) must be of type int, string given\n\
         [8192] openlog(): Passing null to parameter #1 ($prefix) of type string is deprecated\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         ");
    assert_logged(
        &out.stderr,
        ": first-class\n: call_user_func\nnamed: spread\nnamed: named arguments\nev: from eval\n",
        &["first-class", "call_user_func", "spread", "named arguments", "from eval"],
        &["dynamic after close", "upper case"],
    );
}

/// Verifies `strict_types=1` refuses every value but the declared type, `Stringable` objects
/// and `null` included, for direct calls and first-class callables.
#[test]
fn test_core_syslog_strict_types() {
    let out = compile_and_run_capture(r##"<?php
declare(strict_types=1);
function pick(mixed $v): mixed { return $v; }
class Name { public function __toString(): string { return "from object"; } }
foreach ([
    fn() => openlog(pick(1), LOG_PERROR, LOG_USER),
    fn() => openlog("p", pick("32"), LOG_USER),
    fn() => openlog("p", LOG_PERROR, pick(8.0)),
    fn() => syslog(pick(true), "m"),
    fn() => syslog(LOG_ERR, pick(new Name())),
    fn() => syslog(LOG_ERR, pick(null)),
] as $f) {
    try { $f(); echo "ok\n"; } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
}
$open = openlog(...);
$object = new stdClass();
try { $open(pick([]), pick("x"), $object); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$log = syslog(...);
try { $log(pick("x"), $object); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(openlog("strict", LOG_PERROR, LOG_USER), syslog(LOG_ERR, "strict"), closelog());"##);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "\
         openlog(): Argument #1 ($prefix) must be of type string, int given\n\
         openlog(): Argument #2 ($flags) must be of type int, string given\n\
         openlog(): Argument #3 ($facility) must be of type int, float given\n\
         syslog(): Argument #1 ($priority) must be of type int, true given\n\
         syslog(): Argument #2 ($message) must be of type string, Name given\n\
         syslog(): Argument #2 ($message) must be of type string, null given\n\
         openlog(): Argument #1 ($prefix) must be of type string, array given\n\
         syslog(): Argument #1 ($priority) must be of type int, string given\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         ");
    assert_logged(&out.stderr, "strict: strict\n", &["strict"], &[]);
}

/// Verifies what older versions log: php 8.0 ends the message at a NUL byte, and php 8.1 to 8.3
/// leave the opening to the C library, so after `closelog()` the `LOG_PERROR` of the last
/// `openlog()` still copies the entry to stderr, under the name of the program (`test` here).
/// PHP 8.5.10, whose `syslog()` is still that of 8.1 to 8.3, prints it as `php`, its own name.
#[test]
fn test_core_syslog_entries_by_version() {
    use elephc::php_version::PhpVersion;
    let source = r##"<?php
syslog(LOG_ERR, "never opened");
openlog("t", LOG_PERROR, LOG_USER);
syslog(LOG_ERR, "a\0b\nc");
closelog();
syslog(LOG_ERR, "after close");
"##;
    for (version, linux) in [
        (PhpVersion::Php80, "t: a\n"),
        (PhpVersion::Php81, "t: a\\x00b\nt: c\ntest: after close\n"),
        (PhpVersion::Php83, "t: a\\x00b\nt: c\ntest: after close\n"),
        (PhpVersion::Php84, "t: a\\x00b\nt: c\n"),
        (PhpVersion::Php85, "t: a\\x00b\nt: c\n"),
    ] {
        let out = compile_and_run_capture_merged_with_php_version(source, version);
        assert!(out.success, "{version:?}: {}", out.stdout);
        let whole = version >= PhpVersion::Php81;
        assert_eq!(out.stdout.contains("a\\x00b"), whole, "{version:?}: {}", out.stdout);
        assert_logged(&out.stdout, linux, &[], &["never opened"]);
    }
}

/// Verifies a prefix with a NUL byte: php 8.6 throws `ValueError` before it binds the next
/// argument and releases a `Stringable`'s text, and earlier versions open the log.
#[test]
fn test_core_syslog_prefix_with_a_nul_byte_by_version() {
    use elephc::php_version::PhpVersion;
    let source = r##"<?php
class Name { public function __toString(): string { return "a\0b" . str_repeat("c", 3); } }
function pick(mixed $v): mixed { return $v; }
$open = openlog(...);
foreach (["a\0b", new Name(), "ok"] as $prefix) {
    try { var_dump(openlog($prefix, 0, LOG_USER)); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump($open($prefix, 0, LOG_USER)); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
try { openlog("a\0b", pick("x"), LOG_USER); } catch (\Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"##;
    let refused = "ValueError: openlog(): Argument #1 ($prefix) must not contain any null bytes\n";
    assert_eq!(
        compile_and_run_with_php_version(source, PhpVersion::Php86),
        format!("{}bool(true)\nbool(true)\n{refused}", refused.repeat(4))
    );
    assert_eq!(
        compile_and_run_with_php_version(source, PhpVersion::Php85),
        format!(
            "{}TypeError: openlog(): Argument #2 ($flags) must be of type int, string given\n",
            "bool(true)\n".repeat(6)
        )
    );
}

/// Verifies `ini_set('syslog.filter')` changes what the next entries let through, from compiled
/// code and from `eval()`, refuses an unknown filter, and that `ini_restore()` brings the
/// startup one back. The output is that of `php -n` 8.5.10 and 8.6.1.
#[test]
fn test_core_syslog_filter_directive_at_run_time() {
    let out = compile_and_run_capture(r##"<?php
openlog("t", LOG_PERROR, LOG_USER);
function log_both(string $filter): void {
    echo json_encode(ini_set("syslog.filter", $filter)), " ", ini_get("syslog.filter"), "\n";
    syslog(LOG_ERR, "a\tb\x7fé\x01\nsecond\n");
}
foreach (["raw", "ascii", "all", "no-ctrl", "RAW", "", "bogus"] as $filter) {
    log_both($filter);
}
$name = "ini_" . ($argc > 0 ? "set" : "get");
var_dump($name("syslog.filter", "ascii"));
syslog(LOG_ERR, "dynamic é");
ini_restore("syslog.filter");
syslog(LOG_ERR, "restored é\t");
eval('ini_set("syslog.filter", "ascii"); syslog(LOG_ERR, "eval é");');
var_dump(ini_get("syslog.filter"), ini_set("syslog.ident", "x"), ini_set("syslog.facility", "LOG_MAIL"));
$all = ini_get_all("core");
foreach (["syslog.facility", "syslog.filter", "syslog.ident"] as $name) { echo json_encode($all[$name]), "\n"; }
"##);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "\
         \"no-ctrl\" raw\n\"raw\" ascii\n\"ascii\" all\n\"all\" no-ctrl\nfalse no-ctrl\nfalse no-ctrl\nfalse no-ctrl\n\
         string(7) \"no-ctrl\"\n\
         string(5) \"ascii\"\nbool(false)\nbool(false)\n\
         {\"global_value\":\"LOG_USER\",\"local_value\":\"LOG_USER\",\"access\":4}\n\
         {\"global_value\":\"no-ctrl\",\"local_value\":\"ascii\",\"access\":7}\n\
         {\"global_value\":\"php\",\"local_value\":\"php\",\"access\":4}\n");
    let default = "t: a\\x09b\\x7fé\\x01\nt: second\nt: \n";
    assert_logged(
        &out.stderr,
        &format!(
            "t: a\tb\x7fé\x01\nsecond\n\
             t: a\\x09b\\x7f\\xc3\\xa9\\x01\nt: second\nt: \n\
             t: a\tb\\x7fé\x01\nt: second\nt: \n{}\
             t: dynamic \\xc3\\xa9\nt: restored é\\x09\nt: eval \\xc3\\xa9\n",
            default.repeat(4)
        ),
        &["a\\x09b\\x7f\\xc3\\xa9\\x01", "dynamic \\xc3\\xa9", "restored é\\x09", "eval \\xc3\\xa9"],
        &[],
    );
}

/// Verifies the startup values: `--ini` sets the first filter, `ini_get()` reports the spelling
/// given, and php's handlers keep the default for a value they refuse. `raw` ends an entry at a
/// NUL byte, as the C library does.
#[test]
fn test_core_syslog_directives_at_startup() {
    let source = r##"<?php
openlog("t", LOG_PERROR, LOG_USER);
syslog(LOG_ERR, "é\t\0rest");
echo json_encode([ini_get("syslog.filter"), ini_get("syslog.facility"), ini_get("syslog.ident")]);
"##;
    for (ini, reported, linux) in [
        (&[("syslog.filter", "raw"), ("syslog.facility", "local3"), ("syslog.ident", "app")][..],
            r#"["raw","local3","app"]"#, "t: é\t\n"),
        (&[("syslog.filter", "ascii"), ("syslog.facility", "LOG_MAIL"), ("syslog.ident", "Off")],
            r#"["ascii","LOG_MAIL",""]"#, "t: \\xc3\\xa9\\x09\\x00rest\n"),
        (&[("syslog.filter", "bogus"), ("syslog.facility", "8")],
            r#"["no-ctrl","LOG_USER","php"]"#, "t: é\\x09\\x00rest\n"),
    ] {
        let ini: Vec<_> = ini.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
        let out = compile_and_run_capture_with_ini(source, &ini);
        assert!(out.success, "{ini:?}: {}", out.stderr);
        assert_eq!(out.stdout, reported, "{ini:?}");
        assert_logged(&out.stderr, linux, &[], &[]);
    }
}
