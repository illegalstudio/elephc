//! Purpose:
//! Codegen tests for `get_browser()` and the `browscap` directive: the table loaded at startup,
//! the section lookup, the startup messages and the argument binding.
//!
//! Called from:
//! - `tests/codegen_tests_ext.rs`.
//!
//! Key details:
//! - Every expected output was produced by the PHP 8.5.10 CLI (`php -n -d browscap=...`) running
//!   the same `test.php` beside the same files, from their directory, with the same environment.
//!   The fixture directory is named `D` in the output.
//! - stdout and stderr are compared separately and raw: startup messages go to one or the other
//!   by `display_errors` and `display_startup_errors`, and php's display copy stays on stdout.
//! - Every fixture sets `HTTP_USER_AGENT` itself or does not read it, so the test process's own
//!   environment never decides an answer.

use crate::support::*;

/// The browscap file most fixtures load: wildcard sections, a parent chain, the boolean words,
/// a regex metacharacter section, a repeated section and the fallback section.
const BROWSCAP: &str = r#"; capabilities for the get_browser() tests
orphan=ignored before any section

[DefaultProperties]
Browser=Default
Version=0.0
isMobileDevice=false
Crawler=off
JavaScript=yes

[Firefox]
Parent=DefaultProperties
Browser=Firefox
JavaScript=on
Comment="quoted; kept"

