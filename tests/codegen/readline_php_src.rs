//! Purpose:
//! The php-src `ext/readline/tests` cases that apply to a GNU Readline build, migrated
//! into Rust codegen tests.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext php_src_readline` through Rust's test harness.
//!
//! Key details:
//! - Source: the `PHP-8.5` branch of php-src. Each test is named after its `.phpt`
//!   file and carries the case's `--FILE--` section unchanged. The expected output is
//!   the one PHP 8.5.10 built with GNU Readline 8.3 prints with stdin on `/dev/null`,
//!   which is the `--EXPECT--` section with its `%` patterns resolved.
//! - `readline_info_pending_input` and `readline_info_completion_append_character`
//!   follow the branch, which fixed non-ASCII bytes after 8.5.10 (8.5.10 answers the
//!   pending input as a signed char and crashes on a non-ASCII append character).
//! - The cases that read or write `$HOME/.history` run with `HOME` set to an empty
//!   temporary directory, so they never touch the user's history.
//! - Not migrated: the `libedit_*` cases and `bug72538` (libedit builds only), the
//!   `readline_cli_*` cases and `bug77812-readline` (they drive PHP's interactive
//!   shell, `php -a`), and the two `open_basedir` cases (elephc has no general
//!   `open_basedir` restriction). `bug69054` runs without its `open_basedir` INI line,
//!   which only mattered for php-src's null dereference.

use crate::support::*;

