//! Purpose:
//! End-to-end tests for PHP's `ext/readline` surface on redirected input: the history
//! list and file, `readline_info()`, callable validation, the callback interface, the
//! surface's visibility, and `eval()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext readline` through Rust's test harness.
//!
//! Key details:
//! - Every expected output that does not read input was produced by PHP 8.5.10 built
//!   with GNU Readline 8.3, running the same program with stdin on `/dev/null`.
//! - Reading redirected input is a documented difference: GNU Readline echoes the line
//!   it reads, while elephc prints the prompt and returns the raw line without the
//!   `"\n"` (the historical elephc behaviour, and what scripts reading a pipe expect).
//! - Line editing, completion and the terminal are covered through a pseudo-terminal in
//!   `readline_terminal.rs`.

use crate::support::*;

/// The history list keeps each line up to its first NUL byte, writes the file one line
/// per entry with mode 0600, and reads one back skipping empty lines, dropping a `"\r"`
/// before the newline and the unterminated last line. A NUL byte in a file name is a
/// `ValueError`; an unreadable or unwritable file answers `false`.
#[test]
fn test_readline_history_list_and_file() {
    let out = compile_and_run(
        r#"<?php
$file = sys_get_temp_dir() . "/elephc_readline_history_" . getmypid();
var_dump(readline_add_history("one"), readline_add_history("two\0three"), readline_add_history(""), readline_add_history("four"));
var_dump(readline_list_history());
var_dump(readline_write_history($file));
echo json_encode(file_get_contents($file)), "\n";
printf("%o\n", fileperms($file) & 0777);
var_dump(readline_clear_history(), readline_list_history());
file_put_contents($file, "alpha\n\nbeta\r\ngamma");
var_dump(readline_read_history($file), readline_list_history());
var_dump(readline_read_history($file . "/missing"));
var_dump(readline_write_history(sys_get_temp_dir() . "/elephc_no_such_dir/x"));
foreach (['readline_read_history', 'readline_write_history'] as $function) {
    try {
        $function("a\0b");
    } catch (ValueError $error) {
        echo get_class($error), ": ", $error->getMessage(), "\n";
    }
}
unlink($file);
"#);
    assert_eq!(
        out,
        r#"bool(true)
bool(true)
bool(true)
bool(true)
array(4) {
  [0]=>
  string(3) "one"
  [1]=>
  string(3) "two"
  [2]=>
  string(0) ""
  [3]=>
  string(4) "four"
}
bool(true)
"one\ntwo\n\nfour\n"
600
bool(true)
array(0) {
}
bool(true)
array(2) {
  [0]=>
  string(5) "alpha"
  [1]=>
  string(4) "beta"
}
bool(false)
bool(false)
ValueError: readline_read_history(): Argument #1 ($filename) must not contain any null bytes
ValueError: readline_write_history(): Argument #1 ($filename) must not contain any null bytes
"#
    );
}

/// Without a file name the history file is `$HOME/.history`.
#[test]
fn test_readline_history_default_file_is_home_history() {
    let home = std::env::temp_dir().join(format!("elephc_readline_home_{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".history"), "first\nsecond\n").unwrap();
    let out = compile_and_run_with_env(
        r#"<?php
var_dump(readline_read_history(), readline_list_history());
readline_add_history("third");
var_dump(readline_write_history(null));
echo file_get_contents(getenv("HOME") . "/.history");
"#,
        &[("HOME", home.as_os_str())],
    );
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(
        out,
        r#"bool(true)
array(2) {
  [0]=>
  string(5) "first"
  [1]=>
  string(6) "second"
}
bool(true)
first
second
third
"#
    );
}

/// `readline_info()` reports GNU Readline's variables, matches names case-insensitively,
/// returns the previous value from every setter, converts values as php-src does, and
/// answers `null` for an unknown name or a read-only variable's value.
#[test]
fn test_readline_info_variables() {
    let out = compile_and_run(
        r#"<?php
var_dump(readline_info());
var_dump(readline_info('LINE_BUFFER', 'hello'));
var_dump(readline_info('line_buffer'), readline_info('End'), readline_info('point'));
var_dump(readline_info('line_buffer', 12), readline_info('line_buffer'));
var_dump(readline_info('done', '7abc'), readline_info('done'), readline_info('done', null), readline_info('done'));
var_dump(readline_info('erase_empty_line', true), readline_info('erase_empty_line'));
var_dump(readline_info('attempted_completion_over', 2.9), readline_info('attempted_completion_over'));
var_dump(readline_info('pending_input', 'xyz'), readline_info('pending_input'));
var_dump(readline_info('completion_suppress_append', 'yes'), readline_info('completion_suppress_append'));
var_dump(readline_info('completion_suppress_append', 0), readline_info('completion_suppress_append'));
var_dump(readline_info('completion_append_character', 'ab'), readline_info('completion_append_character'));
var_dump(readline_info('completion_append_character', ''), readline_info('completion_append_character'));
var_dump(readline_info('readline_name', 'demo'), readline_info('readline_name'));
var_dump(readline_info('prompt', 'ignored'), readline_info('terminal_name'), readline_info('library_version'), readline_info('mark'));
var_dump(readline_info('no_such_variable'), readline_info('no_such_variable', 1));
var_dump(readline_info(var_name: null)['done']);
"#);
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
string(0) ""
string(5) "hello"
int(5)
int(0)
string(5) "hello"
string(2) "12"
int(0)
int(7)
int(7)
int(7)
int(0)
int(1)
int(0)
int(2)
int(0)
int(120)
bool(false)
bool(true)
bool(true)
bool(false)
string(1) " "
string(1) "a"
string(1) "a"
string(0) ""
string(5) "other"
string(4) "demo"
string(0) ""
string(0) ""
string(3) "8.3"
int(0)
NULL
NULL
int(7)
"#
    );
}

/// A `line_buffer` with a NUL byte keeps its length in `end` but reads back up to the
/// NUL, as php-src copies every byte into `rl_line_buffer` and reads it as a C string;
/// `readline_name` stops at the NUL. Output measured on PHP 8.5.10 with GNU Readline 8.3.
#[test]
fn test_readline_info_line_buffer_with_a_nul_byte() {
    let out = compile_and_run(
        r#"<?php
var_dump(readline_info('line_buffer', "ab\0cd"));
var_dump(readline_info('line_buffer'), readline_info('end'), readline_info('point'));
$info = readline_info();
var_dump($info['line_buffer'], $info['end']);
var_dump(readline_info('line_buffer', 'xyz'), readline_info('end'));
var_dump(readline_info('readline_name', "na\0me"), readline_info('readline_name'));
"#,
    );
    assert_eq!(
        out,
        "string(0) \"\"\nstring(2) \"ab\"\nint(5)\nint(0)\nstring(2) \"ab\"\nint(5)\nstring(2) \"ab\"\nint(3)\nstring(5) \"other\"\nstring(2) \"na\"\n"
    );
}

/// A string setter converts its value like php-src's `try_convert_to_string()`: an
/// array warns "Array to string conversion" and stores `"Array"`.
#[test]
fn test_readline_info_array_value_warns() {
    let output = compile_and_run_capture_merged(
        r#"<?php
var_dump(readline_info('readline_name', ['x']));
var_dump(readline_info('readline_name'));
"#,
    );
    let out = format!("{}{}", output.stdout, output.stderr);
    assert!(out.contains("Warning: Array to string conversion"), "{out}");
    assert!(out.contains("string(5) \"other\"\nstring(5) \"Array\"\n"), "{out}");
}

/// Every callable shape is accepted, and every other value raises php-src's TypeError
/// with the reason `zend_is_callable_error()` gives.
#[test]
fn test_readline_callable_validation() {
    let out = compile_and_run(
        r#"<?php
function comp(string $word, int $start, int $end): array { return []; }
class Owner { public function line(?string $line): void {} public static function stat(?string $l): void {} }
var_dump(readline_completion_function('comp'));
var_dump(readline_completion_function('COMP'));
var_dump(readline_completion_function(fn ($w) => []));
var_dump(readline_completion_function([new Owner(), 'line']));
var_dump(readline_completion_function('Owner::stat'));
foreach (['nope', 42, null, [1, 2, 3], ['NoClass', 'm'], [new Owner(), 'm'], ['Owner', 'missing'], [1, 'm'], ['Owner', 1]] as $callback) {
    try {
        readline_completion_function($callback);
        echo "accepted\n";
    } catch (TypeError $error) {
        echo get_class($error), ": ", $error->getMessage(), "\n";
    }
}
try {
    readline_callback_handler_install('> ', 'nope');
} catch (TypeError $error) {
    echo get_class($error), ": ", $error->getMessage(), "\n";
}
var_dump(readline_callback_handler_remove());
"#);
    assert_eq!(
        out,
        r#"bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, function "nope" not found or invalid function name
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, no array or string given
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, no array or string given
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, array callback must have exactly two members
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, class "NoClass" not found
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, class Owner does not have a method "m"
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, class Owner does not have a method "missing"
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, first array member is not a valid class name or object
TypeError: readline_completion_function(): Argument #1 ($callback) must be a valid callback, second array member is not a valid method
TypeError: readline_callback_handler_install(): Argument #2 ($callback) must be a valid callback, function "nope" not found or invalid function name
bool(false)
"#
    );
}

/// The surface is visible to introspection like an extension's: `extension_loaded()`,
/// `get_loaded_extensions()`, `READLINE_LIB`, `function_exists()`, callable strings and
/// reflection.
#[test]
fn test_readline_surface_is_visible() {
    let out = compile_and_run(
        r#"<?php
var_dump(extension_loaded('readline'), extension_loaded('READLINE'), READLINE_LIB);
var_dump(function_exists('readline_info'), function_exists('READLINE'), is_callable('readline_on_new_line'));
var_dump(in_array('readline', get_loaded_extensions(), true));
$f = 'readline_add_history';
var_dump($f('dynamic'), call_user_func('readline_list_history'), array_map('readline_add_history', ['m1', 'm2']));
var_dump(count(readline_list_history()));
$r = new ReflectionFunction('readline_info');
echo $r->getNumberOfParameters(), $r->getNumberOfRequiredParameters(), "\n";
"#);
    assert_eq!(
        out,
        r#"bool(true)
bool(true)
string(8) "readline"
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
array(1) {
  [0]=>
  string(7) "dynamic"
}
array(2) {
  [0]=>
  bool(true)
  [1]=>
  bool(true)
}
int(3)
20
"#
    );
}

/// `READLINE_LIB` is predefined: a program that only reads it needs no prelude.
#[test]
fn test_readline_constant_is_predefined() {
    let out = compile_and_run("<?php echo READLINE_LIB, \"\\n\";");
    assert_eq!(out, "readline\n");
}

/// On redirected input `readline()` prints the prompt, returns each line without its
/// `"\n"` (keeping a `"\r"`), returns an unterminated last line whole and `false` at
/// EOF. The prompt bypasses output buffering, as GNU Readline writes it to stdout itself.
#[test]
fn test_readline_reads_redirected_lines() {
    let out = compile_and_run_with_stdin(
        r#"<?php
ob_start();
$first = readline("one> ");
$buffered = ob_get_clean();
var_dump($buffered, $first);
var_dump(readline("two> "), readline(), readline(null), readline("end> "));
var_dump(readline_info('done'), readline_info('line_buffer'), readline_list_history());
"#,
        "abc\r\n\nlast",
    );
    assert_eq!(
        out,
        "one> string(0) \"\"\nstring(4) \"abc\r\"\n\
         two> end> string(0) \"\"\nstring(4) \"last\"\nbool(false)\nbool(false)\n\
         int(1)\nstring(0) \"\"\narray(0) {\n}\n"
    );
}

/// The callback interface on redirected input: installing prints the prompt, each
/// finished line reaches the handler and the prompt is printed again, and end of input
/// reaches it as `null`. A handler may remove itself; reading without one does nothing.
#[test]
fn test_readline_callback_interface_on_redirected_input() {
    let out = compile_and_run_with_stdin(
        r#"<?php
readline_callback_read_char();
$done = false;
var_dump(readline_callback_handler_install('> ', function ($line) use (&$done) {
    echo "[", json_encode($line), "]\n";
    if ($line === null) {
        $done = true;
        var_dump(readline_callback_handler_remove());
    }
}));
$reads = 0;
while (!$done) {
    readline_callback_read_char();
    $reads++;
}
echo $reads, "\n";
var_dump(readline_callback_handler_remove());
"#,
        "ab\ncd\n",
    );
    assert_eq!(out, "> bool(true)\n[\"ab\"]\n> [\"cd\"]\n> [null]\nbool(true)\n7\nbool(false)\n");
}

/// An exception thrown by the line handler propagates out of
/// `readline_callback_read_char()`, and the handler stays installed.
#[test]
fn test_readline_callback_handler_exception_propagates() {
    let out = compile_and_run_with_stdin(
        r#"<?php
readline_callback_handler_install('', function ($line) {
    throw new RuntimeException("handler saw " . json_encode($line));
});
for ($i = 0; $i < 3; $i++) {
    try {
        readline_callback_read_char();
    } catch (RuntimeException $error) {
        echo $error->getMessage(), "\n";
    }
}
var_dump(readline_callback_handler_remove());
"#,
        "x\n",
    );
    assert_eq!(out, "handler saw \"x\"\nhandler saw null\nbool(true)\n");
}

/// eval code reaches the same compiled surface: one history list for both sides.
#[test]
fn test_readline_from_eval_shares_the_native_state() {
    let out = compile_and_run_with_stdin(
        r#"<?php
readline_add_history('native');
var_dump(eval('readline_add_history("eval"); return readline_list_history();'));
var_dump(eval('return function_exists("readline_redisplay") && extension_loaded("readline");'));
var_dump(eval('return readline("eval> ");'));
"#,
        "typed\n",
    );
    assert_eq!(
        out,
        r#"array(2) {
  [0]=>
  string(6) "native"
  [1]=>
  string(4) "eval"
}
bool(true)
eval> string(5) "typed"
"#
    );
}