[Mozilla/5.0 (*) Gecko/* Firefox/*]
parent=Firefox
Platform=Generic

[Mozilla/5.0 (X11; Linux*) Gecko/* Firefox/9?.*]
Parent=Firefox
Platform=Linux
Version=9x

[exact agent]
Browser=Exact

[EXACT AGENT 2]
Browser=Upper

[A.b(c)~d+e\f*]
Browser=Meta
tags[]=skipped
123=numeric key

[Replaced]
Browser=First

[Replaced]
Browser=Second

[Default Browser Capability Settings]
Browser=Fallback
"#;

/// The outcome of one run: stdout and stderr with the fixture directory named `D` (macOS
/// reports the `/private` real path of a `/var` temporary directory), and the exit status.
struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

/// Compiles `source` with the `--ini` pairs `ini`, writes `files` beside it and runs it there
/// with `env`.
fn run(source: &str, ini: &[(&str, &str)], files: &[(&str, &[u8])], env: &[(&str, &str)]) -> Run {
    let ini: Vec<(String, String)> = ini.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let env: Vec<(&str, &std::ffi::OsStr)> = env.iter().map(|(k, v)| (*k, std::ffi::OsStr::new(*v))).collect();
    let (output, dir) = compile_and_run_raw_with_ini_files_and_env(source, &ini, files, &env);
    let real = format!("/private{dir}");
    let mask = |text: &str| text.replace(&real, "D").replace(&dir, "D");
    Run {
        stdout: mask(&output.stdout),
        stderr: mask(&output.stderr),
        code: output.status.code(),
    }
}

/// Runs `source` with the shared browscap file loaded and asserts it ends cleanly with nothing
/// on stderr, answering its stdout.
fn run_loaded(source: &str, env: &[(&str, &str)]) -> String {
    let out = run(source, &[("browscap", "browscap.ini")], &[("browscap.ini", BROWSCAP.as_bytes())], env);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "stdout: {}", out.stdout);
    out.stdout
}

/// The lookup follows php-src: an exact section name first, then the first section equal case
/// aside, else the wildcard match with the most literal bytes, else the fallback section; the
/// keys are the regex, the pattern, the parent and the pairs of the section and its parents,
/// lowercased, the first value of a key kept, booleans as `"1"` / `""`, a numeric key kept as a
/// string, and the answer an object or an array.
#[test]
fn test_get_browser_matches_sections_as_php() {
    let out = run_loaded(
        r#"<?php
foreach ([
    "Mozilla/5.0 (X11; Linux x86_64) Gecko/20100101 Firefox/91.0",
    "Mozilla/5.0 (Windows NT 10.0) Gecko/20100101 Firefox/120.0",
    "exact agent",
    "Exact Agent 2",
    "A.B(C)~D+E\\F tail",
    "replaced",
    "something else",
    "",
] as $agent) {
    echo json_encode(get_browser($agent, true)), "\n";
}
var_dump(get_browser("exact agent"));
var_dump(array_keys(get_browser("a.b(c)~d+e\\f", true)));
$o = GET_BROWSER(return_array: false, user_agent: "Exact Agent 2");
echo get_class($o), " ", $o->browser, "\n";
$flag = $argc > 5;
var_dump(is_array(get_browser("exact agent", $flag)), is_array(get_browser("exact agent", !$flag)));
"#,
        &[],
    );
    assert_eq!(
        out,
        r#"{"browser_name_regex":"~^mozilla\/5\\.0 \\(x11; linux.*\\) gecko\/.* firefox\/9.\\..*$~","browser_name_pattern":"Mozilla\/5.0 (X11; Linux*) Gecko\/* Firefox\/9?.*","parent":"Firefox","platform":"Linux","version":"9x","browser":"Firefox","javascript":"1","comment":"quoted; kept","ismobiledevice":"","crawler":""}
{"browser_name_regex":"~^mozilla\/5\\.0 \\(.*\\) gecko\/.* firefox\/.*$~","browser_name_pattern":"Mozilla\/5.0 (*) Gecko\/* Firefox\/*","parent":"Firefox","platform":"Generic","browser":"Firefox","javascript":"1","comment":"quoted; kept","version":"0.0","ismobiledevice":"","crawler":""}
{"browser_name_regex":"~^exact agent$~","browser_name_pattern":"exact agent","browser":"Exact"}
{"browser_name_regex":"~^exact agent 2$~","browser_name_pattern":"EXACT AGENT 2","browser":"Upper"}
{"browser_name_regex":"~^a\\.b\\(c\\)\\~d\\+e\\\\f.*$~","browser_name_pattern":"A.b(c)~d+e\\f*","browser":"Meta","123":"numeric key"}
{"browser_name_regex":"~^replaced$~","browser_name_pattern":"Replaced","browser":"Second"}
{"browser_name_regex":"~^default browser capability settings$~","browser_name_pattern":"Default Browser Capability Settings","browser":"Fallback"}
{"browser_name_regex":"~^default browser capability settings$~","browser_name_pattern":"Default Browser Capability Settings","browser":"Fallback"}
object(stdClass)#1 (3) {
  ["browser_name_regex"]=>
  string(15) "~^exact agent$~"
  ["browser_name_pattern"]=>
  string(11) "exact agent"
  ["browser"]=>
  string(5) "Exact"
}
array(4) {
  [0]=>
  string(18) "browser_name_regex"
  [1]=>
  string(20) "browser_name_pattern"
  [2]=>
  string(7) "browser"
  [3]=>
  string(3) "123"
}
stdClass Upper
bool(false)
bool(true)
"#
    );
}

/// Without an agent, `get_browser()` reads `$_SERVER['HTTP_USER_AGENT']` as the process started:
/// neither `putenv()` nor a later write to `$_SERVER` changes it.
#[test]
fn test_get_browser_reads_the_startup_user_agent() {
    let out = run_loaded(
        r#"<?php
putenv("HTTP_USER_AGENT=exact agent");
$_SERVER['HTTP_USER_AGENT'] = 'exact agent';
echo get_browser()->browser_name_pattern, "\n";
echo get_browser(null, true)["platform"], "\n";
echo get_browser(return_array: true)["browser"], "\n";
"#,
        &[("HTTP_USER_AGENT", "Mozilla/5.0 (Windows NT 10.0) Gecko/20100101 Firefox/120.0")],
    );
    assert_eq!(out, "Mozilla/5.0 (*) Gecko/* Firefox/*\nGeneric\nFirefox\n");
}

/// The fixture of the warning tests: the warning displayed, then handed to a handler.
const WARNINGS: &str = r#"<?php
var_dump(get_browser());
set_error_handler(function ($level, $message) { echo "[$level] $message\n"; return true; });
var_dump(get_browser(null, true));
$b = get_browser("exact agent");
var_dump($b === false ? false : $b->browser);
"#;

/// A `variables_order` without `S` registers no `$_SERVER`, so a missing agent warns even with
/// `HTTP_USER_AGENT` in the environment; a given agent still answers.
#[test]
fn test_get_browser_warns_without_a_server_user_agent() {
    let out = run(
        WARNINGS,
        &[("browscap", "browscap.ini"), ("variables_order", "EGPC")],
        &[("browscap.ini", BROWSCAP.as_bytes())],
        &[("HTTP_USER_AGENT", "exact agent")],
    );
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        out.stdout,
        r#"
Warning: get_browser(): HTTP_USER_AGENT variable is not set, cannot determine user agent name in D/test.php on line 2
bool(false)
[2] get_browser(): HTTP_USER_AGENT variable is not set, cannot determine user agent name
bool(false)
string(5) "Exact"
"#
    );
}

/// An unset or empty `browscap` directive loads nothing: every call warns before it reads its
/// arguments and answers `false`.
#[test]
fn test_get_browser_warns_without_the_directive() {
    let expected = r#"
Warning: get_browser(): browscap ini directive not set in D/test.php on line 2
bool(false)
[2] get_browser(): browscap ini directive not set
bool(false)
[2] get_browser(): browscap ini directive not set
bool(false)
"#;
    for ini in [&[][..], &[("browscap", "")][..]] {
        let out = run(WARNINGS, ini, &[], &[("HTTP_USER_AGENT", "exact agent")]);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{ini:?}");
        assert_eq!(out.stdout, expected, "{ini:?}");
    }
}

/// `browscap` is a `PHP_INI_SYSTEM` directive without a default: `ini_get()` answers the startup
/// text or `""`, `ini_set()` answers `false`, `ini_restore()` keeps it, and `ini_get_all()` lists
/// it under Core with access 4, `null` when unset.
#[test]
fn test_browscap_directive_reports_its_startup_text() {
    let source = r#"<?php
var_dump(ini_get("browscap"), ini_set("browscap", "other.ini"), ini_get("browscap"));
ini_restore("browscap");
var_dump(ini_get_all(null, false)["browscap"], ini_get_all("core")["browscap"]);
"#;
    let set = run(source, &[("browscap", "browscap.ini")], &[("browscap.ini", BROWSCAP.as_bytes())], &[]);
    assert_eq!(
        (set.code, set.stderr.as_str(), set.stdout.as_str()),
        (
            Some(0),
            "",
            r#"string(12) "browscap.ini"
bool(false)
string(12) "browscap.ini"
string(12) "browscap.ini"
array(3) {
  ["global_value"]=>
  string(12) "browscap.ini"
  ["local_value"]=>
  string(12) "browscap.ini"
  ["access"]=>
  int(4)
}
"#
        )
    );
    let unset = run(source, &[], &[], &[]);
    assert_eq!(
        (unset.code, unset.stderr.as_str(), unset.stdout.as_str()),
        (
            Some(0),
            "",
            r#"string(0) ""
bool(false)
string(0) ""
NULL
array(3) {
  ["global_value"]=>
  NULL
  ["local_value"]=>
  NULL
  ["access"]=>
  int(4)
}
"#
        )
    );
    let off = run(source, &[("browscap", "off")], &[], &[]);
    assert_eq!(
        (off.code, off.stderr.as_str(), off.stdout.as_str()),
        (
            Some(0),
            "",
            r#"string(0) ""
bool(false)
string(0) ""
string(0) ""
array(3) {
  ["global_value"]=>
  string(0) ""
  ["local_value"]=>
  string(0) ""
  ["access"]=>
  int(4)
}
"#
        )
    );
}

/// A browscap file that cannot be opened, or a section that names itself as its parent, ends the
/// process with status 254 before any script code runs. The messages follow php's startup
/// display: on stdout after an empty line by default, on stderr for `display_errors=stderr`, and
/// logged to stderr with the `PHP ` prefix when `display_errors` or `display_startup_errors` is
/// off.
#[test]
fn test_browscap_startup_failures_end_the_process_as_php() {
    let source = "<?php echo \"ran\\n\";\n";
    let missing_warning = "Warning: Cannot open \"missing.ini\" for reading in Unknown on line 0\n";
    let missing_fatal = "Fatal error: Unable to start standard module in Unknown on line 0\nStack trace:\n#0 {main}\n";
    let cases: [(&[(&str, &str)], String, String); 3] = [
        (&[], format!("\n{missing_warning}\n{missing_fatal}"), String::new()),
        (&[("display_errors", "stderr")], String::new(), format!("{missing_warning}{missing_fatal}")),
        (
            &[("display_startup_errors", "0")],
            String::new(),
            format!("PHP {}PHP {}", missing_warning.replacen(": ", ":  ", 1), missing_fatal.replacen(": ", ":  ", 1)),
        ),
    ];
    for (extra, stdout, stderr) in cases {
        let mut ini = vec![("browscap", "missing.ini")];
        ini.extend_from_slice(extra);
        let out = run(source, &ini, &[], &[]);
        assert_eq!((out.code, out.stdout, out.stderr), (Some(254), stdout, stderr), "{extra:?}");
    }
    let self_parent = b"[Self]\nparent=SELF\nBrowser=x\n";
    let fatal = "Invalid browscap ini file: 'Parent' value cannot be same as the section name: Self (in file self.ini) in Unknown on line 0\nStack trace:\n#0 {main}\n";
    let out = run(source, &[("browscap", "self.ini")], &[("self.ini", self_parent)], &[]);
    assert_eq!((out.code, out.stdout, out.stderr), (Some(254), format!("\nFatal error: {fatal}"), String::new()));
    let out = run(source, &[("browscap", "self.ini"), ("display_errors", "0")], &[("self.ini", self_parent)], &[]);
    assert_eq!((out.code, out.stdout, out.stderr), (Some(254), String::new(), format!("PHP Fatal error:  {fatal}")));
}

/// The fixture that shows what a damaged file loaded.
const SHOW: &str = r#"<?php
echo "ran\n";
echo json_encode(get_browser("short", true)), "\n";
echo json_encode(get_browser("next", true)), "\n";
echo json_encode(get_browser("good", true)), "\n";
echo json_encode(get_browser("anything", true)), "\n";
"#;

/// php-src skips a section name longer than 65535 bytes with a startup warning, and the pairs
/// after it join the section before; an ini syntax
/// error goes to stderr and keeps what was parsed; a directory or an empty file loads an empty
/// table.
#[test]
fn test_browscap_startup_warnings_keep_the_table() {
    let long = format!("[Short]\nBrowser=short\n[{}]\nBrowser=long\nExtra=after\n[Next]\nBrowser=next\n", "L".repeat(65536));
    let loaded = r#"ran
{"browser_name_regex":"~^short$~","browser_name_pattern":"Short","browser":"short","extra":"after"}
{"browser_name_regex":"~^next$~","browser_name_pattern":"Next","browser":"next"}
false
false
"#;
    let warning = "Warning: PHP Startup: Skipping excessively long pattern of length 65536 in Unknown on line 0\n";
    let cases: [(&[(&str, &str)], String, String); 2] = [
        (&[], format!("\n{warning}{loaded}"), String::new()),
        (&[("display_startup_errors", "0")], loaded.to_string(), format!("PHP {}", warning.replacen(": ", ":  ", 1))),
    ];
    for (extra, stdout, stderr) in cases {
        let mut ini = vec![("browscap", "long.ini")];
        ini.extend_from_slice(extra);
        let out = run(SHOW, &ini, &[("long.ini", long.as_bytes())], &[]);
        assert_eq!((out.code, out.stdout, out.stderr), (Some(0), stdout, stderr), "{extra:?}");
    }
    let out = run(
        SHOW,
        &[("browscap", "syntax.ini")],
        &[("syntax.ini", b"[Good]\nBrowser=good\n[Bad\nBrowser=bad\n")],
        &[],
    );
    assert_eq!(
        (out.code, out.stdout, out.stderr),
        (
            Some(0),
            "ran\nfalse\nfalse\n{\"browser_name_regex\":\"~^good$~\",\"browser_name_pattern\":\"Good\",\"browser\":\"good\"}\nfalse\n".to_string(),
            "PHP:  syntax error, unexpected end of file, expecting ']' in syntax.ini on line 3\n".to_string()
        )
    );
    for (path, files) in [("adir", &[("adir/keep", &b""[..])][..]), ("empty.ini", &[("empty.ini", &b""[..])][..])] {
        let out = run(SHOW, &[("browscap", path)], files, &[]);
        assert_eq!((out.code, out.stdout, out.stderr), (Some(0), "ran\nfalse\nfalse\nfalse\nfalse\n".to_string(), String::new()), "{path}");
    }
}

/// `$user_agent` binds as php's `?string` and `$return_array` as a `bool`: a `Stringable` object,
/// a scalar and `true` convert in coercive mode, a null flag deprecates, an array or another
/// object throws `TypeError` naming `?string`, and the builtin works through a variable name, a
/// first-class callable, `call_user_func()`, `array_map()` and `eval()`.
#[test]
fn test_get_browser_binds_arguments_as_php() {
    let out = run_loaded(
        r#"<?php
class Agent { public function __toString(): string { return "exact agent"; } }
class Plain {}
echo get_browser(new Agent)->browser, "\n";
echo get_browser(12, true)["browser"], "\n";
echo get_browser(1.5, 1)["browser"], "\n";
echo get_browser(true, "")->browser, "\n";
$maybe = $argc > 5 ? "x" : null;
echo json_encode(get_browser("exact agent", $maybe)), "\n";
foreach ([[1], new Plain] as $bad) {
    try { get_browser($bad); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
$bad = $argc > 5 ? "x" : [];
try { get_browser("exact agent", $bad); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$f = 'get_browser';
echo $f("exact agent", true)["browser"], "\n";
$g = get_browser(...);
echo $g("Exact Agent 2")->browser, "\n";
echo call_user_func('get_browser', "replaced", true)["browser"], "\n";
echo json_encode(array_map('get_browser', ["exact agent"])), "\n";
echo eval('return get_browser("exact agent", true)["browser"];'), "\n";
"#,
        &[],
    );
    assert_eq!(
        out,
        r#"Exact
Fallback
Fallback
Fallback

Deprecated: get_browser(): Passing null to parameter #2 ($return_array) of type bool is deprecated in D/test.php on line 9
{"browser_name_regex":"~^exact agent$~","browser_name_pattern":"exact agent","browser":"Exact"}
get_browser(): Argument #1 ($user_agent) must be of type ?string, array given
get_browser(): Argument #1 ($user_agent) must be of type ?string, Plain given
get_browser(): Argument #2 ($return_array) must be of type bool, array given
Exact
Upper
Second
[{"browser_name_regex":"~^exact agent$~","browser_name_pattern":"exact agent","browser":"Exact"}]
Exact
"#
    );
}

/// Under `strict_types=1` only a string or null binds `$user_agent` and only a bool binds
/// `$return_array`; null still reads the startup agent.
#[test]
fn test_get_browser_binds_strict_arguments_as_php() {
    let out = run_loaded(
        r#"<?php
declare(strict_types=1);
foreach ([12, null] as $agent) {
    try { var_dump(get_browser($agent, true)["browser"]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
try { get_browser("exact agent", 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
        &[("HTTP_USER_AGENT", "exact agent")],
    );
    assert_eq!(
        out,
        r#"get_browser(): Argument #1 ($user_agent) must be of type ?string, int given
string(5) "Exact"
get_browser(): Argument #2 ($return_array) must be of type bool, int given
"#
    );
}

/// A browscap parse takes its working memory from `malloc`, as php-src's persistent startup
/// parse does: with the smallest heap, a file whose copy and parser stacks would not fit in it
/// still loads instead of ending the program with a heap fatal.
#[test]
fn test_browscap_startup_parse_stays_off_the_heap() {
    let file: String = (0..200).map(|i| format!("[agent number {i:03}*]\nBrowser=B{i}\n")).collect();
    assert!(file.len() > 6000);
    let source = r#"<?php
$b = get_browser("agent number 150 x", true);
echo $b === false ? "false" : $b["browser"], "\n";
"#;
    let ini = vec![("browscap".to_string(), "browscap.ini".to_string())];
    let (out, _) = compile_and_run_raw_with_ini_files_env_and_heap(source, &ini, &[("browscap.ini", file.as_bytes())], &[], 65536);
    assert_eq!((out.stdout.as_str(), out.stderr.as_str(), out.status.code()), ("B150\n", "", Some(0)));
}