/// Runs `source` with `HOME` set to a fresh empty directory, removed afterwards.
fn run_with_empty_home(case: &str, source: &str) -> String {
    let home = std::env::temp_dir().join(format!(
        "elephc_readline_php_src_{}_{}",
        case,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let out = compile_and_run_with_env(source, &[("HOME", home.as_os_str())]);
    let _ = std::fs::remove_dir_all(&home);
    out
}

/// bug69054: reading the default history file without a name must not crash.
#[test]
fn test_php_src_readline_bug69054() {
    let out = run_with_empty_home("bug69054", "<?php readline_read_history(); ?>\n==DONE==\n");
    assert_eq!(out, "==DONE==\n");
}

/// gh16812: setting `line_buffer` after writing the default history file returns the
/// previous, empty, line.
#[test]
fn test_php_src_readline_gh16812() {
    let out = run_with_empty_home(
        "gh16812",
        r#"<?php
readline_write_history(NULL);
var_dump(readline_info('line_buffer', 'test'));
?>
"#,
    );
    assert_eq!(out, "string(0) \"\"\n");
}

/// gh18139: overriding `readline_name` and `line_buffer` returns each previous value.
#[test]
fn test_php_src_readline_gh18139() {
    let out = compile_and_run(
        r#"<?php

var_dump(readline_info('readline_name', 'first'));
var_dump(readline_info('readline_name', 'second'));
var_dump(readline_info('line_buffer', 'third'));
var_dump(readline_info('line_buffer', 'fourth'));

?>
"#,
    );
    assert_eq!(
        out,
        "string(5) \"other\"\nstring(5) \"first\"\nstring(0) \"\"\nstring(5) \"third\"\n"
    );
}

/// readline_add_history_001: an empty line is a history entry too.
#[test]
fn test_php_src_readline_add_history_001() {
    let out = compile_and_run(
        r#"<?php

var_dump(readline_add_history('foo'));
var_dump(readline_list_history());
var_dump(readline_add_history(''));
var_dump(readline_list_history());
var_dump(readline_clear_history());

?>
"#,
    );
    assert_eq!(
        out,
        r#"bool(true)
array(1) {
  [0]=>
  string(3) "foo"
}
bool(true)
array(2) {
  [0]=>
  string(3) "foo"
  [1]=>
  string(0) ""
}
bool(true)
"#
    );
}

/// readline_basic: a line of redirected input. GNU Readline also echoes the line after
/// the prompt, which the `%A` of the `.phpt` absorbs; elephc does not (see
/// `docs/php/readline.md`).
#[test]
fn test_php_src_readline_basic() {
    let out = compile_and_run_with_stdin(
        r#"<?php

var_dump(readline('Enter some text:'));

?>
"#,
        "I love PHP\n",
    );
    assert_eq!(out, "Enter some text:string(10) \"I love PHP\"\n");
}

/// readline_callback_handler_install_001: installing prints the prompt, and a string
/// naming no function is a `TypeError`.
#[test]
fn test_php_src_readline_callback_handler_install_001() {
    let out = compile_and_run(
        r#"<?php

function foo() {
    readline_callback_handler_remove();
}

var_dump(readline_callback_handler_install('testing: ', 'foo'));
try {
    var_dump(readline_callback_handler_install('testing: ', 'foobar!'));
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

?>
"#,
    );
    assert_eq!(
        out,
        "testing: bool(true)\nreadline_callback_handler_install(): Argument #2 ($callback) must be a valid callback, function \"foobar!\" not found or invalid function name\n"
    );
}

/// readline_callback_handler_remove_001: removing without a handler answers `false`,
/// and a function declared later in the file is already a valid handler.
#[test]
fn test_php_src_readline_callback_handler_remove_001() {
    let out = compile_and_run(
        r#"<?php

var_dump(readline_callback_handler_remove());
var_dump(readline_callback_handler_install('testing: ', 'foo'));

function foo() { }
var_dump(readline_callback_handler_install('testing: ', 'foo'));
var_dump(readline_callback_handler_remove());

?>
"#,
    );
    assert_eq!(
        out,
        "bool(false)\ntesting: bool(true)\ntesting: bool(true)\nbool(true)\n"
    );
}

/// readline_clear_history_001: clearing an empty history answers `true`.
#[test]
fn test_php_src_readline_clear_history_001() {
    let out = compile_and_run(
        r#"<?php

var_dump(readline_clear_history());

?>
"#,
    );
    assert_eq!(out, "bool(true)\n");
}

/// readline_completion_function_001: user and builtin function names are accepted; an
/// int or a float is a `TypeError`.
#[test]
fn test_php_src_readline_completion_function_001() {
    let out = compile_and_run(
        r#"<?php

function foo() { }

$data = array(
    'foo',
    'strtolower',
    1,
    1.1231
);

foreach ($data as $callback) {
    try {
        var_dump(readline_completion_function($callback));
    } catch (\TypeError $e) {
        echo $e->getMessage() . \PHP_EOL;
    }
}

?>
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nreadline_completion_function(): Argument #1 ($callback) must be a valid callback, no array or string given\nreadline_completion_function(): Argument #1 ($callback) must be a valid callback, no array or string given\n"
    );
}

/// readline_info_001: the full variable array, an unknown name (an int coerced to a
/// string), and the setters of the string, int, character and bool variables.
#[test]
fn test_php_src_readline_info_001() {
    let out = compile_and_run(
        r#"<?php

var_dump(readline_info());
var_dump(readline_info(1));
var_dump(readline_info(1,1));
var_dump(readline_info('line_buffer'));
var_dump(readline_info('readline_name'));
var_dump(readline_info('readline_name', 1));
var_dump(readline_info('readline_name'));
var_dump(readline_info('attempted_completion_over',1));
var_dump(readline_info('attempted_completion_over'));
var_dump(readline_info('completion_append_character', "\0"));
var_dump(readline_info('completion_append_character'));
var_dump(readline_info('completion_suppress_append', true));
var_dump(readline_info('completion_suppress_append'));

?>
"#,
    );
    assert_eq!(
        out,
        r#"array(14) {
  ["line_buffer"]=>
  string(0) ""
  ["point"]=>
  int(0)
  ["end"]=>
  int(0)
  ["mark"]=>
  int(0)
  ["done"]=>
  int(0)
  ["pending_input"]=>
  int(0)
  ["prompt"]=>
  string(0) ""
  ["terminal_name"]=>
  string(0) ""
  ["completion_append_character"]=>
  string(1) " "
  ["completion_suppress_append"]=>
  bool(false)
  ["erase_empty_line"]=>
  int(0)
  ["library_version"]=>
  string(3) "8.3"
  ["readline_name"]=>
  string(5) "other"
  ["attempted_completion_over"]=>
  int(0)
}
NULL
NULL
string(0) ""
string(5) "other"
string(5) "other"
string(1) "1"
int(0)
int(1)
string(1) " "
string(0) ""
bool(false)
bool(true)
"#
    );
}

/// readline_info_002: `line_buffer` keeps what was set, longer or shorter, and writing
/// the history does not disturb it.
#[test]
fn test_php_src_readline_info_002() {
    let out = compile_and_run(
        r#"<?php

$name = tempnam('/tmp', 'readline.tmp');

var_dump(readline_info('line_buffer'));
readline_info('line_buffer', 'abcdef');
var_dump(readline_info('line_buffer'));
readline_add_history('123');
readline_write_history($name);
readline_info('line_buffer', 'abcdefghijkl');
var_dump(readline_info('line_buffer'));

var_dump(file_get_contents($name));

unlink($name);
?>
"#,
    );
    assert_eq!(
        out,
        "string(0) \"\"\nstring(6) \"abcdef\"\nstring(12) \"abcdefghijkl\"\nstring(4) \"123\n\"\n"
    );
}

/// readline_info_completion_append_character: the append character is the first byte
/// of the string, kept unsigned, and an empty string clears it.
#[test]
fn test_php_src_readline_info_completion_append_character() {
    let out = compile_and_run(
        r#"<?php
readline_info('completion_append_character', '');
foreach (["\x7f", "\x80", "\xfftail", ''] as $value) {
    $old = readline_info('completion_append_character', $value);
    $current = readline_info('completion_append_character');
    $info = readline_info();
    printf("old=%s current=%s info=%s\n",
        bin2hex($old),
        bin2hex($current),
        bin2hex($info['completion_append_character'])
    );
}
?>
"#,
    );
    assert_eq!(
        out,
        "old= current=7f info=7f\nold=7f current=80 info=80\nold=80 current=ff info=ff\nold=ff current= info=\n"
    );
}

/// readline_info_pending_input: the pending input is the first byte of the string,
/// kept unsigned, and an empty string clears it.
#[test]
fn test_php_src_readline_info_pending_input() {
    let out = compile_and_run(
        r#"<?php
readline_info('pending_input', '');
foreach (["\x7f", "\x80", "\xfe", "\xfftail", ''] as $value) {
    $old = readline_info('pending_input', $value);
    $current = readline_info('pending_input');
    $info = readline_info();
    printf("old=%d current=%d info=%d\n",
        $old,
        $current,
        $info['pending_input']
    );
}
?>
"#,
    );
    assert_eq!(
        out,
        "old=0 current=127 info=127\nold=127 current=128 info=128\nold=128 current=254 info=254\nold=254 current=255 info=255\nold=255 current=0 info=0\n"
    );
}

/// readline_list_history_001: the history starts empty.
#[test]
fn test_php_src_readline_list_history_001() {
    let out = compile_and_run(
        r#"<?php

var_dump(readline_list_history());

?>
"#,
    );
    assert_eq!(out, "array(0) {\n}\n");
}

/// readline_read_history_001: a written history reads back after clearing.
#[test]
fn test_php_src_readline_read_history_001() {
    let out = compile_and_run(
        r#"<?php

$name = tempnam(sys_get_temp_dir(), 'readline.tmp');

readline_add_history("foo");

var_dump(readline_write_history($name));

var_dump(readline_clear_history());

var_dump(readline_read_history($name));

var_dump(readline_list_history());

unlink($name);

?>
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\narray(1) {\n  [0]=>\n  string(3) \"foo\"\n}\n"
    );
}

/// readline_read_history_error_001: a missing file answers `false`.
#[test]
fn test_php_src_readline_read_history_error_001() {
    let out = compile_and_run(
        r#"<?php
var_dump(readline_read_history('nofile'));
?>
"#,
    );
    assert_eq!(out, "bool(false)\n");
}

/// readline_without_input: the end of input answers `false`, after the prompt.
#[test]
fn test_php_src_readline_without_input() {
    let out = compile_and_run_with_stdin(
        r#"<?php
var_dump(readline());
var_dump(readline('Prompt:'));
?>
"#,
        "",
    );
    assert_eq!(out, "bool(false)\nPrompt:bool(false)\n");
}

/// readline_write_history_001: the file holds one line per entry, an empty entry and
/// an int coerced to a string included.
#[test]
fn test_php_src_readline_write_history_001() {
    let out = compile_and_run(
        r#"<?php

$name = tempnam('/tmp', 'readline.tmp');

readline_add_history('foo');
readline_add_history('');
readline_add_history(1);
readline_write_history($name);

var_dump(file_get_contents($name));

unlink($name);

?>
"#,
    );
    assert_eq!(out, "string(7) \"foo\n\n1\n\"\n");
}
